//! Undo and redo, and the tree of everything done. The undo and redo steps
//! keep the command that reverses each; they live only while the app is open.
//!
//! Every state the document was in is a `Version`, with the version it was
//! made from: a tree. Undoing and then doing something else starts a new
//! line; the undone one stays (`Edge`s hold its commands) and can be gone
//! back to. There is no limit to the number of lines. `versions.rs` stores
//! states for good; whether they are also written into the file is the
//! session's choice (the document's own switch).

use crate::describe::{describe, Did, What};
use crate::edit::{Command, EditError};
use crate::model::{Document, Id};
use crate::versions::{Pieces, State};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// A state the document was in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Version {
    pub id: u64,
    /// The version it was made from (None: the first).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<u64>,
    /// Seconds since 1970 (UTC).
    pub time: u64,
    /// What was done to get here.
    #[serde(default)]
    pub what: What,
    /// The canvas (item) it was done in, and its name then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canvas: Option<(Id, String)>,
    /// The user's name for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Where it is stored (None: only the steps lead to it, so far).
    #[serde(flatten, default, skip_serializing_if = "Option::is_none")]
    pub state: Option<State>,
}

/// Every change younger than this many seconds is kept (30 days; owner,
/// 29 Dec 2026).
pub const KEEP_ALL: u64 = 30 * 24 * 3600;
/// Older ones: the last of each stretch this long.
const KEEP_EACH: u64 = 3600;
/// Typing without a pause makes a new step after this many seconds, once
/// the text so far has been stored.
const LONG_STEP: u64 = 60;

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[derive(Debug)]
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
    versions: BTreeMap<u64, Version>,
    /// The version the document is at.
    here: u64,
    /// Undone steps that were followed by something else, by the version
    /// they lead to.
    edges: HashMap<u64, Edge>,
    /// Which way each version was last left forward.
    next: HashMap<u64, u64>,
    /// Versions the file does not list yet, or not as they are now.
    unwritten: BTreeSet<u64>,
    /// When (in `changes`) more joined a version's step.
    joined: HashMap<u64, u64>,
    /// Counts the changes of the tree (for the list drawn from it).
    pub changes: u64,
}

#[derive(Debug)]
struct Step {
    serial: u64,
    /// The item it was made in; undoing it goes there first.
    item: Id,
    /// The command that takes the document to the other side of this step.
    command: Command,
    /// The versions before and after it.
    from: u64,
    to: u64,
    /// Going to another version (not a step of the tree).
    jump: bool,
}

/// A step kept beside the undo and redo lists: from `from` onwards.
#[derive(Debug, Clone)]
struct Edge {
    from: u64,
    item: Id,
    command: Command,
}

impl Default for History {
    fn default() -> Self {
        let first = Version { id: 1, from: None, time: now(), what: Did::Start.into(), canvas: None, name: None, state: None };
        History {
            at_edge: false,
            grow: Default::default(),
            undo: Vec::new(),
            redo: Vec::new(),
            last_serial: 0,
            saved: 0,
            item: Id::default(),
            versions: BTreeMap::from([(1, first)]),
            here: 1,
            edges: HashMap::new(),
            next: HashMap::new(),
            unwritten: BTreeSet::from([1]),
            joined: HashMap::new(),
            changes: 0,
        }
    }
}

impl History {
    pub fn new() -> Self {
        Self::default()
    }

    /// The history a file holds. `at`: the version its document is; None: it
    /// has changed since the newest one (the history was switched off), so
    /// it becomes a new version after `newest`.
    pub fn from_file(versions: Vec<Version>, at: Option<u64>, newest: u64) -> History {
        let mut h = History { versions: BTreeMap::new(), unwritten: BTreeSet::new(), ..History::default() };
        for v in versions {
            h.versions.insert(v.id, v);
        }
        if let Some(at) = at.filter(|a| h.versions.contains_key(a)) {
            h.here = at;
            return h;
        }
        let id = h.versions.keys().last().map_or(1, |l| l + 1);
        let from = Some(newest).filter(|n| h.versions.contains_key(n));
        h.versions.insert(id, Version { id, from, time: now(), what: Did::Start.into(), canvas: None, name: None, state: None });
        h.here = id;
        h.unwritten.insert(id);
        h
    }

    /// From now on steps are made in this item (call it after
    /// `Document::activate`).
    pub fn work_in(&mut self, item: Id) {
        self.item = item;
    }

    /// Apply a command as a new step. Steps that could be redone stay in the
    /// tree as a line of their own.
    pub fn execute(&mut self, doc: &mut Document, command: Command) -> Result<(), EditError> {
        let points = self.grow.before(doc, &command);
        let undo = command.apply(doc)?;
        let undo = self.grow.hold(doc, undo, points);
        let undo = settled(doc, undo, &mut self.at_edge);
        self.record_done(undo);
        self.note(doc);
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
        self.note(doc);
    }

    /// Record a change that was already made (for example a whole drag, which
    /// moves the objects live), given the command that reverses it.
    pub fn record_done(&mut self, undo: Command) {
        self.drop_redo();
        let from = self.here;
        let to = self.versions.keys().last().map_or(1, |l| l + 1);
        self.versions.insert(to, Version { id: to, from: Some(from), time: now(), what: What::default(), canvas: None, name: None, state: None });
        self.arrive(to);
        self.unwritten.insert(to);
        self.next.insert(from, to);
        self.push(undo, from, to, false);
    }

    fn push(&mut self, command: Command, from: u64, to: u64, jump: bool) {
        self.last_serial += 1;
        self.undo.push(Step { serial: self.last_serial, item: self.item, command, from, to, jump });
    }

    fn arrive(&mut self, id: u64) {
        self.here = id;
        self.changes += 1;
    }

    /// The steps that could be redone become a line beside the new one.
    fn drop_redo(&mut self) {
        for step in self.redo.drain(..).filter(|s| !s.jump) {
            self.edges.insert(step.to, Edge { from: step.from, item: step.item, command: step.command });
        }
    }

    /// Writes down what the latest step did and where (the list's words).
    pub fn note(&mut self, doc: &Document) {
        let Some(step) = self.undo.last().filter(|s| !s.jump && s.to == self.here) else { return };
        let Some(v) = self.versions.get_mut(&step.to).filter(|v| v.state.is_none() && v.what.did != Did::CanvasBack) else { return };
        v.what = describe(&step.command, doc);
        v.canvas = Some((doc.item.id, crate::items::shown_name(&doc.item)));
    }

    /// Apply a command as part of the latest step (one undo takes back both).
    /// Without a latest step it becomes a step of its own; also when another
    /// line starts at the latest step (that state must stay), or after
    /// typing for long.
    pub fn execute_joined(&mut self, doc: &mut Document, command: Command) -> Result<(), EditError> {
        let points = self.grow.before(doc, &command);
        let undo = command.apply(doc)?;
        let undo = self.grow.hold(doc, undo, points);
        let undo = settled(doc, undo, &mut self.at_edge);
        let joins = self.redo.is_empty()
            && self.undo.last().is_some_and(|s| {
                let v = &self.versions[&s.to];
                let long = v.state.is_some() && now().saturating_sub(v.time) > LONG_STEP;
                !s.jump && v.name.is_none() && !long && !self.has_lines(s.to)
            });
        let last = if joins { self.undo.pop() } else { None };
        let Some(last) = last else {
            self.record_done(undo);
            self.note(doc);
            return Ok(());
        };
        // Replacing the same object again (typing letter by letter): the
        // older reverse alone already brings back the state before the
        // step, so the newer one is not kept (no copy per letter).
        let command = if covered(&undo, &last.command) { last.command } else { Command::Batch(vec![undo, last.command]) };
        if let Some(v) = self.versions.get_mut(&last.to) {
            v.state = None;
        }
        self.unwritten.insert(last.to);
        self.changes += 1;
        self.joined.insert(last.to, self.changes);
        self.push(command, last.from, last.to, false);
        self.note(doc);
        Ok(())
    }

    fn has_lines(&self, id: u64) -> bool {
        // (Versions made from it always have higher numbers.)
        self.versions.range(id + 1..).any(|(_, v)| v.from == Some(id))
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
        self.shift(doc, false)
    }

    /// Repeat the latest undone step. Returns false if there was nothing to redo.
    pub fn redo(&mut self, doc: &mut Document) -> Result<bool, EditError> {
        self.shift(doc, true)
    }

    /// Takes back the latest step as if it had never been (a drag that
    /// changes the document live replaces its own step again and again):
    /// nothing to redo, and no line in the tree.
    pub fn take_back(&mut self, doc: &mut Document) -> Result<bool, EditError> {
        let done = self.shift(doc, false)?;
        if let Some(step) = self.redo.pop().filter(|s| done && !s.jump) {
            if !self.has_lines(step.to) {
                self.versions.remove(&step.to);
                self.unwritten.remove(&step.to);
                self.next.retain(|_, to| *to != step.to);
            }
        }
        Ok(done)
    }

    /// Apply the top step of one list and put its reverse on the other. If it
    /// cannot be applied, the document is unchanged but no longer matches
    /// the history, so all steps are forgotten.
    fn shift(&mut self, doc: &mut Document, forward: bool) -> Result<bool, EditError> {
        let from = if forward { &mut self.redo } else { &mut self.undo };
        let Some(step) = from.pop() else {
            return Ok(false);
        };
        let command = match run(doc, step.item, step.command) {
            Ok(reverse) => reverse,
            Err(e) => {
                self.forget_steps();
                return Err(e);
            }
        };
        self.item = doc.item.id;
        let (from, to) = (step.from, step.to);
        self.arrive(if forward { to } else { from });
        if !step.jump {
            self.next.insert(from, to);
        }
        let to = if forward { &mut self.undo } else { &mut self.redo };
        to.push(Step { command, ..step });
        Ok(true)
    }

    /// The steps no longer fit the document: only what is stored stays, and
    /// the document as it is now is a new version.
    fn forget_steps(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.edges.clear();
        let from = self.here;
        self.versions.retain(|_, v| v.state.is_some());
        let from = Some(from).filter(|f| self.versions.contains_key(f));
        // (Lines whose start went away hang on the nearest one still there.)
        let ids: BTreeSet<u64> = self.versions.keys().copied().collect();
        for v in self.versions.values_mut() {
            v.from = v.from.filter(|f| ids.contains(f));
        }
        self.unwritten.retain(|id| ids.contains(id));
        let id = ids.last().map_or(1, |l| l + 1).max(self.here + 1);
        self.versions.insert(id, Version { id, from, time: now(), what: Did::Changed.into(), canvas: None, name: None, state: None });
        self.unwritten.insert(id);
        self.arrive(id);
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

    // --- The tree ---------------------------------------------------------

    pub fn versions(&self) -> &BTreeMap<u64, Version> {
        &self.versions
    }

    /// The version the document is at.
    pub fn here(&self) -> u64 {
        self.here
    }

    /// Which way a version was last left forward.
    pub fn next_of(&self, id: u64) -> Option<u64> {
        self.next.get(&id).copied()
    }

    /// Goes to another version: one step (undo comes back). `pieces`: where
    /// states are stored. False: it is already there, or cannot be reached.
    pub fn go_to(&mut self, doc: &mut Document, id: u64, pieces: &mut Pieces) -> bool {
        if id == self.here || !self.versions.contains_key(&id) {
            return false;
        }
        let Some(mut there) = self.document_at(doc, id, pieces) else { return false };
        // Worked in then: the canvas that version changed (as undo does), or
        // else the same one as now.
        let changed = self.versions[&id].canvas.as_ref().map(|c| c.0);
        if let Some(i) = changed.and_then(|c| there.item_index(c)).or_else(|| there.item_index(doc.item.id)) {
            there.activate(i);
        }
        let Ok(back) = (Command::SetWhole { doc: Box::new(there) }).apply(doc) else { return false };
        self.drop_redo();
        let from = self.here;
        self.item = doc.item.id;
        self.push(back, from, id, true);
        // The list goes on showing the line this version is on.
        let mut at = id;
        while let Some(before) = self.versions.get(&at).and_then(|v| v.from) {
            self.next.insert(before, at);
            at = before;
        }
        self.arrive(id);
        true
    }

    /// The document as it was at a version.
    pub fn document_at(&self, doc: &Document, id: u64, pieces: &mut Pieces) -> Option<Document> {
        let mut now = doc.clone();
        now.leave_editing();
        if id == self.here {
            return Some(now);
        }
        if let Some(mut there) = self.versions.get(&id)?.state.as_ref().and_then(|s| pieces.document(s)) {
            there.image_data = now.image_data;
            there.font_data = now.font_data;
            there.originals = now.originals;
            there.picture_kinds = now.picture_kinds;
            crate::load::get_ready(&mut there);
            return Some(there);
        }
        for (item, command) in self.way_to(id)? {
            run(&mut now, item, command).ok()?;
        }
        Some(now)
    }

    /// The commands leading from here to a version.
    fn way_to(&self, id: u64) -> Option<Vec<(Id, Command)>> {
        // Forward from the nearest version on the undo list ...
        let on_the_way: HashMap<u64, usize> = self.undo.iter().enumerate().map(|(i, s)| (s.from, i)).collect();
        let (mut at, mut forward) = (id, Vec::new());
        while at != self.here && !on_the_way.contains_key(&at) {
            let redo = self.redo.iter().find(|s| s.to == at && !s.jump);
            let (from, item, command) = match (redo, self.edges.get(&at)) {
                (Some(s), _) => (s.from, s.item, &s.command),
                (None, Some(e)) => (e.from, e.item, &e.command),
                (None, None) => return None,
            };
            forward.push((item, command.clone()));
            at = from;
        }
        // ... and before that, back to it.
        let steps = if at == self.here { self.undo.len() } else { on_the_way[&at] };
        let back = self.undo[steps..].iter().rev().map(|s| (s.item, s.command.clone()));
        Some(back.chain(forward.into_iter().rev()).collect())
    }

    /// Everything not stored yet, with the ways to it, to be stored on
    /// another thread. None: all is stored.
    pub fn unstored(&self, doc: &Document) -> Option<Unstored> {
        let mut wanted: BTreeSet<u64> = self.versions.values().filter(|v| v.state.is_none()).map(|v| v.id).collect();
        if wanted.is_empty() {
            return None;
        }
        // From each state, the steps going on from it (each state once).
        let mut ways: HashMap<u64, Vec<(u64, Id, &Command)>> = HashMap::new();
        for s in &self.undo {
            ways.entry(s.to).or_default().push((s.from, s.item, &s.command));
        }
        for s in &self.redo {
            ways.entry(s.from).or_default().push((s.to, s.item, &s.command));
        }
        for (&to, e) in &self.edges {
            ways.entry(e.from).or_default().push((to, e.item, &e.command));
        }
        // (The place in the undo list matters: a version can be on it twice.)
        let mut plan: Vec<Way> = Vec::new();
        let first = wanted.remove(&self.here);
        let mut reached = vec![(self.here, 0usize)];
        let mut seen = BTreeSet::from([self.here]);
        let mut parents = vec![0usize];
        let mut k = 0;
        let mut found: Vec<(u64, Id, &Command, usize)> = Vec::new();
        while k < reached.len() && !wanted.is_empty() {
            let (at, _) = reached[k];
            for &(to, item, command) in ways.get(&at).into_iter().flatten() {
                if seen.insert(to) {
                    wanted.remove(&to);
                    reached.push((to, k));
                    parents.push(k);
                    found.push((to, item, command, k));
                }
            }
            k += 1;
        }
        // Only the ways that lead to something wanted.
        let stored = |id: u64| self.versions.get(&id).is_none_or(|v| v.state.is_some());
        let mut needed = vec![false; reached.len()];
        for i in (0..reached.len()).rev() {
            needed[i] |= i == 0 || !stored(reached[i].0);
            if needed[i] {
                needed[parents[i]] = true;
            }
        }
        let mut place = vec![0usize; reached.len()];
        for (i, (id, item, command, parent)) in found.into_iter().enumerate() {
            if needed[i + 1] {
                plan.push(Way { from: place[parent], item, command: command.clone(), id, store: !stored(id) });
                place[i + 1] = plan.len();
            }
        }
        if !first && plan.is_empty() {
            return None;
        }
        Some(Unstored { here: first.then_some(self.here), doc: doc.clone(), plan })
    }

    /// These versions are stored now (unless they changed meanwhile:
    /// `changes` as it was when `unstored` was asked).
    pub fn now_stored(&mut self, done: Vec<(u64, State)>, changes: u64) {
        for (id, state) in done {
            if self.joined.get(&id).is_some_and(|&at| at > changes) {
                continue;
            }
            if let Some(v) = self.versions.get_mut(&id).filter(|v| v.state.is_none()) {
                v.state = Some(state);
                self.unwritten.insert(id);
            }
        }
    }

    /// Every version the file does not list as it is now, stored or not.
    pub fn unwritten(&self) -> Vec<Version> {
        self.unwritten.iter().filter_map(|id| self.versions.get(id)).cloned().collect()
    }

    /// Stored versions the file does not list yet.
    pub fn to_write(&self) -> Vec<Version> {
        self.unwritten.iter().filter_map(|id| self.versions.get(id)).filter(|v| v.state.is_some()).cloned().collect()
    }

    /// These are in the file now.
    pub fn written(&mut self, list: &[Version]) {
        for v in list {
            if self.versions.get(&v.id) == Some(v) {
                self.unwritten.remove(&v.id);
            }
        }
    }

    /// The file holds nothing of the history (any more).
    pub fn nothing_written(&mut self) {
        self.unwritten = self.versions.keys().copied().collect();
    }

    pub fn set_name(&mut self, id: u64, name: Option<String>) -> bool {
        let Some(v) = self.versions.get_mut(&id).filter(|v| v.name != name) else { return false };
        v.name = name;
        self.unwritten.insert(id);
        self.changes += 1;
        true
    }

    /// The latest step put one canvas back (the list's words).
    pub fn note_canvas_back(&mut self) {
        if let Some(v) = self.versions.get_mut(&self.here) {
            v.what = Did::CanvasBack.into();
        }
    }

    /// Leaves out what is older than 30 days, except the last version of
    /// each hour worked, the end of every line, and named ones. True:
    /// something went.
    pub fn thin(&mut self, now: u64) -> bool {
        let starts: BTreeSet<u64> = self.versions.values().filter_map(|v| v.from).collect();
        let mut last_of_hour: HashMap<u64, (u64, u64)> = HashMap::new();
        for v in self.versions.values() {
            let best = last_of_hour.entry(v.time / KEEP_EACH).or_insert((v.time, v.id));
            *best = (*best).max((v.time, v.id));
        }
        let kept: BTreeSet<u64> = last_of_hour.values().map(|b| b.1).collect();
        self.keep_only(|v| now.saturating_sub(v.time) < KEEP_ALL || v.name.is_some() || !starts.contains(&v.id) || kept.contains(&v.id))
    }

    /// Clears all versions but the current one and named ones.
    pub fn clear(&mut self) -> bool {
        self.undo.clear();
        self.redo.clear();
        self.edges.clear();
        self.keep_only(|v| v.name.is_some())
    }

    fn keep_only(&mut self, keep: impl Fn(&Version) -> bool) -> bool {
        let mut needed: BTreeSet<u64> = self.undo.iter().chain(&self.redo).flat_map(|s| [s.from, s.to]).collect();
        needed.extend(self.edges.iter().flat_map(|(to, e)| [*to, e.from]));
        needed.insert(self.here);
        let gone: BTreeMap<u64, Option<u64>> = self.versions.values().filter(|v| !needed.contains(&v.id) && !keep(v)).map(|v| (v.id, v.from)).collect();
        if gone.is_empty() {
            return false;
        }
        self.versions.retain(|id, _| !gone.contains_key(id));
        for v in self.versions.values_mut() {
            // What was made from one that went hangs on the one before it.
            while let Some(before) = v.from.and_then(|f| gone.get(&f)) {
                v.from = *before;
                self.unwritten.insert(v.id);
            }
        }
        self.unwritten.retain(|id| !gone.contains_key(id));
        self.next.retain(|from, to| !gone.contains_key(from) && !gone.contains_key(to));
        self.changes += 1;
        true
    }
}

/// Applies a step's command in its item; the result reverses it.
fn run(doc: &mut Document, item: Id, command: Command) -> Result<Command, EditError> {
    let whole = matches!(command, Command::SetWhole { .. });
    if whole || doc.item.id != item {
        // (A master being edited is left: it is shown in one item.)
        doc.leave_editing();
    }
    if !whole && doc.item.id != item {
        if let Some(i) = doc.item_index(item) {
            doc.activate(i);
        }
    }
    command.apply(doc)
}

/// Versions to be stored, with the ways to them (`History::unstored`).
pub struct Unstored {
    /// The version the document is, when it is one of them.
    here: Option<u64>,
    doc: Document,
    /// Each way starts at the document (0) or where way `from - 1` ended.
    plan: Vec<Way>,
}

struct Way {
    from: usize,
    item: Id,
    command: Command,
    id: u64,
    store: bool,
}

impl Unstored {
    /// Stores them, the document itself first, for about as long as
    /// `limit` allows. Gives what was stored.
    pub fn store(self, pieces: &std::sync::Mutex<Pieces>, limit: Option<std::time::Duration>) -> Vec<(u64, State)> {
        let started = std::time::Instant::now();
        let mut done = Vec::new();
        let mut put = |id: u64, doc: &Document| {
            let state = pieces.lock().ok().and_then(|mut p| p.put(&doc.saved_form()));
            done.extend(state.map(|s| (id, s)));
        };
        if let Some(id) = self.here {
            put(id, &self.doc);
        }
        // Each state is kept until the last way from it.
        let mut uses = vec![0usize; self.plan.len() + 1];
        self.plan.iter().for_each(|w| uses[w.from] += 1);
        let mut states: Vec<Option<Document>> = vec![Some(self.doc)];
        for way in self.plan {
            if limit.is_some_and(|l| started.elapsed() > l) {
                break;
            }
            uses[way.from] -= 1;
            let state = if uses[way.from] == 0 { states[way.from].take() } else { states[way.from].clone() };
            let state = state.and_then(|mut doc| run(&mut doc, way.item, way.command).ok().map(|_| doc));
            if let Some(doc) = state.as_ref().filter(|_| way.store) {
                put(way.id, doc);
            }
            states.push(state);
        }
        done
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

    fn at(doc: &Document, rect: Id) -> f64 {
        crate::bounds::bounds(doc.find_object(rect).unwrap()).unwrap().left.to_mm()
    }

    /// Stores everything, as a save does.
    fn store(doc: &Document, history: &mut History, pieces: &std::sync::Mutex<Pieces>) {
        let changes = history.changes;
        let done = history.unstored(doc).map(|u| u.store(pieces, None)).unwrap_or_default();
        history.now_stored(done, changes);
    }

    #[test]
    fn undone_lines_stay_and_can_be_gone_back_to() {
        for stored in [false, true] {
            let (mut doc, rect, mut h) = setup();
            let pieces = std::sync::Mutex::new(Pieces::default());
            let zero = at(&doc, rect);
            let mut states = vec![(h.here(), doc.clone())];
            // A line of three, then many other lines from its start and middle.
            for _ in 0..3 {
                h.execute(&mut doc, move_by(rect, 1.0)).unwrap();
                states.push((h.here(), doc.clone()));
            }
            for k in 0..40 {
                h.undo(&mut doc).unwrap();
                if k % 3 == 0 {
                    h.undo(&mut doc).unwrap();
                }
                for _ in 0..1 + k % 2 {
                    h.execute(&mut doc, move_by(rect, 10.0 + k as f64)).unwrap();
                    states.push((h.here(), doc.clone()));
                }
                if stored && k == 20 {
                    store(&doc, &mut h, &pieces);
                }
            }
            assert_eq!(h.versions().len(), states.len(), "nothing was lost");
            if stored {
                store(&doc, &mut h, &pieces);
                assert!(h.versions().values().all(|v| v.state.is_some()));
            }
            let mut last = doc.clone();
            for (id, state) in states.iter().step_by(7).chain(states.iter().rev().step_by(5)) {
                if *id == h.here() {
                    continue;
                }
                assert!(h.go_to(&mut doc, *id, &mut pieces.lock().unwrap()), "{id}");
                assert_eq!((&doc, h.here()), (state, *id));
                // Going there is one step.
                h.undo(&mut doc).unwrap();
                assert_eq!(doc, last);
                h.redo(&mut doc).unwrap();
                assert_eq!(doc, *state);
                last = doc.clone();
            }
            // Going on from there is a new line, and the others stay.
            h.go_to(&mut doc, 1, &mut pieces.lock().unwrap());
            assert_eq!(at(&doc, rect), zero);
            let n = h.versions().len();
            h.execute(&mut doc, move_by(rect, 5.0)).unwrap();
            assert_eq!((h.versions().len(), h.versions()[&h.here()].from), (n + 1, Some(1)));
            assert!(h.go_to(&mut doc, states[5].0, &mut pieces.lock().unwrap()));
            assert_eq!(doc, states[5].1);
        }
    }

    #[test]
    fn a_line_started_at_a_step_keeps_that_step() {
        let (mut doc, rect, mut h) = setup();
        h.execute(&mut doc, move_by(rect, 1.0)).unwrap();
        let (one, state) = (h.here(), doc.clone());
        h.execute(&mut doc, move_by(rect, 1.0)).unwrap();
        h.undo(&mut doc).unwrap();
        // Would join the first step; but another line starts there.
        h.execute_joined(&mut doc, move_by(rect, 7.0)).unwrap();
        assert_eq!(h.versions().len(), 4);
        assert!(h.go_to(&mut doc, one, &mut Pieces::default()));
        assert_eq!(doc, state);
    }

    #[test]
    fn a_live_drag_leaves_no_lines() {
        let (mut doc, rect, mut h) = setup();
        for k in 0..20 {
            if k > 0 {
                h.take_back(&mut doc).unwrap();
            }
            h.execute(&mut doc, move_by(rect, k as f64)).unwrap();
        }
        assert_eq!(h.versions().len(), 2);
        assert!(!h.can_redo());
        // But what was undone before the drag stays.
        h.undo(&mut doc).unwrap();
        for _ in 0..3 {
            h.execute(&mut doc, move_by(rect, 3.0)).unwrap();
            h.take_back(&mut doc).unwrap();
        }
        assert_eq!(h.versions().len(), 2);
        assert!(h.go_to(&mut doc, 2, &mut Pieces::default()));
    }

    #[test]
    fn old_versions_are_thinned_to_one_an_hour_with_ends_and_names_kept() {
        let version = |id: u64, from: Option<u64>, time: u64| Version { id, from, time, what: What::default(), canvas: None, name: None, state: None };
        let day = 24 * 3600;
        // Ten versions ten minutes apart, a side line from the second, a name.
        let mut list: Vec<Version> = (1..=10).map(|i| version(i, (i > 1).then(|| i - 1), day + i * 600)).collect();
        list.push(version(11, Some(2), day + 1300));
        list[2].name = Some("Sent".into());
        let mut h = History::from_file(list, Some(10), 10);
        assert!(!h.thin(day + 29 * day), "nothing is old enough");
        assert!(h.thin(day + 40 * day));
        // 5 = the last before the hour is full; 10 the last of the next.
        assert_eq!(h.versions().keys().copied().collect::<Vec<_>>(), [3, 5, 10, 11]);
        assert_eq!(h.versions().values().map(|v| v.from).collect::<Vec<_>>(), [None, Some(3), Some(5), None]);
        assert!(h.clear());
        assert_eq!(h.versions().keys().copied().collect::<Vec<_>>(), [3, 10]);
    }

    #[test]
    fn changes_are_named() {
        use crate::describe::Kind;
        let (mut doc, rect, mut h) = setup();
        let what = |h: &History| h.versions()[&h.here()].what;
        h.execute(&mut doc, move_by(rect, 1.0)).unwrap();
        assert_eq!(what(&h), What { did: Did::Moved, kind: Some(Kind::Rect), count: 1 });
        h.execute(&mut doc, Command::Delete { id: rect }).unwrap();
        assert_eq!(what(&h).did, Did::Deleted);
        h.undo(&mut doc).unwrap();
        // Drawn on the page and joined by its way onto the empty canvas: added.
        let mut o = doc.find_object(rect).unwrap().clone();
        doc.renumber(&mut o);
        let id = o.id;
        crate::edit::translate(&mut o, Length::from_mm(900.0), Length::from_mm(0.0));
        let parent = crate::edit::Parent::Page(doc.pages[0].id);
        h.execute(&mut doc, Command::Insert { parent, index: 0, object: o }).unwrap();
        let (command, _, _) = crate::items::rehome(&mut doc, 0, &[id]).expect("it lies on no page");
        h.execute_joined(&mut doc, command).unwrap();
        assert_eq!(what(&h), What { did: Did::Added, kind: Some(Kind::Rect), count: 1 });
        let (command, _) = crate::items::new_item(&mut doc);
        h.execute(&mut doc, command).unwrap();
        assert_eq!(what(&h).did, Did::CanvasAdded);
    }
}
