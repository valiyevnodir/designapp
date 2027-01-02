//! The open document and its save state. Documents live in the library folder
//! and save themselves; `SaveState::Saved` is only ever set after the file has
//! been written, forced to disk, read back and found identical.

use crate::library::{self, NameError};
use document::file::{append_and_check, open_checked_from_path, replace_with, save_whole_with_history, OpenError};
use document::versions::{Carry, Head, InFile, PackBytes, Pieces, State};
use document::image::OpenFile;
use document::update::FileLayout;
use std::sync::{Arc, Mutex};
use document::history::{History, Unstored, Version};
use document::load::ContentStatus;
use document::model::Document;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveState {
    /// A new document nobody has changed: nothing to save, and nothing saved.
    Untouched,
    /// The library file matches the document exactly (checked by reading it back).
    Saved,
    /// There are changes that are not on disk yet; they are saved shortly.
    Pending,
    /// The last save failed: the changes are NOT on disk.
    Failed(SaveProblem),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveProblem {
    /// No library folder has been chosen.
    NoLibrary,
    /// The library folder no longer exists.
    LibraryMissing(PathBuf),
    /// Writing failed (no permission, disk full, ...).
    Disk(String),
    /// The file was written, but reading it back did not give the same document.
    NotConfirmed(String),
    /// Another program changed the library file after DesignApp saved it.
    /// DesignApp does not overwrite it unless the user says so.
    ChangedOnDisk(PathBuf),
}

impl fmt::Display for SaveProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SaveProblem::NoLibrary => write!(f, "No library folder has been chosen."),
            SaveProblem::LibraryMissing(dir) => {
                write!(f, "The library folder {} no longer exists.", dir.display())
            }
            SaveProblem::Disk(e) => write!(f, "{e}"),
            SaveProblem::NotConfirmed(e) => write!(
                f,
                "The file was written, but reading it back did not match ({e})."
            ),
            SaveProblem::ChangedOnDisk(file) => write!(
                f,
                "{} was changed by another program after DesignApp saved it.",
                file.display()
            ),
        }
    }
}

#[derive(Debug)]
pub struct Session {
    pub doc: Document,
    pub history: History,
    name: String,
    /// The library file the document last saved to. None until the first save.
    file: Option<PathBuf>,
    state: SaveState,
    /// Size and time of the library file as DesignApp last saved or opened it,
    /// to notice when it is deleted or changed by something else.
    stamp: Option<Stamp>,
    /// Where the library file's parts are (Step 15d-1): with it, a save adds
    /// only the changes to the end of the file. None = the next save writes
    /// the whole file.
    layout: Option<FileLayout>,
    /// Counts the saves, so a tidy-up made in the background is used only if
    /// no save came after it started.
    saves: u64,
    /// The library file, kept open: pictures safely in it are read from it
    /// instead of being kept in memory (Step 15d-2).
    open_file: Option<Arc<OpenFile>>,
    /// Counts the changes: a save made in the background holds the document
    /// only if none came after it started.
    changes: u64,
    /// The save running in the background (the only writer of the file:
    /// everything else that touches the file waits for it).
    saving: Option<std::thread::JoinHandle<SaveDone>>,
    keeping: Keeping,
    /// The history in the file is never thinned out.
    keep_all: bool,
    /// The version the file's history was at last (see `History::from_file`).
    file_at: u64,
    /// Something was cleared: the file is written anew without it.
    rewrite: bool,
    /// Branches were deleted: no longer listed, and written out of the file
    /// when it is closed at the latest.
    rewrite_later: bool,
    /// The history in the file could not be read any more (the window says
    /// so and clears it).
    pub history_lost: bool,
}

/// Is the version history written into the file (the document's switch)?
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keeping {
    /// No: it is forgotten when the document is closed.
    No,
    /// With every save.
    Yes,
    /// The file has one, but nothing is added to it.
    Paused,
}

/// A save in the background stores about this long at most; the rest
/// follows with the next one.
const STORE_FOR: std::time::Duration = std::time::Duration::from_secs(3);

/// What one save adds to the history in the file.
struct Batch {
    unstored: Option<Unstored>,
    /// All versions the file does not list as they are.
    versions: Vec<Version>,
    gone: Vec<u64>,
    at: u64,
    changes: u64,
    pieces: Arc<Mutex<Pieces>>,
    keep_all: bool,
}

/// What was stored and written of a `Batch`.
#[derive(Default)]
struct BatchDone {
    stored: Vec<(u64, State)>,
    changes: u64,
    written: Vec<Version>,
    gone: Vec<u64>,
    at: u64,
}

impl Batch {
    /// Stores the states and makes the pack for the file.
    fn carry(self, limit: Option<std::time::Duration>) -> Option<(Carry, BatchDone)> {
        let stored = self.unstored.map(|u| u.store(&self.pieces, limit)).unwrap_or_default();
        let mut written = self.versions;
        for (id, state) in &stored {
            if let Some(v) = written.iter_mut().find(|v| v.id == *id) {
                v.state = Some(state.clone());
            }
        }
        written.retain(|v| v.state.is_some());
        let mut pieces = self.pieces.lock().ok()?;
        let (pictures, fonts) = pieces.needs(written.iter().filter_map(|v| v.state.as_ref()))?;
        let pack = pieces.new_pack(&Head { at: self.at, versions: written.clone(), gone: self.gone.clone() });
        Some((Carry { packs: vec![pack], pictures, fonts, paused: false, keep_all: self.keep_all }, BatchDone { stored, changes: self.changes, written, gone: self.gone, at: self.at }))
    }
}

/// The whole history for a file written anew.
#[derive(Clone)]
struct Whole {
    head: Head,
    paused: bool,
    keep_all: bool,
    pieces: Arc<Mutex<Pieces>>,
}

impl Whole {
    fn carry(&self) -> Result<Carry, SaveProblem> {
        let make = || {
            let mut pieces = self.pieces.lock().ok()?;
            let (pictures, fonts) = pieces.needs(self.head.versions.iter().filter_map(|v| v.state.as_ref()))?;
            Some(Carry { packs: pieces.all_packs(&self.head)?, pictures, fonts, paused: self.paused, keep_all: self.keep_all })
        };
        make().ok_or_else(|| SaveProblem::NotConfirmed("the version history could not be read".to_string()))
    }
}

type Streams = std::collections::BTreeMap<document::update::ObjectId, document::image::Span>;

/// A save made in the background: the changes added to the end of the file
/// and read back, like a save in the foreground.
struct SaveDone {
    target: PathBuf,
    changes: u64,
    before: FileLayout,
    result: Result<Added, SaveProblem>,
    stamp: Option<Stamp>,
    batch: BatchDone,
}

/// What adding to the end of the file gave.
struct Added {
    layout: FileLayout,
    streams: Streams,
    packs: Vec<document::update::ObjectId>,
}

/// A file just written and read back in full: its pictures (as places in
/// the file) and the open file.
struct Checked {
    images: std::collections::BTreeMap<String, document::image::ImageBytes>,
    originals: std::collections::BTreeMap<String, Arc<document::image::Original>>,
    file: Option<Arc<OpenFile>>,
    /// The history read back, when one was written.
    pieces: Option<Pieces>,
}

/// A tidy-up to run in the background: the whole file written anew, without
/// the parts later saves replaced (`Session::tidy_job`).
pub struct TidyJob {
    doc: Document,
    target: PathBuf,
    saves: u64,
    history: Option<Whole>,
}

/// A finished tidy-up, to hand back to `Session::finish_tidy`.
pub struct TidyDone {
    target: PathBuf,
    ready: PathBuf,
    saves: u64,
    result: Result<(FileLayout, Checked), SaveProblem>,
}

impl TidyJob {
    /// Writes the whole file next to the library file (hidden) and checks it
    /// fully by reading it back. Runs on any thread.
    pub fn run(self) -> TidyDone {
        let mut name = std::ffi::OsString::from(".");
        name.push(self.target.file_name().unwrap_or_default());
        name.push(".tidy");
        let ready = self.target.with_file_name(name);
        let result = write_whole(&self.doc, self.history.as_ref(), &ready);
        if result.is_err() {
            let _ = fs::remove_file(&ready);
        }
        TidyDone { target: self.target, ready, saves: self.saves, result }
    }
}

/// A quick fingerprint of a file on disk: its size and last-change time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    len: u64,
    modified: Option<SystemTime>,
}

impl Stamp {
    fn of(path: &Path) -> Option<Stamp> {
        let meta = fs::metadata(path).ok()?;
        Some(Stamp {
            len: meta.len(),
            modified: meta.modified().ok(),
        })
    }
}

impl Session {
    /// A new document. It is not saved until something changes.
    pub fn new(doc: Document, library: Option<&Path>) -> Session {
        Session {
            doc,
            history: History::new(),
            name: library::new_document_name(library),
            file: None,
            state: SaveState::Untouched,
            stamp: None,
            layout: None,
            saves: 0,
            changes: 0,
            saving: None,
            open_file: None,
            keeping: Keeping::No,
            keep_all: false,
            file_at: 0,
            rewrite: false,
            rewrite_later: false,
            history_lost: false,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn state(&self) -> &SaveState {
        &self.state
    }

    /// The library file, once the document has been saved.
    pub fn file(&self) -> Option<&Path> {
        self.file.as_deref()
    }

    /// Something in the document changed: it must be saved again.
    pub fn mark_changed(&mut self) {
        self.changes += 1;
        self.state = SaveState::Pending;
        self.history.note(&self.doc);
    }

    /// Does the document have changes that are not safely on disk?
    pub fn has_unsaved_changes(&self) -> bool {
        matches!(self.state, SaveState::Pending | SaveState::Failed(_))
    }

    /// Give the document a new name. The library file is renamed with the next save.
    pub fn rename(&mut self, new_name: &str, library: Option<&Path>) -> Result<(), NameError> {
        self.finish_saving();
        let name = library::check_name(new_name)?;
        if name == self.name {
            return Ok(());
        }
        if let Some(lib) = library {
            let target = library::file_for(lib, &name);
            let own_file = self.file.as_deref().is_some_and(|f| same_file(f, &target));
            if target.exists() && !own_file {
                return Err(NameError::Taken);
            }
        }
        self.name = name;
        self.mark_changed();
        Ok(())
    }

    /// The library folder changed: the next save goes into the new folder.
    pub fn moved_to_library(&mut self, library: &Path) {
        self.finish_saving();
        self.file = None;
        self.stamp = None;
        self.layout = None;
        self.name = library::unique_name(Some(library), &self.name);
        if self.state != SaveState::Untouched {
            self.mark_changed();
        }
    }

    /// Save now if anything needs saving. Returns the new state.
    pub fn save_now(&mut self, library: Option<&Path>) -> &SaveState {
        self.finish_saving();
        if matches!(
            self.state,
            SaveState::Untouched | SaveState::Saved | SaveState::Failed(SaveProblem::ChangedOnDisk(_))
        ) {
            return &self.state;
        }
        self.state = match self.try_save(library) {
            Ok(()) => SaveState::Saved,
            Err(problem) => SaveState::Failed(problem),
        };
        &self.state
    }

    /// Starts saving in the background (the auto-save: in a long book it
    /// takes a second or two, and the window must not stand still for it).
    /// Until it is finished the state stays Pending. False: this save has to
    /// be made with `save_now` (the first one, after a new name, after a
    /// problem), or there is nothing to save.
    pub fn save_in_background(&mut self, library: Option<&Path>) -> bool {
        if self.saving.is_some() {
            return true;
        }
        let (Some(lib), SaveState::Pending) = (library, &self.state) else { return false };
        let target = library::file_for(lib, &self.name);
        let own = self.file.as_deref().is_some_and(|f| same_file(f, &target));
        let Some(before) = self.layout.clone().filter(|_| own && self.stamp.is_some() && Stamp::of(&target) == self.stamp) else { return false };
        let (saved, changes) = (self.doc.saved_form().into_owned(), self.changes);
        let batch = self.batch();
        let job = move || {
            let (carry, batch) = batch.and_then(|b| b.carry(Some(STORE_FOR))).unzip();
            let result = add_to_end(&saved, carry.as_ref(), &target, &before);
            SaveDone { stamp: Stamp::of(&target), target, changes, before, result, batch: batch.unwrap_or_default() }
        };
        self.saving = std::thread::Builder::new().name("save".into()).spawn(job).ok();
        self.saving.is_some()
    }

    /// Is a save running in the background?
    pub fn is_saving(&self) -> bool {
        self.saving.is_some()
    }

    /// Takes over a background save if it has ended. True when it had.
    pub fn take_saved(&mut self) -> bool {
        let ended = self.saving.as_ref().is_some_and(|s| s.is_finished());
        if ended {
            self.finish_saving();
        }
        ended
    }

    /// Waits for a background save and takes it over.
    fn finish_saving(&mut self) {
        let Some(running) = self.saving.take() else { return };
        let Ok(done) = running.join() else {
            // It ended in the middle: the next save writes the whole file.
            self.layout = None;
            return;
        };
        self.history.now_stored(done.batch.stored.clone(), done.batch.changes);
        if self.file.as_deref() != Some(done.target.as_path()) {
            return;
        }
        match done.result {
            Ok(added) => {
                self.release_added(&done.before, &added.layout, &added.streams);
                self.history_added(&added, done.batch);
                self.layout = Some(added.layout);
                self.stamp = done.stamp;
                self.saves += 1;
                // (Older versions still to be stored: another save follows.)
                let all = self.keeping != Keeping::Yes || self.history.versions().values().all(|v| v.state.is_some());
                if all && self.changes == done.changes && self.state == SaveState::Pending {
                    self.state = SaveState::Saved;
                }
            }
            // (As in the foreground: the whole file is written instead.)
            Err(_) => self.layout = None,
        }
    }

    fn try_save(&mut self, library: Option<&Path>) -> Result<(), SaveProblem> {
        let lib = library.ok_or(SaveProblem::NoLibrary)?;
        if !lib.is_dir() {
            return Err(SaveProblem::LibraryMissing(lib.to_path_buf()));
        }
        let target = library::file_for(lib, &self.name);
        let renaming = self.file.clone().filter(|old| !same_file(old, &target));
        // Never overwrite a different document that happens to have this name.
        if (self.file.is_none() || renaming.is_some()) && target.exists() {
            return Err(SaveProblem::Disk(format!(
                "{} already exists in the library.",
                target.display()
            )));
        }

        // The same file as last time, unchanged since: add only the changes
        // to its end (if that fails, the whole file is written instead).
        let same = renaming.is_none() && self.file.is_some() && self.stamp.is_some() && Stamp::of(&target) == self.stamp;
        if let Some(layout) = self.layout.clone().filter(|_| same) {
            let (carry, batch) = self.batch().and_then(|b| b.carry(None)).unzip();
            let batch: BatchDone = batch.unwrap_or_default();
            self.history.now_stored(batch.stored.clone(), batch.changes);
            if let Ok(added) = add_to_end(&self.doc.saved_form(), carry.as_ref(), &target, &layout) {
                self.release_added(&layout, &added.layout, &added.streams);
                self.history_added(&added, batch);
                self.layout = Some(added.layout);
                self.stamp = Stamp::of(&target);
                self.saves += 1;
                return Ok(());
            }
        }
        self.layout = None;
        // Saved with the pages shown, also while a master is edited.
        let mut history = self.whole_history();
        if history.as_ref().is_some_and(|h| h.carry().is_err()) {
            // The history cannot be read any more: the document itself is
            // saved all the same.
            history = None;
            self.keeping = Keeping::No;
            self.history_lost = true;
        }
        let (layout, checked) = write_whole(&self.doc.saved_form(), history.as_ref(), &target)?;
        self.layout = Some(layout);
        self.whole_written(history);
        self.use_file(checked);
        self.saves += 1;

        // Only after the new file is confirmed: remove the file under the old name.
        if let Some(old) = renaming {
            let _ = fs::remove_file(old);
        }
        self.stamp = Stamp::of(&target);
        self.file = Some(target);
        Ok(())
    }

    /// Pictures that were just added to the end of the file (and read back
    /// exactly) leave memory, or the file they waited in: they are read from
    /// this file from now on.
    fn release_added(&mut self, before: &FileLayout, update_layout: &FileLayout, streams: &Streams) {
        let Some(file) = self.open_file.clone() else { return };
        for (key, (main_id, mask_id)) in &update_layout.images {
            if before.images.contains_key(key) {
                continue;
            }
            let Some(data) = self.doc.image_data.get(key) else { continue };
            let Some(&main) = streams.get(main_id) else { continue };
            let mask = mask_id.and_then(|m| streams.get(&m).copied());
            if let Some(in_file) = data.in_file(&file, main, mask) {
                self.doc.image_data.insert(key.clone(), Arc::new(in_file));
            }
        }
        for (key, id) in &update_layout.originals {
            if before.originals.contains_key(key) {
                continue;
            }
            let (Some(original), Some(&span)) = (self.doc.originals.get(key), streams.get(id)) else { continue };
            let in_file = original.in_file(&file, span);
            self.doc.originals.insert(key.clone(), Arc::new(in_file));
        }
    }

    /// A file was written whole and read back: from now on it is the open
    /// file, and every picture it holds is read from it.
    fn use_file(&mut self, checked: Checked) {
        for (key, data) in checked.images {
            if self.doc.image_data.contains_key(&key) {
                self.doc.image_data.insert(key, data);
            }
        }
        for (key, original) in checked.originals {
            if self.doc.originals.contains_key(&key) {
                self.doc.originals.insert(key, original);
            }
        }
        self.open_file = checked.file;
        if let Some(pieces) = checked.pieces {
            self.history.pieces = Arc::new(Mutex::new(pieces));
        }
    }

    // --- Version history ---------------------------------------------------

    /// What the next save adds to the history in the file.
    fn batch(&self) -> Option<Batch> {
        (self.keeping == Keeping::Yes).then(|| Batch {
            unstored: self.history.unstored(&self.doc),
            versions: self.history.unwritten(),
            gone: self.history.gone(),
            at: self.history.here(),
            changes: self.history.changes,
            pieces: self.history.pieces.clone(),
            keep_all: self.keep_all,
        })
    }

    /// A batch is safely in the file: its pieces are read from there.
    fn history_added(&mut self, added: &Added, batch: BatchDone) {
        let (Some(file), Some(span)) = (&self.open_file, added.packs.last().and_then(|id| added.streams.get(id))) else { return };
        if self.history.pieces.lock().is_ok_and(|mut p| p.written(PackBytes::InFile(file.clone(), *span))) {
            self.history.written(&batch.written, &batch.gone);
            self.file_at = batch.at;
        }
    }

    /// The history as a file written whole holds it (None: it has none).
    fn whole_history(&mut self) -> Option<Whole> {
        self.whole_history_as(self.keeping)
    }

    fn whole_history_as(&mut self, keeping: Keeping) -> Option<Whole> {
        let at = match keeping {
            Keeping::No => return None,
            Keeping::Yes => {
                let changes = self.history.changes;
                let done = self.history.unstored(&self.doc).map(|u| u.store(&self.history.pieces, None)).unwrap_or_default();
                self.history.now_stored(done, changes);
                self.history.here()
            }
            Keeping::Paused => self.file_at,
        };
        let versions = self.history.versions().values().filter(|v| v.state.is_some() && (keeping != Keeping::Paused || self.history.is_listed(v.id))).cloned().collect();
        Some(Whole { head: Head { at, versions, gone: Vec::new() }, paused: keeping == Keeping::Paused, keep_all: self.keep_all, pieces: self.history.pieces.clone() })
    }

    fn whole_written(&mut self, history: Option<Whole>) {
        self.rewrite = false;
        self.rewrite_later = false;
        if let Some(h) = history {
            let gone = self.history.gone();
            self.history.written(&h.head.versions, &gone);
            self.file_at = h.head.at;
        }
    }

    /// The history found in the file this document was read from.
    fn take_history(&mut self, found: Option<InFile>) {
        let Some(found) = found else { return };
        let Some((pieces, heads)) = Pieces::read(&found.packs) else { return };
        let Some(at) = heads.last().map(|h| h.at) else { return };
        // (Listed again with a new name: the newest counts.)
        let versions = document::versions::listed(&heads);
        self.history = History::from_file(versions.into_values().collect(), (!found.paused).then_some(at), at);
        self.keep_all = found.keep_all;
        if !found.keep_all {
            self.history.thin(document::history::now());
        }
        self.history.pieces = Arc::new(Mutex::new(pieces));
        self.keeping = if found.paused { Keeping::Paused } else { Keeping::Yes };
        self.file_at = at;
        for (key, bytes) in found.fonts {
            self.doc.font_data.entry(key).or_insert(bytes);
        }
    }

    /// Is everything kept, however old (else 30 days, then one an hour)?
    pub fn keeps_all(&self) -> bool {
        self.keep_all
    }

    /// (What is too old goes when the file is opened the next time.)
    pub fn set_keep_all(&mut self, on: bool) {
        if self.keep_all == on {
            return;
        }
        self.finish_saving();
        self.keep_all = on;
        if let Some(h) = self.layout.as_mut().and_then(|l| l.history.as_mut()) {
            h.keep_all = on;
        }
        self.mark_changed();
    }

    pub fn keeping(&self) -> Keeping {
        self.keeping
    }

    /// The document's switch. Off with `forget`: the file loses what it has
    /// of the history (this window still knows it until it is closed).
    pub fn keep_history(&mut self, on: bool, forget: bool) {
        self.finish_saving();
        let before = self.keeping;
        self.keeping = match (on, before) {
            (true, _) => Keeping::Yes,
            (false, Keeping::No) => Keeping::No,
            (false, _) if forget => Keeping::No,
            (false, _) => Keeping::Paused,
        };
        if self.keeping == before {
            return;
        }
        if before == Keeping::No && self.history.pieces.lock().is_ok_and(|p| p.has_packs()) {
            // (Pieces of an earlier file: written whole, with all of them.)
            self.layout = None;
        }
        match (self.keeping, self.layout.as_mut()) {
            (Keeping::No, layout) => {
                if let Ok(mut p) = self.history.pieces.lock() {
                    p.into_memory();
                }
                self.history.nothing_written();
                // The next save no longer names it; then the file is
                // written anew without it.
                if let Some(l) = layout {
                    l.history = None;
                }
                self.rewrite = true;
            }
            (Keeping::Paused, Some(l)) => {
                if let Some(h) = &mut l.history {
                    h.paused = true;
                }
            }
            _ => {}
        }
        self.mark_changed();
    }

    /// Goes to another version of the document.
    pub fn go_to_version(&mut self, id: u64) -> bool {
        self.history.go_to(&mut self.doc, id)
    }

    /// The document as it was at a version.
    pub fn document_at(&self, id: u64) -> Option<Document> {
        self.history.document_at(&self.doc, id)
    }

    /// Puts one canvas back as it was at a version (`beside`: as a new
    /// canvas with this name, right of the one it is now). One undo step.
    pub fn bring_back_canvas(&mut self, id: u64, canvas: document::model::Id, beside: Option<String>) -> bool {
        let new = self.document_at(id).and_then(|then| document::items::with_item_from(&self.doc, &then, canvas, beside));
        let Some(new) = new else { return false };
        let done = self.history.execute(&mut self.doc, document::edit::Command::SetWhole { doc: Box::new(new) }).is_ok();
        if done {
            self.history.work_in(self.doc.item.id);
            self.history.note_canvas_back();
        }
        done
    }

    /// Names a version (None or empty: no name).
    pub fn name_version(&mut self, id: u64, name: &str) -> bool {
        let name = Some(name.trim()).filter(|n| !n.is_empty()).map(str::to_string);
        let done = self.history.set_name(id, name);
        if done && self.keeping == Keeping::Yes {
            self.mark_changed();
        }
        done
    }

    /// How many versions "Clear old versions" takes away, and about how
    /// many bytes smaller the file gets.
    pub fn old_versions(&self) -> (usize, u64) {
        let here = self.history.here();
        let stays = |v: &&Version| v.id == here || v.name.is_some();
        let versions = self.history.versions();
        let count = versions.values().filter(|v| !stays(v)).count();
        if self.keeping == Keeping::No {
            return (count, 0);
        }
        let Ok(mut pieces) = self.history.pieces.lock() else { return (count, 0) };
        let Some((all, _)) = pieces.needs(versions.values().filter_map(|v| v.state.as_ref())) else { return (count, 0) };
        let Some((kept, _)) = pieces.needs(versions.values().filter(stays).filter_map(|v| v.state.as_ref())) else { return (count, 0) };
        let kept: std::collections::HashSet<String> = kept.into_iter().chain(document::image::used_images(&self.doc)).collect();
        let pictures: u64 = all.iter().filter(|k| !kept.contains(*k)).filter_map(|k| self.doc.image_data.get(k)).map(|d| d.size_in_file()).sum();
        // (Of the states themselves, those that stay take their share.)
        let states = pieces.bytes_in_file() * count as u64 / versions.len().max(1) as u64;
        (count, pictures + states)
    }

    /// Clears all versions but the current one and the named ones, for good.
    pub fn clear_versions(&mut self) {
        self.finish_saving();
        if self.history.clear(&self.doc) && self.keeping != Keeping::No {
            self.rewrite = true;
            self.mark_changed();
        }
    }

    /// Deletes a version and everything made from it, for good (see
    /// `History::delete_from`).
    pub fn delete_branch(&mut self, id: u64) -> bool {
        self.finish_saving();
        if !self.history.delete_from(&mut self.doc, id) {
            return false;
        }
        let versions = self.history.versions();
        if !versions.contains_key(&self.file_at) {
            self.file_at = versions.keys().rev().find(|id| self.history.is_listed(**id)).copied().unwrap_or(self.history.here());
        }
        match self.keeping {
            Keeping::No => {}
            Keeping::Yes => self.rewrite_later = true,
            // (Nothing is added to it: it can only be written anew.)
            Keeping::Paused => self.rewrite = true,
        }
        self.mark_changed();
        true
    }

    /// Writes a copy of the document to `path`, with its history or without.
    pub fn save_copy(&mut self, path: &Path, with_history: bool) -> Result<(), SaveProblem> {
        self.finish_saving();
        // (Asked for: also when the switch is off.)
        let keeping = if self.keeping == Keeping::No { Keeping::Yes } else { self.keeping };
        let history = if with_history { self.whole_history_as(keeping) } else { None };
        write_whole(&self.doc.saved_form(), history.as_ref(), path).map(|_| ())
    }

    /// How many pictures are kept in memory (not read from the file).
    pub fn pictures_in_memory(&self) -> usize {
        self.doc.image_data.values().filter(|d| !d.is_in_file()).count()
    }

    /// A tidy-up to run in the background, when the replaced parts in the
    /// file have added up (`FileLayout::tidy_due`) and everything is saved.
    pub fn tidy_job(&mut self) -> Option<TidyJob> {
        if self.state != SaveState::Saved || !self.layout.as_ref().is_some_and(|l| self.rewrite || l.tidy_due()) {
            return None;
        }
        Some(TidyJob { doc: self.doc.saved_form().into_owned(), target: self.file.clone()?, saves: self.saves, history: self.whole_history() })
    }

    /// A background tidy-up finished: its file replaces the library file if
    /// nothing was saved meanwhile and the file is unchanged; else it is
    /// thrown away (a later tidy-up tries again).
    pub fn finish_tidy(&mut self, done: TidyDone) {
        let current = self.saves == done.saves
            && self.state == SaveState::Saved
            && self.file.as_deref() == Some(done.target.as_path())
            && Stamp::of(&done.target) == self.stamp;
        match done.result {
            Ok((layout, checked)) if current && replace_with(&done.ready, &done.target).is_ok() => {
                if let Some(f) = &checked.file {
                    f.set_path(&done.target);
                }
                self.layout = Some(layout);
                self.use_file(checked);
                self.rewrite = false;
                self.rewrite_later = false;
                // (Written without them.)
                let gone = self.history.gone();
                self.history.written(&[], &gone);
                self.stamp = Stamp::of(&done.target);
            }
            _ => {
                let _ = fs::remove_file(&done.ready);
                // A failed tidy-up is tried again only after more changes.
                if let Some(l) = self.layout.as_mut().filter(|_| current) {
                    l.dead = 0;
                }
            }
        }
    }

    /// When the document is closed: write the whole file anew if a tenth of it
    /// is replaced parts, or it carries pictures no shape uses any more (kept
    /// until now for undo). Only when everything is saved; a failure leaves the file as it
    /// is (it is complete either way).
    pub fn tidy_now(&mut self) {
        let Some(layout) = &self.layout else { return };
        let mut used: std::collections::HashSet<String> = document::image::used_images(&self.doc).into_iter().collect();
        if self.keeping != Keeping::No {
            let states = self.history.versions().values().filter_map(|v| v.state.as_ref());
            let Some((older, _)) = self.history.pieces.lock().ok().and_then(|mut p| p.needs(states)) else { return };
            used.extend(older);
        }
        let clear: Vec<String> = document::clear::used(&self.doc).iter().map(|(k, c)| c.key(k)).collect();
        let unused = layout.images.keys().any(|k| !used.contains(k) && !clear.contains(k));
        if self.state != SaveState::Saved || (!layout.tidy_due_on_close() && !unused && !self.rewrite && !self.rewrite_later) {
            return;
        }
        let Some(target) = self.file.clone() else { return };
        let history = self.whole_history();
        let done = TidyJob { doc: self.doc.saved_form().into_owned(), target, saves: self.saves, history }.run();
        self.finish_tidy(done);
    }

    /// Bytes of replaced parts the library file carries (for tests and timing).
    pub fn dead_bytes(&self) -> u64 {
        self.layout.as_ref().map_or(0, |l| l.dead)
    }

    /// Check that the library file is still there and unchanged since the last
    /// save. Returns true if the save state changed:
    /// - file deleted, folder still there: Pending (it will simply be saved again);
    /// - folder deleted: Failed(LibraryMissing);
    /// - file changed by another program: Failed(ChangedOnDisk).
    pub fn check_disk(&mut self, library: Option<&Path>) -> bool {
        if self.state != SaveState::Saved {
            return false;
        }
        let Some(file) = self.file.clone() else {
            return false;
        };
        let now = Stamp::of(&file);
        if now.is_some() && now == self.stamp {
            return false;
        }
        self.state = match (now, library) {
            (Some(_), _) => SaveState::Failed(SaveProblem::ChangedOnDisk(file)),
            (None, Some(lib)) if !lib.is_dir() => {
                SaveState::Failed(SaveProblem::LibraryMissing(lib.to_path_buf()))
            }
            (None, _) => SaveState::Pending,
        };
        true
    }

    /// The user chose to save DesignApp's version over a file another program changed.
    pub fn overwrite_changed_file(&mut self, library: Option<&Path>) -> &SaveState {
        if matches!(self.state, SaveState::Failed(SaveProblem::ChangedOnDisk(_))) {
            self.state = SaveState::Pending;
        }
        self.save_now(library)
    }
}

/// Adds the changes to the end of the library file and checks them: the
/// added bytes read back from the disk are exactly the ones written, and
/// the editable data in them is exactly this document. (The whole file is
/// read back and checked at each tidy-up.)
fn add_to_end(saved: &Document, carry: Option<&Carry>, target: &Path, layout: &FileLayout) -> Result<Added, SaveProblem> {
    let update = document::update::Prepared::update_with(saved, layout, carry).map_err(|e| SaveProblem::Disk(e.to_string()))?;
    let written = append_and_check(target, layout.len, &update).map_err(|e| SaveProblem::Disk(e.to_string()))?;
    let envelope: serde_json::Value =
        serde_json::from_slice(update.json()).map_err(|e| SaveProblem::NotConfirmed(e.to_string()))?;
    let data: Document = envelope
        .get("document")
        .cloned()
        .ok_or_else(|| SaveProblem::NotConfirmed("no document data".to_string()))
        .and_then(|v| serde_json::from_value(v).map_err(|e| SaveProblem::NotConfirmed(e.to_string())))?;
    if data != without_bytes(saved) {
        return Err(SaveProblem::NotConfirmed("the document data differs".to_string()));
    }
    Ok(Added { layout: written.layout, streams: written.streams, packs: written.packs })
}

/// Writes a whole file and reads all of it back.
fn write_whole(saved: &Document, history: Option<&Whole>, target: &Path) -> Result<(FileLayout, Checked), SaveProblem> {
    let carry = history.map(Whole::carry).transpose()?;
    let layout = save_whole_with_history(saved, carry.as_ref(), target).map_err(|e| SaveProblem::Disk(e.to_string()))?;
    Ok((layout, confirm(target, saved, history.zip(carry.as_ref()))?))
}

/// Read the file back and check that it holds exactly this document.
fn confirm(path: &Path, doc: &Document, history: Option<(&Whole, &Carry)>) -> Result<Checked, SaveProblem> {
    let loaded =
        open_checked_from_path(path).map_err(|e| SaveProblem::NotConfirmed(e.to_string()))?;
    if loaded.status != ContentStatus::Unchanged {
        return Err(SaveProblem::NotConfirmed("the pages differ".to_string()));
    }
    // The data must be identical. The font files are checked on their own:
    // the file holds every font that may be shared (also the built-in one,
    // whose bytes the document in memory does not keep), and each is found
    // by its bytes (its key), so finding it means it came back exactly.
    let mut loaded_doc = loaded.document;
    let loaded_fonts = std::mem::take(&mut loaded_doc.font_data);
    let loaded_images = std::mem::take(&mut loaded_doc.image_data);
    let loaded_originals = std::mem::take(&mut loaded_doc.originals);
    loaded_doc.picture_kinds.clear();
    if loaded_doc != without_bytes(doc) {
        return Err(SaveProblem::NotConfirmed("the document data differs".to_string()));
    }
    for font in doc.fonts.iter().filter(|f| f.stored()) {
        let expected = document::text::font_bytes(doc, &font.key).is_some();
        if expected && !loaded_fonts.contains_key(&font.key) {
            return Err(SaveProblem::NotConfirmed(format!("the font {} {} is missing", font.family, font.style)));
        }
    }
    // Every picture a shape uses came back exactly: read from the file and
    // checked against its key (which covers every byte).
    let older = history.map_or(&[][..], |(_, c)| &c.pictures);
    let shown = document::image::used_images(doc);
    for key in shown.iter().chain(older.iter().filter(|k| !shown.contains(k))).cloned() {
        if doc.image_data.contains_key(&key) && !loaded_images.get(&key).is_some_and(|d| d.in_memory().is_some_and(|m| m.key() == key)) {
            return Err(SaveProblem::NotConfirmed("a picture did not come back exactly".to_string()));
        }
        // Its original file too, when it keeps one (read and checked).
        if let Some(original) = doc.originals.get(&key) {
            let back = loaded_originals.get(&key).filter(|o| o.name == original.name).and_then(|o| o.bytes());
            if !back.is_some_and(|b| document::image::bytes_key(&b) == original.key()) {
                return Err(SaveProblem::NotConfirmed("a picture's original file did not come back exactly".to_string()));
            }
        }
    }
    // The history: the same versions, and every piece they need.
    let pieces = match (history, &loaded.history) {
        (None, None) => None,
        (Some((whole, _)), Some(found)) => {
            let differs = || SaveProblem::NotConfirmed("the version history differs".to_string());
            let (mut pieces, heads) = Pieces::read(&found.packs).ok_or_else(differs)?;
            if heads.last() != Some(&whole.head) || pieces.all_packs(&whole.head).is_none() {
                return Err(differs());
            }
            Some(pieces)
        }
        _ => return Err(SaveProblem::NotConfirmed("the version history differs".to_string())),
    };
    Ok(Checked { images: loaded_images, originals: loaded_originals, file: loaded.file, pieces })
}

/// The document without its font and picture bytes (which are not part of
/// the editable data: they are checked on their own). Pictures no shape uses
/// any more are not saved anyway (undo keeps them in memory).
fn without_bytes(doc: &Document) -> Document {
    let mut d = doc.clone();
    d.font_data.clear();
    d.image_data.clear();
    d.originals.clear();
    d.picture_kinds.clear();
    d
}

fn same_file(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y)
}

/// The result of opening a file.
#[derive(Debug)]
pub struct Opened {
    pub session: Session,
    /// Another program changed the file's pages after DesignApp saved it.
    pub changed_outside: bool,
    /// The file was outside the library, so a copy was made there; the original
    /// is never touched.
    pub copied_into_library: bool,
}

/// Open a file. A file in the library is edited in place. A file from elsewhere
/// becomes a copy in the library (named after it), unless the library already
/// has an identical copy under that name, which is then opened instead.
pub fn open(path: &Path, library: Option<&Path>) -> Result<Opened, OpenError> {
    let mut opened = open_file(path, library)?;
    opened.session.history.work_in(opened.session.doc.item.id);
    Ok(opened)
}

fn open_file(path: &Path, library: Option<&Path>) -> Result<Opened, OpenError> {
    let loaded = open_checked_from_path(path)?;
    let changed_outside = loaded.status == ContentStatus::ChangedOutside;
    let (recovered, layout, open_file, history) = (loaded.recovered, loaded.layout, loaded.file, loaded.history);
    let doc = loaded.document;

    if let Some(lib) = library.filter(|lib| library::is_in_library(lib, path)) {
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| library::new_document_name(Some(lib)));
        let mut session = Session {
            doc,
            history: History::new(),
            name,
            file: Some(path.to_path_buf()),
            stamp: Stamp::of(path),
            // If the pages were changed outside, the file does not match what
            // we show: save again so the file and the screen agree. The same
            // for a file whose newest version was cut off (written anew).
            state: if changed_outside || recovered {
                SaveState::Pending
            } else {
                SaveState::Saved
            },
            layout: if changed_outside { None } else { layout },
            saves: 0,
            changes: 0,
            saving: None,
            open_file,
            keeping: Keeping::No,
            keep_all: false,
            file_at: 0,
            rewrite: false,
            rewrite_later: false,
            history_lost: false,
        };
        session.take_history(history);
        return Ok(Opened {
            session,
            changed_outside,
            copied_into_library: false,
        });
    }

    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .and_then(|s| library::check_name(&s).ok())
        .unwrap_or_else(|| library::new_document_name(library));

    // Opening the same outside file again: reuse its identical library copy.
    if let Some(lib) = library {
        let existing = library::file_for(lib, &stem);
        if let Ok(copy) = open_checked_from_path(&existing) {
            if copy.document == doc && copy.status == ContentStatus::Unchanged {
                let mut session = Session {
                    doc,
                    history: History::new(),
                    name: stem,
                    stamp: Stamp::of(&existing),
                    file: Some(existing),
                    state: SaveState::Saved,
                    layout: copy.layout,
                    saves: 0,
                    changes: 0,
                    saving: None,
                    open_file: copy.file,
                    keeping: Keeping::No,
                    keep_all: false,
                    file_at: 0,
                    rewrite: false,
                    rewrite_later: false,
            history_lost: false,
                };
                session.take_history(copy.history);
                return Ok(Opened {
                    session,
                    changed_outside,
                    copied_into_library: false,
                });
            }
        }
    }

    let mut session = Session {
        doc,
        history: History::new(),
        name: library::unique_name(library, &stem),
        file: None,
        state: SaveState::Pending,
        stamp: None,
        layout: None,
        saves: 0,
        changes: 0,
        saving: None,
        open_file: None,
        keeping: Keeping::No,
        keep_all: false,
        file_at: 0,
        rewrite: false,
        rewrite_later: false,
            history_lost: false,
    };
    session.take_history(history);
    Ok(Opened {
        session,
        changed_outside,
        copied_into_library: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir;
    use document::units::Length;

    fn blank() -> Document {
        let mut doc = Document::new();
        doc.add_page(Length::from_mm(210.0), Length::from_mm(297.0));
        doc
    }

    #[test]
    fn documents_with_text_are_saved_and_confirmed() {
        // The file read back carries the stored font files (here the
        // built-in Source Sans 3, which the document in memory does not keep
        // as bytes): that must still count as identical.
        let lib = test_dir::fresh("with-text");
        let mut s = Session::new(document::text::sample_document(), Some(&lib));
        s.mark_changed();
        assert_eq!(s.save_now(Some(&lib)), &SaveState::Saved);
        // And again after a change.
        s.doc.pages[0].objects.pop();
        s.mark_changed();
        assert_eq!(s.save_now(Some(&lib)), &SaveState::Saved);
    }

    fn wait_saved(s: &mut Session) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while !s.take_saved() {
            assert!(std::time::Instant::now() < until, "the save never ended");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn a_save_in_the_background_holds_what_was_there_when_it_started() {
        let lib = test_dir::fresh("background-save");
        let mut s = Session::new(document::text::sample_document(), Some(&lib));
        assert!(!s.save_in_background(Some(&lib)), "nothing to save");
        s.mark_changed();
        assert!(!s.save_in_background(Some(&lib)), "the first save writes the whole file");
        s.save_now(Some(&lib));
        let on_disk = |s: &Session| open_checked_from_path(s.file().unwrap()).unwrap();
        // One change, saved in the background.
        s.doc.pages[0].objects.pop();
        s.mark_changed();
        assert!(s.save_in_background(Some(&lib)));
        assert!(s.has_unsaved_changes(), "not saved before it is confirmed");
        wait_saved(&mut s);
        assert_eq!(s.state(), &SaveState::Saved);
        assert!(!s.check_disk(Some(&lib)), "our own save is no change by another program");
        assert_eq!(on_disk(&s).document.pages, s.doc.pages);
        // A change while it runs: that one is still to be saved.
        s.doc.add_page(Length::from_mm(50.0), Length::from_mm(50.0));
        s.mark_changed();
        assert!(s.save_in_background(Some(&lib)));
        s.doc.add_page(Length::from_mm(60.0), Length::from_mm(60.0));
        s.mark_changed();
        wait_saved(&mut s);
        assert_eq!(s.state(), &SaveState::Pending);
        assert_eq!(on_disk(&s).document.pages.len() + 1, s.doc.pages.len());
        // Closing or Ctrl+S in the middle of one: waits, then saves the rest.
        assert!(s.save_in_background(Some(&lib)));
        s.doc.pages.pop();
        s.mark_changed();
        assert_eq!(s.save_now(Some(&lib)), &SaveState::Saved);
        assert_eq!(on_disk(&s).document.pages, s.doc.pages);
        // A new name in the middle of one.
        s.mark_changed();
        assert!(s.save_in_background(Some(&lib)));
        s.rename("another name", Some(&lib)).unwrap();
        assert!(!s.save_in_background(Some(&lib)));
        assert_eq!(s.save_now(Some(&lib)), &SaveState::Saved);
        assert_eq!(on_disk(&s).document.pages, s.doc.pages);
        assert_eq!(fs::read_dir(&lib).unwrap().count(), 1);
        // Another program wrote into the file: not in the background.
        let mut bytes = fs::read(s.file().unwrap()).unwrap();
        bytes.push(b'\n');
        fs::write(s.file().unwrap(), bytes).unwrap();
        s.mark_changed();
        assert!(!s.save_in_background(Some(&lib)));
    }

    #[test]
    fn a_photos_see_through_background_is_a_setting_and_its_channel_is_written_once() {
        let lib = test_dir::fresh("clear-background");
        let mut s = Session::new(picture_doc(), Some(&lib));
        let photo = s.doc.pages[0].objects[0].clone();
        let color = document::model::Color { r: 120, g: 120, b: 120 };
        let clear = |near| Some(document::clear::ClearColor { color, near, everywhere: false });
        s.doc.pages[0].objects[0] = crate::images::with_clear(&photo, clear(20)).unwrap();
        s.mark_changed();
        assert_eq!(s.save_now(Some(&lib)), &SaveState::Saved);
        let len = |s: &Session| fs::metadata(s.file().unwrap()).unwrap().len();
        let first = len(&s);
        // Another change: neither the photo nor its channel is written again.
        s.doc.add_page(Length::from_mm(50.0), Length::from_mm(50.0));
        s.mark_changed();
        assert_eq!(s.save_now(Some(&lib)), &SaveState::Saved);
        assert!(len(&s) - first < 9_000, "{} bytes more", len(&s) - first);
        let back = open_checked_from_path(s.file().unwrap()).unwrap();
        assert_eq!((back.status, &back.document.pages), (ContentStatus::Unchanged, &s.doc.pages));
        assert_eq!(back.document.image_data.len(), 1, "the channel is no picture of the document");
        assert!(back.layout.unwrap().images.len() == 2, "but it is known, to be used again");
        // Off again: the photo as it was (nothing was changed for good).
        s.doc.pages[0].objects[0] = crate::images::with_clear(&s.doc.pages[0].objects[0].clone(), None).unwrap();
        assert_eq!(s.doc.pages[0].objects[0], photo);
    }

    /// Bytes that do not compress (a simple pseudo-random sequence).
    fn noise(n: usize) -> Vec<u8> {
        let mut x: u32 = 2463534242;
        (0..n).map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        }).collect()
    }

    fn picture_doc() -> Document {
        let mut doc = blank();
        let data = document::image::ImageData::Pixels { width: 300, height: 200, look: document::image::Look::plain(3), data: noise(300 * 200 * 3), alpha: None };
        let object = crate::images::placed(&mut doc, 0, data, None, Some("photo".into()), None);
        doc.pages[0].objects.push(object);
        doc
    }

    fn move_first(s: &mut Session, mm: f64) {
        if let document::model::ObjectKind::Rect(r) = &mut s.doc.pages[0].objects[0].kind {
            r.x = Length::from_mm(mm);
        }
        s.mark_changed();
    }

    #[test]
    fn later_saves_add_only_the_changes_and_tidying_shrinks_the_file() {
        let lib = test_dir::fresh("add-to-end");
        let mut s = Session::new(picture_doc(), Some(&lib));
        s.mark_changed();
        assert_eq!(s.save_now(Some(&lib)), &SaveState::Saved);
        let file = s.file().unwrap().to_path_buf();
        let first = fs::metadata(&file).unwrap().len();
        for k in 0..20 {
            move_first(&mut s, 10.0 + k as f64);
            assert_eq!(s.save_now(Some(&lib)), &SaveState::Saved);
        }
        let grown = fs::metadata(&file).unwrap().len();
        // The picture (180 kB of pixels) was never written again.
        assert!(grown - first < 20 * 8 * 1024, "grew by {}", grown - first);
        assert!(s.dead_bytes() > 0);
        assert_eq!(document::file::open_from_path(&file).unwrap(), s.doc);
        // Tidying up: the whole file anew, as small as the first time.
        let job = TidyJob { doc: s.doc.clone(), target: file.clone(), saves: s.saves, history: None };
        s.finish_tidy(job.run());
        assert_eq!(s.dead_bytes(), 0);
        assert!(fs::metadata(&file).unwrap().len() <= first + 64);
        assert_eq!(document::file::open_from_path(&file).unwrap(), s.doc);
        // And adding to the end goes on from the tidy file.
        move_first(&mut s, 5.0);
        assert_eq!(s.save_now(Some(&lib)), &SaveState::Saved);
        assert_eq!(document::file::open_from_path(&file).unwrap(), s.doc);
        assert_eq!(fs::read_dir(&lib).unwrap().count(), 1);
    }

    #[test]
    fn saved_pictures_leave_memory_and_are_read_from_the_file() {
        let lib = test_dir::fresh("in-file");
        let mut s = Session::new(picture_doc(), Some(&lib));
        let original = s.doc.image_data.values().next().unwrap().clone();
        assert_eq!(s.pictures_in_memory(), 1);
        s.mark_changed();
        assert_eq!(s.save_now(Some(&lib)), &SaveState::Saved);
        // Saved whole: the picture now lives in the file only.
        assert_eq!(s.pictures_in_memory(), 0);
        let in_file = s.doc.image_data.values().next().unwrap().clone();
        assert_eq!(in_file.in_memory().unwrap().as_ref(), original.as_ref());
        // A second picture added later goes to the end of the file, then
        // leaves memory too.
        let mut x: u32 = 7;
        let data = document::image::ImageData::Pixels { width: 40, height: 30, look: document::image::Look::plain(1), data: (0..1200).map(|_| { x = x.wrapping_mul(1103515245).wrapping_add(12345); (x >> 16) as u8 }).collect(), alpha: Some(vec![200; 1200]) };
        let o = crate::images::placed(&mut s.doc, 0, data.clone(), None, None, None);
        s.doc.pages[0].objects.push(o);
        s.mark_changed();
        assert_eq!(s.save_now(Some(&lib)), &SaveState::Saved);
        assert_eq!(s.pictures_in_memory(), 0);
        assert_eq!(s.doc.image_data.get(&data.key()).unwrap().in_memory().unwrap().as_ref(), &data);
        // The file is deleted behind DesignApp's back: the open file still
        // gives the pictures, so the whole file is simply written again.
        let file = s.file().unwrap().to_path_buf();
        fs::remove_file(&file).unwrap();
        assert!(s.check_disk(Some(&lib)));
        assert_eq!(s.save_now(Some(&lib)), &SaveState::Saved);
        let back = document::file::open_from_path(&file).unwrap();
        assert_eq!(back.image_data.get(&data.key()).unwrap().in_memory().unwrap().as_ref(), &data);
        assert_eq!(back.image_data.get(&original.key()).unwrap().in_memory().unwrap().as_ref(), original.as_ref());
    }

    #[test]
    fn original_files_are_kept_beside_their_pictures_and_read_from_the_file() {
        use document::image::{ImageData, Imported, Look};
        let lib = test_dir::fresh("originals");
        let mut s = Session::new(blank(), Some(&lib));
        let picture = |seed: u32| ImageData::Pixels { width: 8, height: 8, look: Look::plain(1), data: (0..64).map(|i| (i * seed) as u8).collect(), alpha: None };
        let mut x: u32 = 3;
        let noise: Vec<u8> = (0..5000).map(|_| { x = x.wrapping_mul(1103515245).wrapping_add(12345); (x >> 16) as u8 }).collect();
        let first = Imported { data: picture(3), ppi: None, original: Some(document::image::OriginalData::Memory(Arc::new(noise.clone()))), extension: "gif", layers: None };
        s.doc.remember_import(&first, Some("kätzchen.gif"));
        let o = crate::images::placed(&mut s.doc, 0, first.data.clone(), None, None, None);
        s.doc.pages[0].objects.push(o);
        s.mark_changed();
        assert_eq!(s.save_now(Some(&lib)), &SaveState::Saved);
        let key = first.data.key();
        let kept = s.doc.originals.get(&key).unwrap();
        assert!(kept.is_in_file(), "saved whole: read from the file from now on");
        assert_eq!(kept.bytes().unwrap().as_slice(), noise.as_slice());
        // A second one goes to the end of the file (packed: it is all zeros).
        let second = Imported { data: picture(5), ppi: None, original: Some(document::image::OriginalData::Memory(Arc::new(vec![0; 9000]))), extension: "webp", layers: None };
        s.doc.remember_import(&second, None);
        let o = crate::images::placed(&mut s.doc, 0, second.data.clone(), None, None, None);
        s.doc.pages[0].objects.push(o);
        s.mark_changed();
        assert_eq!(s.save_now(Some(&lib)), &SaveState::Saved);
        let kept2 = s.doc.originals.get(&second.data.key()).unwrap();
        assert!(kept2.is_in_file());
        assert_eq!((kept2.name.as_str(), kept2.bytes().unwrap().len()), ("Picture.webp", 9000));
        // Opened again: both originals, with their names and kinds.
        let back = document::file::open_from_path(s.file().unwrap()).unwrap();
        assert_eq!(back.originals.get(&key).unwrap().name, "kätzchen.gif");
        assert_eq!(back.originals.get(&key).unwrap().bytes().unwrap().as_slice(), noise.as_slice());
        assert_eq!(back.picture_kinds.get(&second.data.key()).map(String::as_str), Some("webp"));
        // Copying the picture out gives the original file back.
        let (bytes, ext) = document::picture_file::own_file(&back, &key, 300.0).unwrap();
        assert_eq!((bytes, ext.as_str()), (noise, "gif"));
        // A tidy-up keeps them.
        s.tidy_now();
        let back = document::file::open_from_path(s.file().unwrap()).unwrap();
        assert_eq!(back.originals.len(), 2);
    }

    #[test]
    fn a_layered_picture_saves_as_a_group_with_its_original() {
        use document::image::{ImageData, Imported, Look};
        use document::layers::{LayerItem, Layered};
        use document::model::ObjectKind;
        let lib = test_dir::fresh("layered");
        let pixels = |seed: u8| ImageData::Pixels { width: 4, height: 4, look: Look::plain(3), data: (0..48).map(|i| i as u8 ^ seed).collect(), alpha: None };
        let layer = |name: &str, seed: u8, hidden: bool| LayerItem::Picture { name: name.into(), left: 2, top: 2, data: pixels(seed), hidden, blend: "norm".into() };
        let layers = Layered {
            width: 8,
            height: 8,
            items: vec![layer("Back", 1, false), LayerItem::Folder { name: "Folder".into(), hidden: false, blend: "pass".into(), items: vec![layer("Shade", 2, true)] }],
        };
        // A .psd original: no kind of its own ("application/octet-stream"
        // once held the word "stream" that reading back looked for).
        let original: Vec<u8> = (0..3000).map(|i| (i * 7) as u8).collect();
        let imported = Imported {
            data: ImageData::Pixels { width: 8, height: 8, look: Look::plain(3), data: vec![9; 192], alpha: None },
            ppi: None,
            original: Some(document::image::OriginalData::Memory(Arc::new(original.clone()))),
            extension: "psd",
            layers: Some(Arc::new(layers)),
        };
        let doc = crate::images::picture_document(vec![(imported, Some("art.bin".into()))]);
        let group = &doc.pages[0].objects[0];
        let ObjectKind::Group(g) = &group.kind else { panic!("a group") };
        assert_eq!(g.children.len(), 3);
        assert!(g.children[0].hidden, "the merged picture is kept hidden");
        let ObjectKind::Group(folder) = &g.children[2].kind else { panic!("the folder is a group") };
        assert!(folder.children[0].hidden);
        let mut s = Session::new(doc, Some(&lib));
        s.mark_changed();
        assert_eq!(s.save_now(Some(&lib)), &SaveState::Saved);
        let back = document::file::open_from_path(s.file().unwrap()).unwrap();
        let kept = back.originals.values().next().expect("the original came back");
        assert_eq!(kept.bytes().unwrap().as_slice(), original.as_slice());
    }

    #[test]
    fn placed_photos_wait_on_the_disk_and_move_into_the_file() {
        use crate::images::{placed, read_files, ReadFile};
        let lib = test_dir::fresh("placed-photos");
        let photos = test_dir::fresh("placed-photos-from");
        // Two JPEGs of about 200 KB (a header, then bytes), and no picture.
        let mut paths = Vec::new();
        let mut files = Vec::new();
        for k in 0..2u32 {
            let mut bytes = vec![0xFF, 0xD8, 0xFF, 0xC0, 0, 17, 8, 0, 40, 0, 40, 3, 1, 0x11, 0, 2, 0x11, 0, 3, 0x11, 0, 0xFF, 0xDA, 0, 2];
            bytes.extend((0..200_000u32).map(|i| ((i + k).wrapping_mul(2654435761) >> 24) as u8));
            paths.push(photos.join(format!("{k}.jpg")));
            fs::write(&paths[k as usize], &bytes).unwrap();
            files.push(bytes);
        }
        paths.push(photos.join("notes.txt"));
        fs::write(&paths[2], b"not a picture").unwrap();
        let mut s = Session::new(blank(), Some(&lib));
        s.mark_changed();
        s.save_now(Some(&lib));
        let spill = document::spill::Spill::new(&photos).unwrap();
        let read = read_files(&paths, Some(&spill));
        assert!(matches!(read[2], ReadFile::Problem(_)));
        let mut keys = Vec::new();
        for r in read {
            let ReadFile::Picture(p) = r else { continue };
            assert!(p.data.is_in_file(), "not in memory");
            keys.push(p.data.key());
            let object = placed(&mut s.doc, 0, p.data, None, None, None);
            s.doc.pages[0].objects.push(object);
        }
        // The photos themselves may go away: they are not linked.
        drop(spill);
        fs::remove_dir_all(&photos).unwrap();
        s.mark_changed();
        assert_eq!(s.save_now(Some(&lib)), &SaveState::Saved);
        let file = s.file().unwrap().to_path_buf();
        let back = document::file::open_checked_from_path(&file).unwrap().document;
        for (key, bytes) in keys.iter().zip(&files) {
            let document::image::ImageData::InFile(f) = s.doc.image_data[key].as_ref() else { panic!("in the file") };
            assert_eq!(f.file.path(), file, "read from the working file now");
            for doc in [&s.doc, &back] {
                match doc.image_data[key].in_memory().unwrap().as_ref() {
                    document::image::ImageData::Jpeg { bytes: b, .. } => assert!(b == bytes, "byte for byte"),
                    _ => panic!("a JPEG"),
                }
            }
        }
    }

    #[test]
    fn a_tidy_up_overtaken_by_a_save_is_thrown_away() {
        let lib = test_dir::fresh("tidy-late");
        let mut s = Session::new(picture_doc(), Some(&lib));
        s.mark_changed();
        s.save_now(Some(&lib));
        let job = TidyJob { doc: s.doc.clone(), target: s.file().unwrap().to_path_buf(), saves: s.saves, history: None };
        move_first(&mut s, 30.0);
        s.save_now(Some(&lib));
        s.finish_tidy(job.run());
        // The newer save is what the file holds; no hidden file is left.
        assert_eq!(document::file::open_from_path(s.file().unwrap()).unwrap(), s.doc);
        assert_eq!(fs::read_dir(&lib).unwrap().count(), 1);
    }

    #[test]
    fn closing_leaves_the_file_alone_until_a_tenth_of_it_is_waste() {
        let lib = test_dir::fresh("close-waste");
        let mut s = Session::new(picture_doc(), Some(&lib));
        s.mark_changed();
        s.save_now(Some(&lib));
        let file = s.file().unwrap().to_path_buf();
        let len = || fs::metadata(&file).unwrap().len();
        // Opened, changed once and closed, again and again: what earlier
        // sessions left behind counts too.
        let (mut kept, mut tidied) = (0, false);
        for round in 0..60 {
            let mut s = open(&file, Some(&lib)).unwrap().session;
            move_first(&mut s, 10.0 + round as f64);
            assert_eq!(s.save_now(Some(&lib)), &SaveState::Saved);
            let (before, waste) = (len(), s.dead_bytes());
            s.tidy_now();
            tidied = len() < before;
            assert_eq!(tidied, waste >= before / 10, "round {round}: {waste} of {before}");
            assert_eq!(document::file::open_from_path(&file).unwrap(), s.doc);
            if tidied {
                break;
            }
            kept += 1;
        }
        assert!(kept > 0 && tidied, "left alone {kept} times, then written anew");
    }

    #[test]
    fn closing_drops_pictures_no_shape_uses() {
        let lib = test_dir::fresh("close-tidy");
        let mut s = Session::new(picture_doc(), Some(&lib));
        s.mark_changed();
        s.save_now(Some(&lib));
        let file = s.file().unwrap().to_path_buf();
        let with_picture = fs::metadata(&file).unwrap().len();
        // The picture's shape is deleted (undo would still need the picture).
        s.doc.pages[0].objects.clear();
        s.mark_changed();
        s.save_now(Some(&lib));
        assert!(fs::metadata(&file).unwrap().len() > with_picture);
        s.tidy_now();
        assert!(fs::metadata(&file).unwrap().len() < with_picture / 4);
        // The file no longer holds the picture; memory still does (undo).
        let back = document::file::open_from_path(&file).unwrap();
        assert!(back.image_data.is_empty() && !s.doc.image_data.is_empty());
        assert_eq!(without_bytes(&back), without_bytes(&s.doc));
    }

    #[test]
    fn untouched_documents_are_not_saved() {
        let lib = test_dir::fresh("untouched");
        let mut s = Session::new(blank(), Some(&lib));
        assert_eq!(s.name(), "DesignApp-1");
        assert_eq!(s.save_now(Some(&lib)), &SaveState::Untouched);
        assert!(!s.has_unsaved_changes());
        assert_eq!(fs::read_dir(&lib).unwrap().count(), 0);
    }

    #[test]
    fn a_change_is_saved_and_confirmed() {
        let lib = test_dir::fresh("changed");
        let mut s = Session::new(blank(), Some(&lib));
        s.mark_changed();
        assert!(s.has_unsaved_changes());
        assert_eq!(s.save_now(Some(&lib)), &SaveState::Saved);
        let file = lib.join("DesignApp-1.pdf");
        assert_eq!(s.file(), Some(file.as_path()));
        assert_eq!(document::file::open_from_path(&file).unwrap(), s.doc);
        // No temporary file is left behind.
        assert_eq!(fs::read_dir(&lib).unwrap().count(), 1);
    }

    #[test]
    fn rename_moves_the_file_after_the_new_one_is_confirmed() {
        let lib = test_dir::fresh("rename");
        let mut s = Session::new(blank(), Some(&lib));
        s.mark_changed();
        s.save_now(Some(&lib));
        s.rename("Poster", Some(&lib)).unwrap();
        assert_eq!(s.state(), &SaveState::Pending);
        assert_eq!(s.save_now(Some(&lib)), &SaveState::Saved);
        assert!(lib.join("Poster.pdf").exists());
        assert!(!lib.join("DesignApp-1.pdf").exists());
    }

    #[test]
    fn rename_refuses_a_name_another_document_has() {
        let lib = test_dir::fresh("rename-taken");
        fs::write(lib.join("Poster.pdf"), b"someone else's").unwrap();
        let mut s = Session::new(blank(), Some(&lib));
        assert_eq!(s.rename("Poster", Some(&lib)), Err(NameError::Taken));
        assert_eq!(s.rename("  ", Some(&lib)), Err(NameError::Empty));
        assert_eq!(s.state(), &SaveState::Untouched);
        assert_eq!(fs::read(lib.join("Poster.pdf")).unwrap(), b"someone else's");
    }

    #[test]
    fn missing_library_is_reported_never_saved() {
        let lib = test_dir::fresh("missing").join("gone");
        let mut s = Session::new(blank(), None);
        s.mark_changed();
        assert_eq!(
            s.save_now(Some(&lib)),
            &SaveState::Failed(SaveProblem::LibraryMissing(lib.clone()))
        );
        assert!(s.has_unsaved_changes());
        assert_eq!(
            s.save_now(None),
            &SaveState::Failed(SaveProblem::NoLibrary)
        );
        // Once a folder exists again, saving works.
        fs::create_dir_all(&lib).unwrap();
        assert_eq!(s.save_now(Some(&lib)), &SaveState::Saved);
    }

    #[test]
    fn a_different_document_with_the_same_name_is_never_overwritten() {
        let lib = test_dir::fresh("no-overwrite");
        let mut s = Session::new(blank(), Some(&lib));
        // Someone puts a file with our name into the folder before our first save.
        fs::write(lib.join("DesignApp-1.pdf"), b"other").unwrap();
        s.mark_changed();
        assert!(matches!(s.save_now(Some(&lib)), SaveState::Failed(SaveProblem::Disk(_))));
        assert_eq!(fs::read(lib.join("DesignApp-1.pdf")).unwrap(), b"other");
    }

    #[test]
    fn outside_files_are_copied_into_the_library_once() {
        let lib = test_dir::fresh("import-lib");
        let outside = test_dir::fresh("import-outside").join("shapes.pdf");
        document::file::save_to_path(&Document::sample(), &outside).unwrap();
        let original = fs::read(&outside).unwrap();

        let mut first = open(&outside, Some(&lib)).unwrap();
        assert!(first.copied_into_library);
        assert_eq!(first.session.name(), "shapes");
        assert_eq!(first.session.state(), &SaveState::Pending);
        assert_eq!(first.session.save_now(Some(&lib)), &SaveState::Saved);
        assert!(lib.join("shapes.pdf").exists());
        assert_eq!(fs::read(&outside).unwrap(), original, "original untouched");

        // Opening the same file again reuses the identical copy.
        let again = open(&outside, Some(&lib)).unwrap();
        assert!(!again.copied_into_library);
        assert_eq!(again.session.state(), &SaveState::Saved);
        assert_eq!(fs::read_dir(&lib).unwrap().count(), 1);
    }

    #[test]
    fn library_files_are_edited_in_place() {
        let lib = test_dir::fresh("in-place");
        let path = lib.join("Flyer.pdf");
        document::file::save_to_path(&Document::sample(), &path).unwrap();
        let mut opened = open(&path, Some(&lib)).unwrap();
        assert!(!opened.copied_into_library);
        assert_eq!(opened.session.name(), "Flyer");
        assert_eq!(opened.session.state(), &SaveState::Saved);
        opened.session.mark_changed();
        assert_eq!(opened.session.save_now(Some(&lib)), &SaveState::Saved);
        assert_eq!(fs::read_dir(&lib).unwrap().count(), 1);
    }

    #[test]
    fn changing_library_saves_into_the_new_folder() {
        let old = test_dir::fresh("lib-old");
        let new = test_dir::fresh("lib-new");
        let mut s = Session::new(blank(), Some(&old));
        s.mark_changed();
        s.save_now(Some(&old));
        s.moved_to_library(&new);
        assert_eq!(s.save_now(Some(&new)), &SaveState::Saved);
        assert!(new.join("DesignApp-1.pdf").exists());
        assert!(old.join("DesignApp-1.pdf").exists(), "the old copy is left alone");
    }

    #[test]
    fn a_deleted_file_is_noticed_and_saved_again() {
        let lib = test_dir::fresh("deleted-file");
        let mut s = Session::new(blank(), Some(&lib));
        s.mark_changed();
        s.save_now(Some(&lib));
        assert!(!s.check_disk(Some(&lib)), "nothing happened yet");
        fs::remove_file(lib.join("DesignApp-1.pdf")).unwrap();
        assert!(s.check_disk(Some(&lib)));
        assert_eq!(s.state(), &SaveState::Pending);
        assert_eq!(s.save_now(Some(&lib)), &SaveState::Saved);
        assert!(lib.join("DesignApp-1.pdf").exists());
    }

    #[test]
    fn a_deleted_folder_is_noticed_without_any_change() {
        let lib = test_dir::fresh("deleted-folder");
        let mut s = Session::new(blank(), Some(&lib));
        s.mark_changed();
        s.save_now(Some(&lib));
        fs::remove_dir_all(&lib).unwrap();
        assert!(s.check_disk(Some(&lib)));
        assert_eq!(
            s.state(),
            &SaveState::Failed(SaveProblem::LibraryMissing(lib.clone()))
        );
        assert!(s.has_unsaved_changes());
    }

    #[test]
    fn a_file_changed_by_another_program_is_not_overwritten_without_asking() {
        let lib = test_dir::fresh("changed-on-disk");
        let mut s = Session::new(blank(), Some(&lib));
        s.mark_changed();
        s.save_now(Some(&lib));
        let file = lib.join("DesignApp-1.pdf");
        fs::write(&file, b"edited elsewhere").unwrap();
        assert!(s.check_disk(Some(&lib)));
        assert_eq!(
            s.state(),
            &SaveState::Failed(SaveProblem::ChangedOnDisk(file.clone()))
        );
        // Auto-saving leaves it alone...
        s.save_now(Some(&lib));
        assert_eq!(fs::read(&file).unwrap(), b"edited elsewhere");
        // ...until the user chooses to save over it.
        assert_eq!(s.overwrite_changed_file(Some(&lib)), &SaveState::Saved);
        assert_eq!(document::file::open_from_path(&file).unwrap(), s.doc);
    }

    // --- Version history ---

    fn step(s: &mut Session, mm: f64) {
        let id = s.doc.pages[0].objects[0].id;
        let c = document::edit::Command::Move { ids: vec![id], dx: Length::from_mm(mm), dy: Length::from_mm(0.0) };
        s.history.execute(&mut s.doc, c).unwrap();
        s.mark_changed();
    }

    fn reopened(s: &Session, lib: &Path) -> Session {
        let opened = open(s.file().unwrap(), Some(lib)).unwrap();
        assert!(!opened.changed_outside);
        opened.session
    }

    /// Goes to every version and compares it with what it was.
    fn check_all(s: &mut Session, states: &[(u64, Document)]) {
        let home = s.history.here();
        for (id, was) in states {
            let there = s.document_at(*id).unwrap_or_else(|| panic!("version {id}"));
            assert_eq!(without_bytes(&there.saved_form()).pages, was.pages, "version {id}");
            if *id != s.history.here() {
                assert!(s.go_to_version(*id));
            }
            assert_eq!(s.doc.pages, was.pages);
        }
        if home != s.history.here() {
            s.go_to_version(home);
        }
    }

    #[test]
    fn the_history_is_in_the_file_only_when_it_is_switched_on() {
        let lib = test_dir::fresh("history-switch");
        let mut s = Session::new(Document::sample_pages(2), Some(&lib));
        let mut states = vec![(s.history.here(), s.doc.clone())];
        for k in 0..6 {
            step(&mut s, 1.0 + k as f64);
            states.push((s.history.here(), s.doc.clone()));
            if k % 2 == 1 {
                s.history.undo(&mut s.doc).unwrap();
                s.mark_changed();
            }
            s.save_now(Some(&lib));
        }
        // Off (as a new document is): the file knows nothing, the window all.
        assert_eq!((s.keeping(), reopened(&s, &lib).history.versions().len()), (Keeping::No, 1));
        check_all(&mut s, &states);
        // On: everything done in this window is kept, side lines too.
        s.keep_history(true, false);
        assert_eq!(s.save_now(Some(&lib)), &SaveState::Saved);
        let mut again = reopened(&s, &lib);
        assert_eq!((again.keeping(), again.history.here()), (Keeping::Yes, s.history.here()));
        assert_eq!(again.history.versions(), s.history.versions());
        check_all(&mut again, &states);
        // Going on after opening, with saves in the background.
        for k in 0..3 {
            step(&mut again, 20.0 + k as f64);
            states.push((again.history.here(), again.doc.clone()));
            assert!(again.save_in_background(Some(&lib)));
            wait_saved(&mut again);
            assert_eq!(again.state(), &SaveState::Saved);
        }
        // Written whole (a new name): still all there.
        again.rename("Other", Some(&lib)).unwrap();
        assert_eq!(again.save_now(Some(&lib)), &SaveState::Saved);
        let mut third = reopened(&again, &lib);
        check_all(&mut third, &states);
        // Paused: what is there stays, nothing is added.
        let n = third.history.versions().len();
        third.keep_history(false, false);
        step(&mut third, 3.0);
        assert_eq!(third.save_now(Some(&lib)), &SaveState::Saved);
        let paused = reopened(&third, &lib);
        assert_eq!((paused.keeping(), paused.history.versions().len()), (Keeping::Paused, n + 1), "and the document as it is now");
        assert_eq!(paused.doc.pages, third.doc.pages);
        third.rename("Third", Some(&lib)).unwrap();
        assert_eq!(third.save_now(Some(&lib)), &SaveState::Saved);
        check_all(&mut reopened(&third, &lib), &states);
        // On again: the steps made meanwhile are written too.
        third.keep_history(true, false);
        assert_eq!(third.save_now(Some(&lib)), &SaveState::Saved);
        assert_eq!(reopened(&third, &lib).history.versions(), third.history.versions());
        // Off and forgotten: gone from the file, but not from this window.
        third.keep_history(false, true);
        assert_eq!(third.save_now(Some(&lib)), &SaveState::Saved);
        assert_eq!(reopened(&third, &lib).keeping(), Keeping::No);
        let job = third.tidy_job().expect("written anew").run();
        third.finish_tidy(job);
        assert!(third.tidy_job().is_none());
        let bytes = fs::read(third.file().unwrap()).unwrap();
        assert!(!bytes.windows(17).any(|w| w == b"DesignAppVersions"), "nothing of it is left");
        check_all(&mut third, &states);
        // And on once more.
        third.keep_history(true, false);
        assert_eq!(third.save_now(Some(&lib)), &SaveState::Saved);
        check_all(&mut reopened(&third, &lib), &states);
    }

    #[test]
    fn old_versions_keep_their_pictures_until_they_are_cleared() {
        let lib = test_dir::fresh("history-pictures");
        let mut doc = Document::sample_pages(1);
        // (Noise: it cannot be packed smaller.)
        let mut x: u32 = 2463534242;
        let noise = |_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        };
        let data = (0..200 * 200 * 3u32).map(noise).collect();
        let picture = document::image::ImageData::Pixels { width: 200, height: 200, look: document::image::Look::plain(3), data, alpha: None };
        let key = picture.key();
        let object = crate::images::placed(&mut doc, 0, picture, None, None, None);
        let photo = object.id;
        doc.pages[0].objects.push(object);
        let mut s = Session::new(doc, Some(&lib));
        s.keep_history(true, false);
        assert_eq!(s.save_now(Some(&lib)), &SaveState::Saved);
        let with_photo = (s.history.here(), s.doc.clone());
        s.history.execute(&mut s.doc, document::edit::Command::Delete { id: photo }).unwrap();
        s.mark_changed();
        assert_eq!(s.save_now(Some(&lib)), &SaveState::Saved);
        s.tidy_now();
        // Written whole without the photo on any page: it is still there.
        let mut s = reopened(&s, &lib);
        s.rename("Moved", Some(&lib)).unwrap();
        assert_eq!(s.save_now(Some(&lib)), &SaveState::Saved);
        let mut s = reopened(&s, &lib);
        assert_eq!(s.keeping(), Keeping::Yes);
        assert!(s.go_to_version(with_photo.0));
        assert_eq!(s.doc.pages, with_photo.1.pages);
        assert_eq!(s.doc.image_data[&key].in_memory().expect("readable").key(), key);
        // (Forward again, to where the photo is deleted.)
        assert!(s.history.redo(&mut s.doc).unwrap());
        // A copy without the history does not hold it; one with it does.
        let copy = lib.join("copy of it.pdf");
        for with in [false, true] {
            s.save_copy(&copy, with).unwrap();
            let loaded = open_checked_from_path(&copy).unwrap();
            assert_eq!((loaded.history.is_some(), loaded.document.image_data.contains_key(&key)), (with, with));
        }
        // A copy with it opened from elsewhere brings the history along.
        let other = test_dir::fresh("history-other-library");
        let mut opened = open(&copy, Some(&other)).unwrap().session;
        assert_eq!(opened.save_now(Some(&other)), &SaveState::Saved);
        assert_eq!(reopened(&opened, &other).history.versions().len(), 2);
        // Cleared: the file gets smaller.
        let (count, bytes) = s.old_versions();
        assert!(count == 1 && bytes > 100_000, "{count} {bytes}");
        let before = fs::metadata(s.file().unwrap()).unwrap().len();
        s.clear_versions();
        assert_eq!(s.save_now(Some(&lib)), &SaveState::Saved);
        s.tidy_now();
        assert!(fs::metadata(s.file().unwrap()).unwrap().len() + 100_000 < before);
        assert_eq!(reopened(&s, &lib).history.versions().len(), 1);
    }

    #[test]
    fn named_versions_stay_when_the_others_are_cleared() {
        let lib = test_dir::fresh("history-names");
        let mut s = Session::new(Document::sample_pages(1), Some(&lib));
        s.keep_history(true, false);
        for k in 0..4 {
            step(&mut s, 1.0 + k as f64);
            s.save_now(Some(&lib));
        }
        let named = (s.history.here() - 2, s.document_at(s.history.here() - 2).unwrap());
        assert!(s.name_version(named.0, " Sent to the printer "));
        s.save_now(Some(&lib));
        let mut s = reopened(&s, &lib);
        assert_eq!(s.history.versions()[&named.0].name.as_deref(), Some("Sent to the printer"));
        s.clear_versions();
        s.save_now(Some(&lib));
        s.tidy_now();
        let mut s = reopened(&s, &lib);
        assert_eq!(s.history.versions().len(), 2);
        check_all(&mut s, &[named]);
    }

    #[test]
    fn one_canvas_comes_back_without_the_others() {
        use document::items;
        let lib = test_dir::fresh("history-canvas");
        let mut s = Session::new(Document::sample_pages(1), Some(&lib));
        let one = s.doc.item.id;
        let (c, two) = items::new_item(&mut s.doc);
        s.history.execute(&mut s.doc, c).unwrap();
        let before = (s.history.here(), s.doc.clone());
        // Both canvases change (the second gets a square), and a style.
        step(&mut s, 30.0);
        let moved = s.doc.pages.clone();
        s.doc.activate(1);
        s.history.work_in(two);
        let square = {
            let mut o = before.1.pages[0].objects[0].clone();
            s.doc.renumber(&mut o);
            o
        };
        let page = s.doc.pages[0].id;
        s.history.execute(&mut s.doc, document::edit::Command::Insert { parent: document::edit::Parent::Page(page), index: 0, object: square }).unwrap();
        // The first one goes back; the second keeps its square.
        let n = s.history.versions().len();
        assert!(s.bring_back_canvas(before.0, one, None));
        s.doc.check_ids().unwrap();
        assert_eq!((s.doc.item.id, s.doc.item_count(), s.history.versions().len()), (one, 2, n + 1));
        assert_eq!(s.doc.pages, before.1.pages);
        s.doc.activate(1);
        assert_eq!(s.doc.pages[0].objects.len(), 1);
        s.history.undo(&mut s.doc).unwrap();
        s.doc.activate(0);
        assert_eq!(s.doc.pages, moved);
        // Beside: both are there, with IDs of their own.
        assert!(s.bring_back_canvas(before.0, one, Some("Before".into())));
        s.doc.check_ids().unwrap();
        assert_eq!((s.doc.item_count(), s.doc.item.name.as_str()), (3, "Before"));
        assert_eq!(s.doc.pages[0].objects.len(), before.1.pages[0].objects.len());
        let first = s.doc.item_index(one).unwrap();
        s.doc.activate(first);
        assert_eq!(s.doc.pages, moved);
        // It is saved and comes back.
        s.keep_history(true, false);
        assert_eq!(s.save_now(Some(&lib)), &SaveState::Saved);
        assert_eq!(reopened(&s, &lib).doc.item_count(), 3);
    }

    #[test]
    fn old_versions_are_thinned_when_opening_unless_everything_is_kept() {
        let lib = test_dir::fresh("history-keep-all");
        let mut s = Session::new(Document::sample_pages(1), Some(&lib));
        for k in 0..5 {
            step(&mut s, 1.0 + k as f64);
        }
        // As if all but the last were made 40 days ago, minutes apart.
        let day = 24 * 3600;
        let start = (document::history::now() - 40 * day) / 3600 * 3600;
        s.keep_history(true, false);
        s.save_now(Some(&lib));
        let list = s.history.versions().values().cloned().collect::<Vec<_>>();
        let old: Vec<Version> = list.into_iter().map(|v| Version { time: if v.id == 6 { v.time } else { start + v.id }, ..v }).collect();
        let pieces = s.history.pieces.clone();
        s.history = History::from_file(old, Some(6), 6);
        s.history.pieces = pieces;
        s.history.nothing_written();
        s.set_keep_all(true);
        assert_eq!(s.save_now(Some(&lib)), &SaveState::Saved);
        let mut all = reopened(&s, &lib);
        assert!(all.keeps_all());
        assert_eq!(all.history.versions().len(), 6);
        // Also after the file was written whole.
        all.rename("Whole", Some(&lib)).unwrap();
        assert_eq!(all.save_now(Some(&lib)), &SaveState::Saved);
        let mut all = reopened(&all, &lib);
        assert_eq!((all.keeps_all(), all.history.versions().len()), (true, 6));
        all.set_keep_all(false);
        assert_eq!(all.save_now(Some(&lib)), &SaveState::Saved);
        let thinned = reopened(&all, &lib);
        assert_eq!(thinned.history.versions().keys().copied().collect::<Vec<_>>(), [5, 6], "the last of its hour, and now");
    }

    #[test]
    fn a_deleted_branch_is_gone_from_the_file() {
        for paused in [false, true] {
            let lib = test_dir::fresh(if paused { "history-delete-paused" } else { "history-delete" });
            let mut s = Session::new(Document::sample_pages(1), Some(&lib));
            s.keep_history(true, false);
            let mut states = vec![(s.history.here(), s.doc.clone())];
            // 1 - 2 - 3, and from 2: 4 - 5.
            for from in [1, 2, 2, 4] {
                s.go_to_version(from);
                step(&mut s, 1.0 + from as f64);
                states.push((s.history.here(), s.doc.clone()));
                assert_eq!(s.save_now(Some(&lib)), &SaveState::Saved);
            }
            if paused {
                s.keep_history(false, false);
                s.save_now(Some(&lib));
            }
            assert!(s.delete_branch(4));
            assert_eq!(s.history.here(), 2);
            assert_eq!(s.save_now(Some(&lib)), &SaveState::Saved);
            if !paused {
                // At once no longer listed, before the file is written anew.
                assert_eq!(reopened(&s, &lib).history.versions().keys().copied().collect::<Vec<_>>(), [1, 2, 3]);
            }
            s.tidy_now();
            assert!(!s.rewrite && !s.rewrite_later);
            let mut again = reopened(&s, &lib);
            let kept: Vec<u64> = again.history.versions().keys().copied().filter(|id| *id <= 3).collect();
            assert_eq!((kept, again.history.versions().len()), (vec![1, 2, 3], if paused { 4 } else { 3 }));
            states.truncate(3);
            check_all(&mut again, &states);
        }
    }
}
