//! Undo and redo. The history keeps, for every step, the command that reverses it.
//! It lives only while the app is open and is never saved in the file.
//! It has no size limit (a setting may come later).

use crate::edit::{Command, EditError};
use crate::model::{Document, Id};

#[derive(Debug, Default)]
pub struct History {
    /// A change went past the end of the canvas and was brought back (the
    /// window says so and clears it).
    pub at_edge: bool,
    /// Where texts grow from (`crate::grow`).
    pub grow: crate::grow::Grow,
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// Every step gets a new serial number, never reused (0 = "no step").
    last_serial: u64,
    /// The serial of the step the saved file matches (0 = the starting state).
    saved: u64,
    /// The item being worked in (`crate::items`): steps belong to it.
    item: Id,
}

#[derive(Debug)]
struct Step {
    serial: u64,
    /// The item it was made in; undoing it goes there first.
    item: Id,
    /// The command that takes the document to the other side of this step.
    command: Command,
}

impl History {
    pub fn new() -> Self {
        Self::default()
    }

    /// From now on steps are made in this item (call it after
    /// `Document::activate`).
    pub fn work_in(&mut self, item: Id) {
        self.item = item;
    }

    /// Apply a command as a new step. Anything that could be redone is dropped.
    pub fn execute(&mut self, doc: &mut Document, command: Command) -> Result<(), EditError> {
        let points = self.grow.before(doc, &command);
        let undo = command.apply(doc)?;
        let undo = self.grow.hold(doc, undo, points);
        let undo = settled(doc, undo, &mut self.at_edge);
        self.record_done(undo);
        Ok(())
    }

    /// After a change made live and recorded with `record_done` (a drag):
    /// what follows from it for texts that run through several frames joins
    /// the same step.
    pub fn settle(&mut self, doc: &mut Document) {
        if let Some(mut last) = self.undo.pop() {
            last.command = settled(doc, last.command, &mut self.at_edge);
            self.undo.push(last);
        }
    }

    /// Record a change that was already made (for example a whole drag, which
    /// moves the objects live), given the command that reverses it.
    pub fn record_done(&mut self, undo: Command) {
        self.last_serial += 1;
        self.undo.push(Step {
            serial: self.last_serial,
            item: self.item,
            command: undo,
        });
        self.redo.clear();
    }

    /// Apply a command as part of the latest step (one undo takes back both).
    /// Without a latest step it becomes a step of its own.
    pub fn execute_joined(&mut self, doc: &mut Document, command: Command) -> Result<(), EditError> {
        let points = self.grow.before(doc, &command);
        let undo = command.apply(doc)?;
        let undo = self.grow.hold(doc, undo, points);
        let undo = settled(doc, undo, &mut self.at_edge);
        match self.undo.pop() {
            // Replacing the same object again (typing letter by letter): the
            // older reverse alone already brings back the state before the
            // step, so the newer one is not kept (no copy per letter).
            Some(last) if covered(&undo, &last.command) => self.record_done(last.command),
            Some(last) => self.record_done(Command::Batch(vec![undo, last.command])),
            None => self.record_done(undo),
        }
        Ok(())
    }

    /// The number of the latest step (to tell whether anything else was
    /// recorded since), or None with nothing to undo.
    pub fn latest_step(&self) -> Option<u64> {
        self.undo.last().map(|s| s.serial)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Take back the latest step. Returns false if there was nothing to undo.
    pub fn undo(&mut self, doc: &mut Document) -> Result<bool, EditError> {
        Self::shift(doc, &mut self.item, &mut self.undo, &mut self.redo)
    }

    /// Repeat the latest undone step. Returns false if there was nothing to redo.
    pub fn redo(&mut self, doc: &mut Document) -> Result<bool, EditError> {
        Self::shift(doc, &mut self.item, &mut self.redo, &mut self.undo)
    }

    /// Apply the top step of `from` and put its reverse on `to`. If it cannot be
    /// applied, the document is unchanged but no longer matches the history,
    /// so the whole history is forgotten.
    fn shift(doc: &mut Document, item: &mut Id, from: &mut Vec<Step>, to: &mut Vec<Step>) -> Result<bool, EditError> {
        let Some(step) = from.pop() else {
            return Ok(false);
        };
        if doc.item.id != step.item {
            // (A master being edited is left: it is shown in one item.)
            doc.leave_editing();
            if let Some(i) = doc.item_index(step.item) {
                doc.activate(i);
            }
        }
        *item = doc.item.id;
        match step.command.apply(doc) {
            Ok(reverse) => {
                to.push(Step {
                    serial: step.serial,
                    item: step.item,
                    command: reverse,
                });
                Ok(true)
            }
            Err(e) => {
                from.clear();
                to.clear();
                Err(e)
            }
        }
    }

    /// The serial of the step the document is at now.
    fn current(&self) -> u64 {
        // After undoing step N, the document is at the step before it, which is
        // the top of the undo list; the step serials make each state unique.
        self.undo.last().map_or(0, |s| s.serial)
    }

    /// Remember that the document as it is now was saved.
    pub fn mark_saved(&mut self) {
        self.saved = self.current();
    }

    /// Does the document match the saved file? (Undoing back to the saved
    /// state counts; a different change that ends up looking the same does not.)
    pub fn is_at_saved_point(&self) -> bool {
        self.current() == self.saved
    }
}

/// Makes what follows from a change for linked texts (Step 22): a text whose
/// first frame was deleted goes on in the next one, and pages are added for
/// a text or taken away. `undo` reverses the change; the result reverses
/// both. (Not part of `Command::apply`: a drag applies many commands and
/// records only one reverse of its own.)
fn settled(doc: &mut Document, undo: Command, at_edge: &mut bool) -> Command {
    let editing = doc.leave_editing();
    let mut all = vec![undo];
    for gone in crate::flow::lost_heads(doc, &all[0]) {
        if let Some(back) = crate::flow::hand_on(doc, &gone).and_then(|c| c.apply(doc).ok()) {
            all.push(back);
        }
    }
    // A new page can turn out a little different from what was reckoned
    // (page counts in the text): then once more.
    for _ in 0..4 {
        let Some(back) = crate::flow::settle_pages(doc).and_then(|c| c.apply(doc).ok()) else { break };
        all.push(back);
    }
    // Items in the way of the changed one move aside.
    if let Some(back) = crate::items::make_room(doc).and_then(|c| c.apply(doc).ok()) {
        all.push(back);
    }
    // Nothing leaves the canvas.
    let mut ids = Vec::new();
    crate::items::touched(&all[0], &mut ids);
    if let Some(back) = crate::items::keep_inside(doc, &ids).and_then(|c| c.apply(doc).ok()) {
        *at_edge = true;
        all.push(back);
    }
    if let Some(master) = editing {
        doc.start_editing(master);
    }
    if all.len() == 1 {
        return all.remove(0);
    }
    all.reverse();
    Command::Batch(all)
}

/// `newer` puts back an earlier version of an object that `older`, applied
/// right after it, puts back to a still earlier one anyway.
fn covered(newer: &Command, older: &Command) -> bool {
    /// Some(true): `id` is put back; Some(false): something that may need
    /// the object as it was comes first; None: go on looking.
    fn look(c: &Command, id: crate::model::Id) -> Option<bool> {
        match c {
            Command::Replace { object } if object.id == id => Some(true),
            Command::Batch(all) => all.iter().find_map(|c| look(c, id)),
            Command::Replace { .. } | Command::SetLinks { .. } | Command::DeletePage { .. } | Command::InsertPage { .. } => None,
            _ => Some(false),
        }
    }
    matches!(newer, Command::Replace { object } if look(older, object.id) == Some(true))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::Length;

    fn move_by(id: Id, mm: f64) -> Command {
        Command::Move {
            ids: vec![id],
            dx: Length::from_mm(mm),
            dy: Length::from_mm(0.0),
        }
    }

    fn setup() -> (Document, Id, History) {
        let doc = Document::sample();
        let rect = doc.pages[0].objects[0].id;
        (doc, rect, History::new())
    }

    #[test]
    fn undo_and_redo_walk_through_the_steps() {
        let (mut doc, rect, mut history) = setup();
        let start = doc.clone();
        history.execute(&mut doc, move_by(rect, 1.0)).unwrap();
        let after_one = doc.clone();
        history.execute(&mut doc, move_by(rect, 2.0)).unwrap();
        let after_two = doc.clone();

        assert!(history.undo(&mut doc).unwrap());
        assert_eq!(doc, after_one);
        assert!(history.undo(&mut doc).unwrap());
        assert_eq!(doc, start);
        assert!(!history.undo(&mut doc).unwrap(), "nothing left to undo");
        assert_eq!(doc, start);

        assert!(history.redo(&mut doc).unwrap());
        assert!(history.redo(&mut doc).unwrap());
        assert_eq!(doc, after_two);
        assert!(!history.redo(&mut doc).unwrap(), "nothing left to redo");
    }

    #[test]
    fn a_new_step_drops_the_redo_steps() {
        let (mut doc, rect, mut history) = setup();
        history.execute(&mut doc, move_by(rect, 1.0)).unwrap();
        history.undo(&mut doc).unwrap();
        assert!(history.can_redo());
        history.execute(&mut doc, move_by(rect, 3.0)).unwrap();
        assert!(!history.can_redo());
    }

    #[test]
    fn a_failed_command_is_not_recorded() {
        let (mut doc, _, mut history) = setup();
        let missing = doc.new_id();
        let start = doc.clone();
        assert!(history.execute(&mut doc, move_by(missing, 1.0)).is_err());
        assert!(!history.can_undo());
        assert_eq!(doc, start);
    }

    #[test]
    fn a_drag_is_one_step() {
        let (mut doc, rect, mut history) = setup();
        let start = doc.clone();
        // The drag moves the object live in small pieces, without recording...
        let piece = Length::from_mm(0.5);
        let mut total = Length::from_units(0);
        for _ in 0..10 {
            let zero = Length::from_units(0);
            Command::Move { ids: vec![rect], dx: piece, dy: zero }
                .apply(&mut doc)
                .unwrap();
            total = total + piece;
        }
        // ...and on release records one step for the distance actually moved
        // (the sum of the pieces, not 5 mm: 0.5 mm is not a whole number of units).
        history.record_done(Command::Move {
            ids: vec![rect],
            dx: -total,
            dy: Length::from_units(0),
        });
        let dragged = doc.clone();
        history.undo(&mut doc).unwrap();
        assert_eq!(doc, start);
        history.redo(&mut doc).unwrap();
        assert_eq!(doc, dragged);
    }

    #[test]
    fn saved_point_follows_undo_and_redo() {
        let (mut doc, rect, mut history) = setup();
        assert!(history.is_at_saved_point(), "a freshly opened file is saved");
        history.execute(&mut doc, move_by(rect, 1.0)).unwrap();
        assert!(!history.is_at_saved_point());
        history.mark_saved();
        assert!(history.is_at_saved_point());
        history.execute(&mut doc, move_by(rect, 1.0)).unwrap();
        assert!(!history.is_at_saved_point());
        history.undo(&mut doc).unwrap();
        assert!(history.is_at_saved_point(), "undo back to the saved state");
        history.undo(&mut doc).unwrap();
        assert!(!history.is_at_saved_point());
        history.redo(&mut doc).unwrap();
        assert!(history.is_at_saved_point(), "redo forward to the saved state");
    }

    #[test]
    fn saved_point_is_lost_when_its_step_is_dropped() {
        let (mut doc, rect, mut history) = setup();
        history.execute(&mut doc, move_by(rect, 1.0)).unwrap();
        history.mark_saved();
        history.undo(&mut doc).unwrap();
        // A different change replaces the saved step: the saved state is gone.
        history.execute(&mut doc, move_by(rect, 2.0)).unwrap();
        history.undo(&mut doc).unwrap();
        assert!(!history.is_at_saved_point());
        history.redo(&mut doc).unwrap();
        assert!(!history.is_at_saved_point());
    }

    #[test]
    fn history_that_no_longer_fits_the_document_is_forgotten() {
        let (mut doc, rect, mut history) = setup();
        history.execute(&mut doc, move_by(rect, 1.0)).unwrap();
        // Something outside the history removes the object (a bug in the app).
        doc.pages[0].objects.remove(0);
        let before = doc.clone();
        assert!(history.undo(&mut doc).is_err());
        assert_eq!(doc, before);
        assert!(!history.can_undo() && !history.can_redo());
    }
}
