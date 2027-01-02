//! Files and messages (Step 13e-3): our own message box for questions and
//! problems, the system's file dialogs (rfd, through the desktop portal) run
//! in a background thread so the window keeps drawing, and the flows the GTK
//! app had: saving problems with their ways out, choosing the library folder
//! (and asking on the first start), new / open / save a copy, saving before
//! the document is replaced or the app closes, a new window.

use crate::App;
use document::model::Document;
use document::units::Length;
use editor::session::{self, SaveProblem, SaveState, Session};
use editor::settings;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use ui::tr;

/// What happens after a message box: gets the chosen button (None = Esc).
type Answer = Box<dyn FnOnce(&mut App, Option<usize>)>;
/// What happens after a file dialog: gets the chosen path (None = cancelled).
type Picked = Box<dyn FnOnce(&mut App, Option<PathBuf>)>;

/// How long a toast stays.
const TOAST_TIME: std::time::Duration = std::time::Duration::from_secs(4);

#[derive(Default)]
pub struct Dialogs {
    pub message: Option<ui::MessageBox>,
    /// A short message at the bottom of the window and when it goes away.
    pub toast: Option<(String, std::time::Instant)>,
    answer: Option<Answer>,
    /// The measuring field's text when the box was answered (Screen size…).
    pub last_measure: Option<(String, f64)>,
    /// A file dialog is open: its result arrives here.
    pending: Option<(Receiver<Option<PathBuf>>, Picked)>,
    /// The current save problem was already explained (not asked again
    /// until saving works again).
    asked_about_problem: bool,
    /// Wakes the window when a file dialog answers.
    pub proxy: Option<winit::event_loop::EventLoopProxy>,
    /// Opened at start, but its pages were changed in another program: ask first.
    pub startup_opened: Option<Session>,
    /// The file given at start could not be opened: why (told once the
    /// window is there; a new document is shown instead).
    pub startup_problem: Option<String>,
    /// The page chooser's small pictures, made in the background.
    page_pictures: Option<Receiver<(usize, render::ui::Thumb)>>,
    /// Tells the thread making them to stop (the box closed).
    page_pictures_stop: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// Pixels scrolled over the page chooser not yet a whole row.
    page_scroll: f64,
    /// A print request waiting for the print window (Step 18c).
    pub printing: Option<crate::print::PrintJob>,
}

/// What a file dialog asks for.
pub enum Pick {
    /// File > Open: our PDFs and pictures (opened as new documents).
    Open,
    Image,
    SaveAs(String),
    /// Export: a picture file (name, ending).
    SavePicture(String, String),
    Folder,
}

/// Is this file a picture (not one of our PDFs)? By its first bytes.
pub fn is_picture_path(path: &Path) -> bool {
    use std::io::Read;
    let mut head = vec![0u8; 64];
    let n = std::fs::File::open(path).and_then(|mut f| f.read(&mut head)).unwrap_or(0);
    head.truncate(n);
    !head.starts_with(b"%PDF") && document::image::is_picture(&head)
}

/// A new document made of a picture file's pages (Step 15f-1), named after
/// the file ("scan 2" when "scan" is taken), with changes to save.
pub fn picture_session(path: &Path, library: Option<&Path>) -> Result<Session, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let file = path.file_name().map(|n| n.to_string_lossy().to_string());
    let count = document::image::page_count(&bytes);
    let mut pictures = Vec::new();
    for page in 0..count {
        let imported = document::image::import_page(&bytes, page)?;
        let name = if count > 1 { crate::images::page_name(file.as_deref(), page) } else { file.clone().unwrap_or_default() };
        pictures.push((imported, Some(name)));
    }
    let mut session = Session::new(editor::images::picture_document(pictures), library);
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    for k in 1..1000 {
        let name = if k == 1 { stem.clone() } else { format!("{stem} {k}") };
        if session.rename(&name, library).is_ok() {
            break;
        }
    }
    session.mark_changed();
    Ok(session)
}

/// A new document: one A4 page.
/// A new document: one A4 page, in the unit chosen last (its pixel
/// density not decided yet).
pub fn blank_document(unit: document::units::Unit) -> Document {
    let mut doc = Document::new();
    doc.display_unit = unit;
    doc.add_page(Length::from_mm(210.0), Length::from_mm(297.0));
    doc
}

impl Dialogs {
    pub fn starting_with(startup_opened: Option<Session>, startup_problem: Option<String>) -> Dialogs {
        Dialogs { startup_opened, startup_problem, ..Default::default() }
    }
}

impl App {
    fn library(&self) -> Option<PathBuf> {
        self.settings.library.clone()
    }

    // --- The message box -------------------------------------------------------

    pub fn ask(&mut self, title: &str, text: &str, buttons: &[String], then: impl FnOnce(&mut App, Option<usize>) + 'static) {
        self.main_menu = None;
        self.menu_title_open = None;
        let buttons: Vec<&str> = buttons.iter().map(String::as_str).collect();
        self.dialogs.message = Some(ui::MessageBox::new(title, text, &buttons, self.window_size()));
        self.dialogs.answer = Some(Box::new(then));
        self.redraw();
    }

    /// Asks which page of a picture file to use (Step 15f-1): a box with a
    /// small picture of every page (made in the background); `then` gets
    /// the page (counted from 0), or None (Cancel, Esc).
    pub fn ask_page(&mut self, title: &str, text: &str, bytes: std::sync::Arc<Vec<u8>>, then: impl FnOnce(&mut App, Option<usize>) + 'static) {
        let count = document::image::page_count(&bytes);
        self.ask(title, text, &[tr!("button-cancel")], move |app, choice| {
            then(app, choice.and_then(|c| c.checked_sub(ui::PAGE_CHOICE)));
        });
        let size = self.window_size();
        self.dialogs.message = Some(ui::MessageBox::with_pages(title, text, &[&tr!("button-cancel")], size, count));
        let (tx, rx) = std::sync::mpsc::channel();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.dialogs.page_pictures = Some(rx);
        self.dialogs.page_pictures_stop = Some(stop.clone());
        self.dialogs.page_scroll = 0.0;
        let proxy = self.dialogs.proxy.clone();
        std::thread::spawn(move || {
            for page in 0..count {
                if stop.load(std::sync::atomic::Ordering::Relaxed) {
                    return;
                }
                let thumb = document::image::import_page(&bytes, page).ok().and_then(|i| render::ui::thumbnail(&i.data, 240));
                if let Some(thumb) = thumb {
                    if tx.send((page, thumb)).is_err() {
                        return;
                    }
                    if let Some(p) = &proxy {
                        p.wake_up();
                    }
                }
            }
        });
    }

    /// Small pictures for the page chooser arrived.
    pub fn page_pictures_ready(&mut self) {
        let Some(rx) = &self.dialogs.page_pictures else { return };
        let mut any = false;
        while let Ok((page, thumb)) = rx.try_recv() {
            if let Some(slot) = self.dialogs.message.as_mut().and_then(|m| m.pages.get_mut(page)) {
                *slot = Some(thumb);
                any = true;
            }
        }
        if any {
            self.redraw();
        }
    }

    /// Scrolling over a message box (pages: by whole rows).
    pub fn message_scroll(&mut self, dy: f64) {
        self.dialogs.page_scroll += dy;
        let rows = (self.dialogs.page_scroll / 60.0).trunc();
        if rows != 0.0 {
            self.dialogs.page_scroll -= rows * 60.0;
            if self.dialogs.message.as_mut().is_some_and(|m| m.scroll_rows(rows as i64)) {
                let p = self.mouse;
                self.message_hover(p);
                self.redraw();
            }
        }
    }

    /// Just a message with an OK button.
    pub fn tell(&mut self, title: &str, text: &str) {
        self.ask(title, text, &[tr!("button-ok")], |_, _| {});
    }

    /// A short message at the bottom of the window that goes away by itself
    /// (for news that needs no answer, like a finished export).
    pub fn toast(&mut self, text: &str) {
        self.dialogs.toast = Some((text.to_string(), std::time::Instant::now() + TOAST_TIME));
        self.update_overlay();
    }

    /// The toast's time is over: it goes. When to look again.
    pub fn toast_timer(&mut self, now: std::time::Instant) -> Option<std::time::Instant> {
        let until = self.dialogs.toast.as_ref()?.1;
        if until <= now {
            self.dialogs.toast = None;
            self.update_overlay();
            return None;
        }
        Some(until)
    }

    pub fn message_open(&self) -> bool {
        self.dialogs.message.is_some()
    }

    pub fn message_hover(&mut self, p: (f64, f64)) {
        let size = self.window_size();
        if self.dialogs.message.as_mut().is_some_and(|m| {
            m.set_window(size);
            m.hover(p)
        }) {
            self.redraw();
        }
    }

    /// A press: on a button, that answer; elsewhere nothing (the box waits).
    pub fn message_press(&mut self, p: (f64, f64)) {
        let size = self.window_size();
        if let Some(m) = self.dialogs.message.as_mut() {
            m.set_window(size);
        }
        if self.dialogs.message.as_mut().is_some_and(|m| m.measure_click(p)) {
            self.redraw();
        } else if let Some(i) = self.dialogs.message.as_ref().and_then(|m| m.button_at(p)) {
            self.answer(Some(i));
        } else if let Some(page) = self.dialogs.message.as_ref().and_then(|m| m.page_at(p)) {
            self.answer(Some(ui::PAGE_CHOICE + page));
        }
    }

    /// Enter = the main (first) button (with pages: the picked page),
    /// Esc = no choice, arrows pick a page.
    pub fn message_key(&mut self, key: &winit::keyboard::Key<&str>, text: Option<&str>) {
        use winit::keyboard::{Key, NamedKey};
        // A measuring field takes the typing (Enter and Esc still answer).
        if let Some(field) = self.dialogs.message.as_mut().and_then(|m| m.measure.as_mut()).map(|m| &mut m.field) {
            use ui::FieldKey;
            let (shift, ctrl) = (self.canvas.shift, self.canvas.ctrl);
            let k = match key {
                Key::Named(NamedKey::ArrowLeft) => Some(FieldKey::Left),
                Key::Named(NamedKey::ArrowRight) => Some(FieldKey::Right),
                Key::Named(NamedKey::Home) => Some(FieldKey::Home),
                Key::Named(NamedKey::End) => Some(FieldKey::End),
                Key::Named(NamedKey::Backspace) => Some(FieldKey::Backspace),
                Key::Named(NamedKey::Delete) => Some(FieldKey::Delete),
                Key::Character("a") if ctrl => Some(FieldKey::SelectAll),
                _ => None,
            };
            let typed = !matches!(key, Key::Named(NamedKey::Enter | NamedKey::Escape));
            match (k, text) {
                (Some(k), _) => field.key(k, shift, ctrl),
                (None, Some(t)) if typed && !ctrl && t.chars().all(|c| !c.is_control()) => field.insert(t),
                _ => {}
            }
            if typed {
                self.redraw();
                return;
            }
        }
        let step = self.dialogs.message.as_ref().map_or(1, |m| m.row_step());
        let arrow = match key {
            Key::Named(NamedKey::ArrowLeft) => Some(-1),
            Key::Named(NamedKey::ArrowRight) => Some(1),
            Key::Named(NamedKey::ArrowUp) => Some(-step),
            Key::Named(NamedKey::ArrowDown) => Some(step),
            _ => None,
        };
        if let (Some(a), Some(m)) = (arrow, self.dialogs.message.as_mut()) {
            m.move_page(a);
            self.redraw();
            return;
        }
        match key {
            Key::Named(NamedKey::Enter) => match self.dialogs.message.as_ref().and_then(|m| m.page_hot) {
                Some(page) => self.answer(Some(ui::PAGE_CHOICE + page)),
                None => self.answer(Some(0)),
            },
            Key::Named(NamedKey::Escape) => self.answer(None),
            _ => {}
        }
    }

    fn answer(&mut self, choice: Option<usize>) {
        // A measuring field's text goes to the answer (View > Screen size…).
        self.dialogs.last_measure = self.dialogs.message.take().and_then(|m| m.measure).map(|m| (m.field.text, m.length));
        self.dialogs.page_pictures = None;
        if let Some(stop) = self.dialogs.page_pictures_stop.take() {
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        if let Some(then) = self.dialogs.answer.take() {
            then(self, choice);
        }
        self.redraw();
    }

    // --- File dialogs ----------------------------------------------------------

    /// Opens a system file dialog in the background; `then` runs when it answers.
    pub fn pick(&mut self, what: Pick, title: &str, start: Option<PathBuf>, then: impl FnOnce(&mut App, Option<PathBuf>) + 'static) {
        let (tx, rx) = channel();
        let proxy = self.dialogs.proxy.clone();
        let title = title.to_string();
        let pdfs = tr!("file-filter-pdf");
        let pictures = tr!("file-filter-images");
        std::thread::spawn(move || {
            let mut dialog = rfd::FileDialog::new().set_title(&title);
            if let Some(dir) = start.filter(|d| d.is_dir()) {
                dialog = dialog.set_directory(dir);
            }
            let result = match what {
                Pick::Open => dialog
                    .add_filter(tr!("file-filter-open"), &["pdf", "PDF", "jpg", "jpeg", "png", "webp", "tif", "tiff", "gif", "psd", "JPG", "JPEG", "PNG", "TIF", "TIFF", "PSD"])
                    .add_filter(&pdfs, &["pdf"])
                    .add_filter(&pictures, &["jpg", "jpeg", "png", "webp", "tif", "tiff", "gif", "psd", "JPG", "JPEG", "PNG", "PSD"])
                    .pick_file(),
                Pick::Image => dialog.add_filter(&pictures, &["jpg", "jpeg", "png", "webp", "tif", "tiff", "gif", "psd", "JPG", "JPEG", "PNG", "PSD"]).pick_file(),
                Pick::SaveAs(name) => dialog.add_filter(&pdfs, &["pdf"]).set_file_name(name).save_file(),
                Pick::SavePicture(name, ext) => dialog.add_filter(ext.to_uppercase(), &[ext.as_str()]).set_file_name(name).save_file(),
                Pick::Folder => dialog.pick_folder(),
            };
            let _ = tx.send(result);
            if let Some(p) = proxy {
                p.wake_up();
            }
        });
        self.dialogs.pending = Some((rx, Box::new(then)));
    }

    /// The window was woken: a file dialog may have answered.
    pub fn file_dialog_answered(&mut self) {
        let Some((rx, _)) = &self.dialogs.pending else { return };
        let Ok(result) = rx.try_recv() else { return };
        if let Some((_, then)) = self.dialogs.pending.take() {
            then(self, result);
        }
        self.redraw();
    }

    // --- Saving problems ---------------------------------------------------------

    /// After a save: a new problem is explained once (with its ways out);
    /// when saving works again, the next problem is explained again.
    pub fn after_save(&mut self) {
        match self.session.state() {
            SaveState::Failed(_) if !self.dialogs.asked_about_problem && !self.message_open() => {
                self.dialogs.asked_about_problem = true;
                self.fix_save_problem();
            }
            SaveState::Failed(_) => {}
            _ => self.dialogs.asked_about_problem = false,
        }
    }

    /// Explain the current save problem and offer the fitting way out.
    pub fn fix_save_problem(&mut self) {
        let SaveState::Failed(problem) = self.session.state().clone() else { return };
        let text = problem_text(&problem);
        match &problem {
            SaveProblem::NoLibrary => self.ask(
                &tr!("ask-not-saved"),
                &tr!("ask-no-library"),
                &[tr!("button-choose-folder"), tr!("button-later")],
                |app, choice| {
                    if choice == Some(0) {
                        app.choose_library(|_, _| {});
                    }
                },
            ),
            SaveProblem::LibraryMissing(dir) => {
                let dir = dir.clone();
                self.ask(
                    &tr!("ask-library-gone"),
                    &tr!("ask-library-gone-text", problem = text.clone()),
                    &[tr!("button-create-again"), tr!("button-choose-another"), tr!("button-later")],
                    move |app, choice| match choice {
                        Some(0) => match std::fs::create_dir_all(&dir) {
                            Ok(()) => {
                                app.session.moved_to_library(&dir);
                                app.save_now();
                            }
                            Err(e) => app.tell(&tr!("ask-could-not-create-folder"), &e.to_string()),
                        },
                        Some(1) => app.choose_library(|_, _| {}),
                        _ => {}
                    },
                )
            }
            SaveProblem::ChangedOnDisk(_) => self.ask(
                &tr!("ask-changed-on-disk"),
                &tr!("ask-changed-on-disk-text", problem = text.clone()),
                &[tr!("button-save-ours"), tr!("button-later")],
                |app, choice| {
                    if choice == Some(0) {
                        app.overwrite_changed_file();
                    }
                },
            ),
            SaveProblem::Disk(_) | SaveProblem::NotConfirmed(_) => self.ask(
                &tr!("ask-not-saved"),
                &tr!("ask-disk-text", problem = text.clone()),
                &[tr!("button-try-again"), tr!("button-choose-another"), tr!("button-later")],
                |app, choice| match choice {
                    Some(0) => app.save_now(),
                    Some(1) => app.choose_library(|_, _| {}),
                    _ => {}
                },
            ),
        }
    }

    fn overwrite_changed_file(&mut self) {
        let library = self.library();
        self.session.overwrite_changed_file(library.as_deref());
        self.dialogs.asked_about_problem = false;
        self.save_now();
    }

    // --- The library folder --------------------------------------------------------

    /// Let the user pick the library folder; `then` gets whether one was chosen.
    pub fn choose_library(&mut self, then: impl FnOnce(&mut App, bool) + 'static) {
        let start = self.library().or_else(settings::default_library).and_then(|d| d.parent().map(Path::to_path_buf));
        self.pick(Pick::Folder, &tr!("file-choose-library"), start, move |app, dir| match dir {
            Some(dir) => {
                app.set_library(dir);
                then(app, true);
            }
            None => then(app, false),
        });
    }

    /// Use `dir` as the library from now on, and save the open document there.
    fn set_library(&mut self, dir: PathBuf) {
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.tell(&tr!("ask-could-not-use-folder"), &e.to_string());
            return;
        }
        self.settings.library = Some(dir.clone());
        if let Err(e) = self.settings.save() {
            self.tell(&tr!("ask-could-not-remember-folder"), &tr!("ask-could-not-remember-folder-text", error = e.to_string()));
        }
        self.session.moved_to_library(&dir);
        self.dialogs.asked_about_problem = false;
        if self.session.has_unsaved_changes() {
            self.save_now();
        }
    }

    /// The first start: where should the library be?
    pub fn ask_for_library(&mut self, then: impl FnOnce(&mut App) + 'static) {
        let suggested = settings::default_library();
        let folder = suggested.as_deref().map(|p| p.display().to_string()).unwrap_or_else(|| tr!("ask-no-home"));
        let text = tr!("ask-where-text", folder = folder);
        self.ask(&tr!("ask-where"), &text, &[tr!("button-use-folder"), tr!("button-choose-another")], move |app, choice| {
            match (choice, suggested) {
                (Some(0), Some(dir)) => {
                    app.set_library(dir);
                    then(app);
                }
                (Some(1), _) | (Some(0), None) => app.choose_library(move |app, _| then(app)),
                _ => then(app),
            }
        });
    }

    // --- Replacing the document ------------------------------------------------------

    /// Before the document is replaced or the app closes: save it. If that
    /// fails, warn, and go on only if the user agrees to lose the changes.
    pub fn when_saved(&mut self, action: &str, then: impl FnOnce(&mut App) + 'static) {
        let library = self.library();
        self.session.check_disk(library.as_deref());
        if !self.session.has_unsaved_changes() {
            then(self);
            return;
        }
        // The question below replaces the one saving would ask.
        self.dialogs.asked_about_problem = true;
        self.save_now();
        if !self.session.has_unsaved_changes() {
            then(self);
            return;
        }
        let problem = match self.session.state() {
            SaveState::Failed(p) => p.clone(),
            _ => SaveProblem::Disk(tr!("problem-could-not-save")),
        };
        let problem_text = problem_text(&problem);
        let elsewhere = matches!(problem, SaveProblem::ChangedOnDisk(_));
        let (text, middle) = if elsewhere {
            (tr!("ask-lose-elsewhere-text", problem = problem_text, action = action), tr!("button-save-ours"))
        } else {
            (tr!("ask-lose-text", problem = problem_text, action = action), tr!("button-choose-another"))
        };
        self.ask(&tr!("ask-not-saved"), &text, &[tr!("button-cancel"), middle, tr!("button-lose-changes")], move |app, choice| match choice {
            Some(1) if elsewhere => {
                app.overwrite_changed_file();
                if !app.session.has_unsaved_changes() {
                    then(app);
                }
            }
            Some(1) => app.choose_library(|_, _| {}),
            Some(2) => then(app),
            _ => {}
        });
    }

    /// Put a different document into the window.
    fn install(&mut self, session: Session) {
        self.tidy_on_close();
        self.session = session;
        self.session.history.work_in(self.session.doc.item.id);
        self.text_grows_from();
        self.dialogs.asked_about_problem = false;
        self.typing.edit = None;
        self.find.current = None;
        self.canvas.document_replaced();
        self.pages = Default::default();
        self.history_replaced();
        self.right.typography = false;
        self.right.line_style = false;
        self.right.font_list = None;
        self.viewport.page = 0;
        self.viewport.fit();
        if let Some(lib) = self.fonts.library.clone() {
            editor::text_fonts::find_missing(&mut self.session.doc, &lib);
            document::layout::relayout(&mut self.session.doc);
        }
        self.update_title();
        if self.session.has_unsaved_changes() {
            self.save_now();
        }
        self.update_overlay();
    }

    /// File > New document (Ctrl+N).
    pub fn new_document(&mut self) {
        self.when_saved(&tr!("action-new-document"), |app| {
            let library = app.library();
            let unit = app.settings.last_unit;
            app.install(Session::new(blank_document(unit), library.as_deref()));
        });
    }

    /// File > New window: another DesignApp window with a new document (open
    /// a file in it to have two files side by side).
    pub fn new_window(&mut self) {
        self.new_window_with(None);
    }

    /// Another DesignApp window (its own process), with this file open or
    /// a new document.
    pub fn new_window_with(&mut self, file: Option<&Path>) {
        let started = std::env::current_exe().and_then(|exe| {
            let mut command = std::process::Command::new(exe);
            if let Some(file) = file {
                command.arg(file);
            }
            command.spawn()
        });
        if let Err(e) = started {
            self.tell(&tr!("ask-could-not-open-window"), &e.to_string());
        }
    }

    /// File > Open… (Ctrl+O).
    pub fn open_document(&mut self) {
        self.when_saved(&tr!("action-open-document"), |app| {
            let start = app.library();
            app.pick(Pick::Open, &tr!("file-open"), start, |app, path| {
                if let Some(path) = path {
                    app.open_path(&path);
                }
            });
        });
    }

    /// Open a file: from outside the library it is copied in; if another
    /// program changed its pages, ask first.
    pub fn open_path(&mut self, path: &Path) {
        let library = self.library();
        // A picture (Step 15f-1): a new document, one page per page of the
        // file (a TIFF's several pages), each the picture's own size.
        if is_picture_path(path) {
            return match picture_session(path, library.as_deref()) {
                Ok(session) => self.install(session),
                Err(e) => self.tell(&tr!("ask-could-not-open"), &e),
            };
        }
        match session::open(path, library.as_deref()) {
            Ok(opened) if !opened.changed_outside => self.install(opened.session),
            Ok(opened) => self.ask_changed_outside(opened.session),
            Err(e) => self.tell(&tr!("ask-could-not-open"), &e.to_string()),
        }
    }

    /// The pages of a file were changed in another program.
    pub fn ask_changed_outside(&mut self, session: Session) {
        self.ask(
            &tr!("ask-changed-outside"),
            &tr!("ask-changed-outside-text"),
            &[tr!("button-open-saved"), tr!("button-do-not-open")],
            move |app, choice| {
                if choice == Some(0) {
                    app.install(session);
                }
            },
        );
    }

    /// File > Save a copy… (Ctrl+Shift+S): a snapshot anywhere; later changes
    /// go only to the library document.
    ///
    /// With a history to give along, a box asks first (the desktop's file
    /// window has no place for our own choices).
    pub fn save_copy(&mut self) {
        if self.session.history.versions().len() < 2 {
            return self.save_copy_with(false);
        }
        self.ask(&tr!("copy-history"), &tr!("copy-history-text"), &[tr!("copy-without-history"), tr!("copy-with-history"), tr!("button-cancel")], |app, choice| {
            if let Some(i @ (0 | 1)) = choice {
                app.save_copy_with(i == 1);
            }
        });
    }

    fn save_copy_with(&mut self, with_history: bool) {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let name = format!("{}.pdf", self.session.name());
        self.pick(Pick::SaveAs(name), &tr!("file-save-copy"), home, move |app, path| {
            let Some(mut path) = path else { return };
            if path.extension().is_none() {
                path.set_extension("pdf");
                if path.exists() {
                    app.tell(&tr!("ask-could-not-save-copy"), &tr!("ask-copy-exists", file = path.display().to_string()));
                    return;
                }
            }
            let own = app.session.file().is_some_and(|f| f.canonicalize().ok() == path.canonicalize().ok());
            if own {
                app.save_now();
                return;
            }
            if let Err(e) = app.session.save_copy(&path, with_history) {
                app.tell(&tr!("ask-could-not-save-copy"), &problem_text(&e));
            }
        });
    }

    /// Ctrl+S and the save icon: save now; a problem is explained.
    pub fn save_or_explain(&mut self) {
        self.save_now();
        if matches!(self.session.state(), SaveState::Failed(_)) && !self.message_open() {
            self.dialogs.asked_about_problem = true;
            self.fix_save_problem();
        }
    }

    /// Quit (menu, Ctrl+Q, the close button, the desktop closing the window):
    /// after saving, or with the user's OK to lose the changes.
    pub fn request_quit(&mut self) {
        self.when_saved(&tr!("action-close"), |app| {
            app.tidy_on_close();
            app.quit_ready = true;
        });
    }
}

/// A save problem in the interface's language.
pub fn problem_text(problem: &SaveProblem) -> String {
    match problem {
        SaveProblem::NoLibrary => tr!("problem-no-library"),
        SaveProblem::LibraryMissing(dir) => tr!("problem-library-missing", folder = dir.display().to_string()),
        SaveProblem::Disk(e) => e.clone(),
        SaveProblem::NotConfirmed(e) => tr!("problem-not-confirmed", error = e.clone()),
        SaveProblem::ChangedOnDisk(file) => tr!("problem-changed-on-disk", file = file.display().to_string()),
    }
}

/// A refused document name in the interface's language.
fn name_problem(e: &editor::library::NameError) -> String {
    use editor::library::NameError;
    match e {
        NameError::Empty => tr!("name-empty"),
        NameError::TooLong => tr!("name-too-long"),
        NameError::BadCharacter(c) => tr!("name-bad-character", character = c.to_string()),
        NameError::StartsWithDot => tr!("name-starts-with-dot"),
        NameError::Taken => tr!("name-taken"),
    }
}

impl App {
    /// Is a window point on the document's name in the title row?
    pub fn on_title_name(&self, p: (f64, f64)) -> bool {
        let r = self.title_name_rect.get();
        p.0 >= r[0] && p.0 < r[2] && p.1 >= r[1] && p.1 < r[3]
    }

    /// A click on the name: a field with the name, all of it selected.
    pub fn start_doc_rename(&mut self) {
        let mut field = ui::TextField::new(self.session.name());
        field.key(ui::FieldKey::SelectAll, false, false);
        self.doc_rename = Some(field);
        self.redraw();
    }

    /// Keys while renaming: Enter applies, Esc keeps the old name, the rest edits.
    pub fn doc_rename_key(&mut self, key: &winit::keyboard::Key<&str>, text: Option<&str>) {
        use ui::FieldKey;
        use winit::keyboard::{Key, NamedKey};
        let (shift, ctrl) = (self.canvas.shift, self.canvas.ctrl);
        match key {
            Key::Named(NamedKey::Enter) => self.apply_doc_rename(),
            Key::Named(NamedKey::Escape) => self.doc_rename = None,
            _ => {
                let Some(field) = self.doc_rename.as_mut() else { return };
                let k = match key {
                    Key::Named(NamedKey::ArrowLeft) => Some(FieldKey::Left),
                    Key::Named(NamedKey::ArrowRight) => Some(FieldKey::Right),
                    Key::Named(NamedKey::Home) => Some(FieldKey::Home),
                    Key::Named(NamedKey::End) => Some(FieldKey::End),
                    Key::Named(NamedKey::Backspace) => Some(FieldKey::Backspace),
                    Key::Named(NamedKey::Delete) => Some(FieldKey::Delete),
                    Key::Character("a") if ctrl => Some(FieldKey::SelectAll),
                    _ => None,
                };
                match (k, text) {
                    (Some(k), _) => field.key(k, shift, ctrl),
                    (None, Some(t)) if !ctrl && t.chars().all(|c| !c.is_control()) => field.insert(t),
                    _ => {}
                }
            }
        }
        self.redraw();
    }

    /// A press while renaming: in the field it places the cursor (true:
    /// used up); elsewhere the new name is applied and the press goes on.
    pub fn rename_press(&mut self, p: (f64, f64)) -> bool {
        let r = self.title_name_rect.get();
        let w = self.doc_rename.as_ref().map_or(0.0, |f| (ui::label_width(&f.text) + 40.0).max(180.0));
        let x = (r[0] + r[2] - w) / 2.0;
        if p.0 >= x && p.0 < x + w && p.1 >= 5.0 && p.1 < crate::bars::TITLE_H - 5.0 {
            if let Some(f) = self.doc_rename.as_mut() {
                f.click(p.0 - x - ui::FIELD_PAD, self.canvas.shift);
            }
            self.redraw();
            return true;
        }
        self.apply_doc_rename();
        false
    }

    /// The new name: the library file gets it with the next save (never
    /// over another document's file).
    fn apply_doc_rename(&mut self) {
        let Some(field) = self.doc_rename.take() else { return };
        let library = self.library();
        match self.session.rename(field.text.trim(), library.as_deref()) {
            Ok(()) => {
                if self.session.has_unsaved_changes() {
                    self.changed();
                }
                self.update_title();
            }
            Err(e) => self.tell(&tr!("ask-could-not-rename"), &name_problem(&e)),
        }
        self.redraw();
    }
}
