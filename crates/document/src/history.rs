//! Undo and redo, and the tree of everything done.
//!
//! Every state the document was in is a `Version`, with the version it was
//! made from: a tree. Undo goes to the version before, redo to the one
//! after; going back and then doing something else starts a new line, and
//! the other one stays. There is no limit to the number of lines. `Link`s
//! keep the commands between versions while the app is open; `versions.rs`
//! stores states for good; whether they are also written into the file is
//! the session's choice (the document's own switch).

use crate::describe::{describe, Did, What};
use crate::edit::{Command, EditError};
use crate::model::{Document, Id};
use crate::versions::{Pieces, State};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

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
    /// Its place in the graph, once something else was deleted (so that
    /// nothing moves); else it follows from the others (`History::places`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dot: Option<Dot>,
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

/// A version's place in the graph: its lane (0 = the leftmost) and the
/// number of its colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dot {
    pub lane: usize,
    pub color: usize,
}

/// The graph's colours are numbered; the lines take them in turn.
pub const COLORS: usize = 8;

#[derive(Debug)]
pub struct History {
    /// A change went past the end of the canvas and was brought back (the
    /// window says so and clears it).
    pub at_edge: bool,
    /// Where texts grow from (`crate::grow`).
    pub grow: crate::grow::Grow,
    /// Where states are stored.
    pub pieces: Arc<Mutex<Pieces>>,
    /// Every step gets a new serial number, never reused (0 = "no step").
    last_serial: u64,
    /// The serial of the step the saved file matches (0 = the starting state).
    saved: u64,
    /// The item being worked in (`crate::items`): steps belong to it.
    item: Id,
    versions: BTreeMap<u64, Version>,
    /// The highest number a version had.
    last_id: u64,
    /// The version the document is at.
    here: u64,
    /// The steps whose commands are known, by the version each leads to.
    links: HashMap<u64, Link>,
    /// Which way each version was last left forward.
    next: HashMap<u64, u64>,
    /// Versions the file does not list yet, or not as they are now.
    unwritten: BTreeSet<u64>,
    /// Versions the file lists (perhaps with older details).
    listed: BTreeSet<u64>,
    /// Deleted versions the file may still list.
    gone: BTreeSet<u64>,
    /// When (in `changes`) more joined a version's step.
    joined: HashMap<u64, u64>,
    /// Counts the changes of the tree (for the list drawn from it).
    pub changes: u64,
}

/// A step between a version and the one it was made from. Its command always
/// leads AWAY from where the document is: going over it turns it round. So
/// every version that hangs together with the current one can be reached.
#[derive(Debug, Clone)]
struct Link {
    from: u64,
    /// The item it was made in; the command works there.
    item: Id,
    command: Command,
    /// The command leads from `from` to the version (else back).
    forward: bool,
    serial: u64,
}

/// Further than this, a stored state is read instead of walking there.
const LONG_WAY: usize = 50;

impl Default for History {
    fn default() -> Self {
        let first = Version { id: 1, from: None, time: now(), what: Did::Start.into(), canvas: None, name: None, dot: None, state: None };
        History {
            at_edge: false,
            grow: Default::default(),
            pieces: Arc::default(),
            last_serial: 0,
            saved: 0,
            item: Id::default(),
            versions: BTreeMap::from([(1, first)]),
            last_id: 1,
            here: 1,
            links: HashMap::new(),
            next: HashMap::new(),
            unwritten: BTreeSet::from([1]),
            listed: BTreeSet::new(),
            gone: BTreeSet::new(),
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
        let mut h = History { versions: versions.into_iter().map(|v| (v.id, v)).collect(), unwritten: BTreeSet::new(), ..History::default() };
        h.last_id = h.versions.keys().last().copied().unwrap_or(0);
        h.listed = h.versions.keys().copied().collect();
        if let Some(at) = at.filter(|a| h.versions.contains_key(a)) {
            h.here = at;
            return h;
        }
        h.here = h.new_version(Some(newest), Did::Start.into());
        h
    }

    fn new_version(&mut self, from: Option<u64>, what: What) -> u64 {
        self.last_id += 1;
        let id = self.last_id;
        let from = from.filter(|f| self.versions.contains_key(f));
        self.versions.insert(id, Version { id, from, time: now(), what, canvas: None, name: None, dot: None, state: None });
        self.unwritten.insert(id);
        id
    }

    /// From now on steps are made in this item (call it after
    /// `Document::activate`).
    pub fn work_in(&mut self, item: Id) {
        self.item = item;
    }

    /// Apply a command as a new step. Steps that were undone stay in the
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
        if let Some(mut last) = self.links.remove(&self.here) {
            last.command = settled(doc, last.command, &mut self.at_edge);
            self.links.insert(self.here, last);
        }
        self.note(doc);
    }

    /// Record a change that was already made (for example a whole drag, which
    /// moves the objects live), given the command that reverses it.
    pub fn record_done(&mut self, undo: Command) {
        let from = self.here;
        let to = self.new_version(Some(from), What::default());
        self.next.insert(from, to);
        self.link(to, from, undo);
        self.arrive(to);
    }

    /// The step that led here, with the command that reverses it.
    fn link(&mut self, to: u64, from: u64, command: Command) {
        self.last_serial += 1;
        self.links.insert(to, Link { from, item: self.item, command, forward: false, serial: self.last_serial });
    }

    fn arrive(&mut self, id: u64) {
        self.here = id;
        self.changes += 1;
    }

    /// Writes down what the latest step did and where (the list's words).
    pub fn note(&mut self, doc: &Document) {
        let Some(link) = self.links.get(&self.here) else { return };
        let Some(v) = self.versions.get_mut(&self.here).filter(|v| v.state.is_none() && v.what.did != Did::CanvasBack) else { return };
        v.what = describe(&link.command, doc);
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
        let v = &self.versions[&self.here];
        let long = v.state.is_some() && now().saturating_sub(v.time) > LONG_STEP;
        let joins = v.name.is_none() && !long && !self.has_lines(self.here);
        let last = if joins { self.links.remove(&self.here) } else { None };
        let Some(last) = last else {
            self.record_done(undo);
            self.note(doc);
            return Ok(());
        };
        // Replacing the same object again (typing letter by letter): the
        // older reverse alone already brings back the state before the
        // step, so the newer one is not kept (no copy per letter).
        let command = if covered(&undo, &last.command) { last.command } else { Command::Batch(vec![undo, last.command]) };
        if let Some(v) = self.versions.get_mut(&self.here) {
            v.state = None;
        }
        self.unwritten.insert(self.here);
        self.changes += 1;
        self.joined.insert(self.here, self.changes);
        self.link(self.here, last.from, command);
        self.note(doc);
        Ok(())
    }

    fn has_lines(&self, id: u64) -> bool {
        // (Versions made from it always have higher numbers.)
        self.versions.range(id + 1..).any(|(_, v)| v.from == Some(id))
    }

    /// The number of the latest step (to tell whether anything else was
    /// recorded since), or None when there is none.
    pub fn latest_step(&self) -> Option<u64> {
        self.links.get(&self.here).map(|s| s.serial)
    }

    /// The step before this one on its line; before the line's first step,
    /// the one it was made from.
    fn before(&self) -> Option<u64> {
        self.versions.get(&self.here)?.from.filter(|f| self.versions.contains_key(f))
    }

    /// The step after this one: where it was last left, else along its line.
    fn after(&self) -> Option<u64> {
        let last = self.next.get(&self.here).copied().filter(|n| self.versions.get(n).is_some_and(|v| v.from == Some(self.here)));
        last.or_else(|| self.versions.range(self.here + 1..).find(|(_, v)| v.from == Some(self.here)).map(|(id, _)| *id))
    }

    pub fn can_undo(&self) -> bool {
        self.before().is_some()
    }

    pub fn can_redo(&self) -> bool {
        self.after().is_some()
    }

    /// Goes to the step before (see `before`). False: this is the first.
    pub fn undo(&mut self, doc: &mut Document) -> Result<bool, EditError> {
        let here = self.here;
        let Some(before) = self.before() else { return Ok(false) };
        let done = self.move_to(doc, before)?;
        if done {
            self.next.insert(before, here);
        }
        Ok(done)
    }

    /// Goes to the step after. False: the line ends here.
    pub fn redo(&mut self, doc: &mut Document) -> Result<bool, EditError> {
        let Some(after) = self.after() else { return Ok(false) };
        self.move_to(doc, after)
    }

    /// Takes back the latest step as if it had never been (a drag that
    /// changes the document live replaces its own step again and again):
    /// nothing to redo, and no line in the tree.
    pub fn take_back(&mut self, doc: &mut Document) -> Result<bool, EditError> {
        let step = self.here;
        let done = self.undo(doc)?;
        if done && !self.has_lines(step) {
            self.versions.remove(&step);
            self.links.remove(&step);
            self.unwritten.remove(&step);
            self.next.retain(|_, to| *to != step);
            if self.last_id == step {
                self.last_id -= 1;
            }
        }
        Ok(done)
    }

    /// The links from here to a version, in order: each leads the way its
    /// command goes. None: they do not hang together.
    fn way_to(&self, id: u64) -> Option<Vec<u64>> {
        let back = |at: u64| self.links.get(&at).filter(|l| !l.forward).map(|l| l.from);
        // Forward to it from the nearest version on the way back from here.
        let (mut at, mut forward) = (id, Vec::new());
        let mut on_the_way = HashMap::from([(self.here, 0usize)]);
        let (mut k, mut home) = (self.here, Vec::new());
        while let Some(before) = back(k) {
            home.push(k);
            on_the_way.insert(before, home.len());
            k = before;
        }
        while !on_the_way.contains_key(&at) {
            forward.push(at);
            at = self.links.get(&at).filter(|l| l.forward)?.from;
        }
        home.truncate(on_the_way[&at]);
        home.extend(forward.into_iter().rev());
        Some(home)
    }

    /// Puts the document in the state of a version. If a step no longer fits
    /// the document (a bug elsewhere), all steps are forgotten.
    fn move_to(&mut self, doc: &mut Document, id: u64) -> Result<bool, EditError> {
        if id == self.here || !self.versions.contains_key(&id) {
            return Ok(false);
        }
        let way = self.way_to(id);
        let all_stored = || self.versions.values().all(|v| v.state.is_some());
        if let Some(way) = way.filter(|w| w.len() <= LONG_WAY || !all_stored()) {
            for step in way {
                let Some(link) = self.links.get(&step).cloned() else { break };
                match run(doc, link.item, link.command) {
                    Ok(command) => {
                        let to = if link.forward { step } else { link.from };
                        self.links.insert(step, Link { command, forward: !link.forward, ..link });
                        self.arrive(to);
                    }
                    Err(e) => {
                        self.forget_steps();
                        return Err(e);
                    }
                }
            }
            self.item = doc.item.id;
            return Ok(true);
        }
        // From what is stored. What is not stored yet is, first: no steps
        // lead to it from there.
        if self.versions[&id].state.is_none() {
            return Ok(false);
        }
        self.store_all(doc);
        let Some(there) = self.stored(doc, id) else { return Ok(false) };
        (Command::SetWhole { doc: Box::new(there) }).apply(doc)?;
        self.links.clear();
        self.item = doc.item.id;
        self.arrive(id);
        Ok(true)
    }

    fn store_all(&mut self, doc: &Document) {
        if let Some(u) = self.unstored(doc) {
            let (done, changes) = (u.store(&self.pieces, None), self.changes);
            self.now_stored(done, changes);
        }
    }

    /// A stored version's document, with the pictures and fonts of `doc`.
    fn stored(&self, doc: &Document, id: u64) -> Option<Document> {
        let state = self.versions.get(&id)?.state.as_ref()?;
        let mut there = self.pieces.lock().ok()?.document(state)?;
        there.image_data = doc.image_data.clone();
        there.font_data = doc.font_data.clone();
        there.originals = doc.originals.clone();
        there.picture_kinds = doc.picture_kinds.clone();
        crate::load::get_ready(&mut there);
        Some(there)
    }

    /// The steps no longer fit the document: only what is stored stays, and
    /// the document as it is now is a new version.
    fn forget_steps(&mut self) {
        let from = self.here;
        self.links.clear();
        self.versions.retain(|_, v| v.state.is_some());
        // (Lines whose start went away begin where they are.)
        let ids: BTreeSet<u64> = self.versions.keys().copied().collect();
        for v in self.versions.values_mut() {
            v.from = v.from.filter(|f| ids.contains(f));
        }
        self.unwritten.retain(|id| ids.contains(id));
        let id = self.new_version(Some(from), Did::Changed.into());
        self.arrive(id);
    }

    /// The serial of the step the document is at now.
    fn current(&self) -> u64 {
        self.latest_step().unwrap_or(0)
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

    /// Goes to another version. It is not a step itself: undo and redo go on
    /// along the lines from there. False: it is already there, or cannot be
    /// reached.
    pub fn go_to(&mut self, doc: &mut Document, id: u64) -> bool {
        if !self.move_to(doc, id).unwrap_or(false) {
            return false;
        }
        // Worked in then: the canvas that version changed (as undo does).
        let changed = self.versions[&id].canvas.as_ref().and_then(|c| doc.item_index(c.0));
        if let Some(i) = changed.filter(|i| *i != doc.place) {
            doc.leave_editing();
            doc.activate(i);
        }
        self.item = doc.item.id;
        // The way here is the way forward again.
        let mut at = id;
        while let Some(before) = self.versions.get(&at).and_then(|v| v.from) {
            self.next.insert(before, at);
            at = before;
        }
        true
    }

    /// The document as it was at a version.
    pub fn document_at(&self, doc: &Document, id: u64) -> Option<Document> {
        let mut now = doc.clone();
        now.leave_editing();
        if let Some(there) = self.stored(doc, id).filter(|_| id != self.here) {
            return Some(there);
        }
        for step in self.way_to(id)? {
            let link = &self.links[&step];
            run(&mut now, link.item, link.command.clone()).ok()?;
        }
        Some(now)
    }

    /// Everything not stored yet, with the ways to it, to be stored on
    /// another thread. None: all is stored.
    pub fn unstored(&self, doc: &Document) -> Option<Unstored> {
        let mut wanted: BTreeSet<u64> = self.versions.values().filter(|v| v.state.is_none()).map(|v| v.id).collect();
        if wanted.is_empty() {
            return None;
        }
        // From each version, the steps leading away from it.
        let mut ways: HashMap<u64, Vec<(u64, &Link)>> = HashMap::new();
        for (&to, l) in &self.links {
            let (near, far) = if l.forward { (l.from, to) } else { (to, l.from) };
            ways.entry(near).or_default().push((far, l));
        }
        let first = wanted.remove(&self.here);
        // (Found nearest first; `.1`: the one it was reached from.)
        let mut reached: Vec<(u64, usize, Option<&Link>)> = vec![(self.here, 0, None)];
        let mut k = 0;
        while k < reached.len() && !wanted.is_empty() {
            for &(to, link) in ways.get(&reached[k].0).into_iter().flatten() {
                wanted.remove(&to);
                reached.push((to, k, Some(link)));
            }
            k += 1;
        }
        // Only the ways that lead to something wanted.
        let stored = |id: u64| self.versions.get(&id).is_none_or(|v| v.state.is_some());
        let mut needed = vec![false; reached.len()];
        for i in (1..reached.len()).rev() {
            needed[i] |= !stored(reached[i].0);
            if needed[i] {
                needed[reached[i].1] = true;
            }
        }
        let mut plan: Vec<Way> = Vec::new();
        let mut place = vec![0usize; reached.len()];
        for (i, &(id, parent, link)) in reached.iter().enumerate() {
            if let Some(link) = link.filter(|_| needed[i]) {
                plan.push(Way { from: place[parent], item: link.item, command: link.command.clone(), id, store: !stored(id) });
                place[i] = plan.len();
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
        self.unwritten().into_iter().filter(|v| v.state.is_some()).collect()
    }

    /// Does the file list this version?
    pub fn is_listed(&self, id: u64) -> bool {
        self.listed.contains(&id)
    }

    /// Deleted versions the file may still list.
    pub fn gone(&self) -> Vec<u64> {
        self.gone.iter().copied().collect()
    }

    /// These are in the file now, and these no longer.
    pub fn written(&mut self, list: &[Version], gone: &[u64]) {
        for v in list {
            self.listed.insert(v.id);
            if self.versions.get(&v.id) == Some(v) {
                self.unwritten.remove(&v.id);
            }
        }
        for id in gone {
            self.gone.remove(id);
            self.listed.remove(id);
        }
    }

    /// The file holds nothing of the history (any more).
    pub fn nothing_written(&mut self) {
        self.unwritten = self.versions.keys().copied().collect();
        self.gone.clear();
        self.listed.clear();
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

    /// Where each version is in the graph. Given in the order things were
    /// done, depending only on what came before: what is there never moves.
    pub fn places(&self) -> BTreeMap<u64, Dot> {
        let mut dots: BTreeMap<u64, Dot> = BTreeMap::new();
        // Up to which version each lane is in use.
        let mut until: Vec<u64> = Vec::new();
        let mut went_on = BTreeSet::new();
        let mut last_color = None;
        for v in self.versions.values() {
            let from = v.from.filter(|f| dots.contains_key(f));
            let below = from.map(|f| dots[&f]);
            // The first step made from a version goes on with its line, in
            // its colour; any other starts a line.
            let first = from.is_some_and(|f| went_on.insert(f));
            let start = from.unwrap_or(v.id - 1);
            let dot = v.dot.unwrap_or_else(|| {
                // Its own lane, unless another line went through there
                // meanwhile; else the leftmost one free from there on.
                let own = below.map(|d| d.lane).filter(|&l| first && until[l] <= start);
                let lane = own.or_else(|| until.iter().position(|&u| u <= start)).unwrap_or(until.len());
                let color = below.filter(|_| first).map_or_else(|| last_color.map_or(0, |c| (c + 1) % COLORS), |d| d.color);
                // (Never the colour of the line it leaves.)
                let same = !first && below.is_some_and(|d| d.color == color);
                Dot { lane, color: if same { (color + 1) % COLORS } else { color } }
            });
            if until.len() <= dot.lane {
                until.resize(dot.lane + 1, 0);
            }
            until[dot.lane] = v.id;
            if below.is_none_or(|d| d.color != dot.color) {
                last_color = Some(dot.color);
            }
            dots.insert(v.id, dot);
        }
        dots
    }

    /// Something is about to go: the others keep their places.
    fn keep_places(&mut self) {
        for (id, dot) in self.places() {
            if let Some(v) = self.versions.get_mut(&id).filter(|v| v.dot.is_none()) {
                v.dot = Some(dot);
                self.unwritten.insert(id);
            }
        }
    }

    /// The first step of the line a version is on. None: the line begins
    /// with the document itself.
    pub fn line_start(&self, id: u64) -> Option<u64> {
        let mut at = id;
        loop {
            let from = self.versions.get(&at)?.from.filter(|f| self.versions.contains_key(f))?;
            let first = self.versions.range(from + 1..).find(|(_, v)| v.from == Some(from)).map(|(id, _)| *id);
            if first != Some(at) {
                return Some(at);
            }
            at = from;
        }
    }

    /// A version and everything made from it.
    pub fn with_all_after(&self, id: u64) -> BTreeSet<u64> {
        let mut all = BTreeSet::from([id]);
        for v in self.versions.range(id + 1..).map(|(_, v)| v) {
            if v.from.is_some_and(|f| all.contains(&f)) {
                all.insert(v.id);
            }
        }
        all
    }

    /// Deletes a version and everything made from it, for good. When the
    /// document is in there, it goes to the version before first. False:
    /// it is the very first one, or that one cannot be reached.
    pub fn delete_from(&mut self, doc: &mut Document, id: u64) -> bool {
        let Some(before) = self.versions.get(&id).and_then(|v| v.from).filter(|f| self.versions.contains_key(f)) else { return false };
        let all = self.with_all_after(id);
        if all.contains(&self.here) && !self.go_to(doc, before) {
            return false;
        }
        self.keep_places();
        self.versions.retain(|id, _| !all.contains(id));
        self.links.retain(|id, _| !all.contains(id));
        self.next.retain(|from, to| !all.contains(from) && !all.contains(to));
        self.unwritten.retain(|id| !all.contains(id));
        self.gone.extend(all);
        self.changes += 1;
        true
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
    pub fn clear(&mut self, doc: &Document) -> bool {
        // (No steps will lead to the named ones.)
        self.store_all(doc);
        self.links.clear();
        self.keep_only(|v| v.name.is_some())
    }

    fn keep_only(&mut self, keep: impl Fn(&Version) -> bool) -> bool {
        let mut needed: BTreeSet<u64> = self.links.iter().flat_map(|(to, l)| [*to, l.from]).collect();
        needed.insert(self.here);
        let gone: BTreeMap<u64, Option<u64>> = self.versions.values().filter(|v| !needed.contains(&v.id) && !keep(v)).map(|v| (v.id, v.from)).collect();
        if gone.is_empty() {
            return false;
        }
        self.keep_places();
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
        self.gone.extend(gone.into_keys());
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
    fn store(doc: &Document, history: &mut History) {
        let changes = history.changes;
        let done = history.unstored(doc).map(|u| u.store(&history.pieces, None)).unwrap_or_default();
        history.now_stored(done, changes);
    }

    #[test]
    fn undone_lines_stay_and_can_be_gone_back_to() {
        for stored in [false, true] {
            let (mut doc, rect, mut h) = setup();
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
                    store(&doc, &mut h);
                }
            }
            assert_eq!(h.versions().len(), states.len(), "nothing was lost");
            if stored {
                store(&doc, &mut h);
                assert!(h.versions().values().all(|v| v.state.is_some()));
            }
            for (id, state) in states.iter().step_by(7).chain(states.iter().rev().step_by(5)) {
                if *id == h.here() {
                    continue;
                }
                assert!(h.go_to(&mut doc, *id), "{id}");
                assert_eq!((&doc, h.here()), (state, *id));
                // From there undo and redo go along its line.
                let before = h.versions()[id].from;
                assert_eq!(h.undo(&mut doc).unwrap(), before.is_some());
                if let Some(before) = before {
                    assert_eq!((&doc, h.here()), (&states.iter().find(|s| s.0 == before).unwrap().1, before));
                    h.redo(&mut doc).unwrap();
                }
                assert_eq!((&doc, h.here()), (state, *id));
            }
            // Going on from there is a new line, and the others stay.
            h.go_to(&mut doc, 1);
            assert_eq!(at(&doc, rect), zero);
            let n = h.versions().len();
            h.execute(&mut doc, move_by(rect, 5.0)).unwrap();
            assert_eq!((h.versions().len(), h.versions()[&h.here()].from), (n + 1, Some(1)));
            assert!(h.go_to(&mut doc, states[5].0));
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
        assert!(h.go_to(&mut doc, one));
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
        assert!(h.go_to(&mut doc, 2));
    }

    #[test]
    fn old_versions_are_thinned_to_one_an_hour_with_ends_and_names_kept() {
        let version = |id: u64, from: Option<u64>, time: u64| Version { id, from, time, what: What::default(), canvas: None, name: None, dot: None, state: None };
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
        assert!(h.clear(&Document::sample()));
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

    #[test]
    fn undo_follows_the_line_and_then_the_one_it_came_from() {
        for stored in [false, true] {
            // 1 - 2 - 3 - 4, and from 2 the line 5 - 6.
            let (mut doc, rect, mut h) = setup();
            let mut states = BTreeMap::from([(1, doc.clone())]);
            for _ in 0..3 {
                h.execute(&mut doc, move_by(rect, 1.0)).unwrap();
                states.insert(h.here(), doc.clone());
            }
            h.undo(&mut doc).unwrap();
            h.undo(&mut doc).unwrap();
            for _ in 0..2 {
                h.execute(&mut doc, move_by(rect, 10.0)).unwrap();
                states.insert(h.here(), doc.clone());
            }
            if stored {
                // As after opening the file: no commands, only stored states.
                store(&doc, &mut h);
                let pieces = h.pieces.clone();
                h = History::from_file(h.versions().values().cloned().collect(), Some(6), 6);
                h.pieces = pieces;
            }
            assert!(h.go_to(&mut doc, 4));
            let walk = |h: &mut History, doc: &mut Document, back: bool| {
                let mut seen = Vec::new();
                while if back { h.undo(doc).unwrap() } else { h.redo(doc).unwrap() } {
                    assert_eq!(doc.pages, states[&h.here()].pages);
                    seen.push(h.here());
                }
                seen
            };
            assert_eq!(walk(&mut h, &mut doc, true), [3, 2, 1]);
            assert_eq!(walk(&mut h, &mut doc, false), [2, 3, 4], "forward the way it came");
            assert!(h.go_to(&mut doc, 6));
            assert_eq!(walk(&mut h, &mut doc, true), [5, 2, 1]);
            assert_eq!(walk(&mut h, &mut doc, false), [2, 5, 6]);
            // From the middle of a line, redo goes on along it.
            assert!(h.go_to(&mut doc, 3));
            assert_eq!(walk(&mut h, &mut doc, false), [4]);
        }
    }

    #[test]
    fn a_long_way_back_works_with_and_without_stored_states() {
        let (mut doc, rect, mut h) = setup();
        let start = doc.pages.clone();
        for _ in 0..3 * LONG_WAY {
            h.execute(&mut doc, move_by(rect, 1.0)).unwrap();
        }
        let (end, last) = (doc.pages.clone(), h.here());
        for stored in [false, true] {
            if stored {
                store(&doc, &mut h);
            }
            assert!(h.go_to(&mut doc, 1));
            assert_eq!(doc.pages, start);
            assert!(h.go_to(&mut doc, last));
            assert_eq!(doc.pages, end);
        }
        // And new steps after that.
        h.execute(&mut doc, move_by(rect, 1.0)).unwrap();
        h.undo(&mut doc).unwrap();
        assert_eq!(doc.pages, end);
    }

    #[test]
    fn deleting_a_branch_takes_it_all_and_moves_nothing_else() {
        // 1 - 2 - 3; from 2: 4 - 5, from 4: 6; from 1: 7.
        let (mut doc, rect, mut h) = setup();
        let mut states = BTreeMap::from([(1, doc.pages.clone())]);
        for from in [1, 2, 2, 4, 4, 1] {
            h.go_to(&mut doc, from);
            h.execute(&mut doc, move_by(rect, 1.0 + h.versions().len() as f64)).unwrap();
            states.insert(h.here(), doc.pages.clone());
        }
        let places = h.places();
        assert_eq!((h.line_start(3), h.line_start(5), h.line_start(6), h.line_start(7)), (None, Some(4), Some(6), Some(7)));
        assert_eq!(h.with_all_after(4), BTreeSet::from([4, 5, 6]));
        // The document is in it: it goes to the step before.
        h.go_to(&mut doc, 6);
        assert!(h.delete_from(&mut doc, 4));
        assert_eq!((h.here(), &doc.pages), (2, &states[&2]));
        assert_eq!(h.versions().keys().copied().collect::<Vec<_>>(), [1, 2, 3, 7]);
        assert_eq!(h.gone(), [4, 5, 6]);
        for (id, dot) in h.places() {
            assert_eq!(dot, places[&id], "version {id} stays where it was");
        }
        for id in [7, 3, 1] {
            assert!(h.go_to(&mut doc, id));
            assert_eq!(doc.pages, states[&id]);
        }
        assert!(!h.delete_from(&mut doc, 1), "never the very first");
        h.execute(&mut doc, move_by(rect, 50.0)).unwrap();
        assert_eq!(h.here(), 8, "no number is used twice");
        assert_eq!(h.places()[&7], places[&7]);
    }
}
