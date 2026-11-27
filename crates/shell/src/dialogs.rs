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

/// What happens after a message box: gets the chosen button (None = Esc).
type Answer = Box<dyn FnOnce(&mut App, Option<usize>)>;
/// What happens after a file dialog: gets the chosen path (None = cancelled).
type Picked = Box<dyn FnOnce(&mut App, Option<PathBuf>)>;

#[derive(Default)]
pub struct Dialogs {
    pub message: Option<ui::MessageBox>,
    answer: Option<Answer>,
    /// A file dialog is open: its result arrives here.
    pending: Option<(Receiver<Option<PathBuf>>, Picked)>,
    /// The current save problem was already explained (not asked again
    /// until saving works again).
    asked_about_problem: bool,
    /// Wakes the window when a file dialog answers.
    pub proxy: Option<winit::event_loop::EventLoopProxy>,
    /// Opened at start, but its pages were changed in another program: ask first.
    pub startup_opened: Option<Session>,
}

/// What a file dialog asks for.
enum Pick {
    Pdf,
    SaveAs(String),
    Folder,
}

/// A new document: one A4 page.
pub fn blank_document() -> Document {
    let mut doc = Document::new();
    doc.add_page(Length::from_mm(210.0), Length::from_mm(297.0));
    doc
}

impl Dialogs {
    pub fn starting_with(startup_opened: Option<Session>) -> Dialogs {
        Dialogs { startup_opened, ..Default::default() }
    }
}

impl App {
    fn library(&self) -> Option<PathBuf> {
        self.settings.library.clone()
    }

    // --- The message box -------------------------------------------------------

    pub fn ask(&mut self, title: &str, text: &str, buttons: &[&str], then: impl FnOnce(&mut App, Option<usize>) + 'static) {
        self.main_menu = None;
        self.menu_title_open = None;
        self.dialogs.message = Some(ui::MessageBox::new(title, text, buttons, self.window_size()));
        self.dialogs.answer = Some(Box::new(then));
        self.redraw();
    }

    /// Just a message with an OK button.
    pub fn tell(&mut self, title: &str, text: &str) {
        self.ask(title, text, &["OK"], |_, _| {});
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
        if let Some(i) = self.dialogs.message.as_ref().and_then(|m| m.button_at(p)) {
            self.answer(Some(i));
        }
    }

    /// Enter = the main (first) button, Esc = no choice.
    pub fn message_key(&mut self, key: &winit::keyboard::Key<&str>) {
        use winit::keyboard::{Key, NamedKey};
        match key {
            Key::Named(NamedKey::Enter) => self.answer(Some(0)),
            Key::Named(NamedKey::Escape) => self.answer(None),
            _ => {}
        }
    }

    fn answer(&mut self, choice: Option<usize>) {
        self.dialogs.message = None;
        if let Some(then) = self.dialogs.answer.take() {
            then(self, choice);
        }
        self.redraw();
    }

    // --- File dialogs ----------------------------------------------------------

    /// Opens a system file dialog in the background; `then` runs when it answers.
    fn pick(&mut self, what: Pick, title: &str, start: Option<PathBuf>, then: impl FnOnce(&mut App, Option<PathBuf>) + 'static) {
        let (tx, rx) = channel();
        let proxy = self.dialogs.proxy.clone();
        let title = title.to_string();
        std::thread::spawn(move || {
            let mut dialog = rfd::FileDialog::new().set_title(&title);
            if let Some(dir) = start.filter(|d| d.is_dir()) {
                dialog = dialog.set_directory(dir);
            }
            let result = match what {
                Pick::Pdf => dialog.add_filter("PDF documents", &["pdf"]).pick_file(),
                Pick::SaveAs(name) => dialog.add_filter("PDF documents", &["pdf"]).set_file_name(name).save_file(),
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
        match &problem {
            SaveProblem::NoLibrary => self.ask(
                "Your changes are not saved",
                "Choose the folder where DesignApp keeps your documents.",
                &["Choose folder\u{2026}", "Later"],
                |app, choice| {
                    if choice == Some(0) {
                        app.choose_library(|_, _| {});
                    }
                },
            ),
            SaveProblem::LibraryMissing(dir) => {
                let dir = dir.clone();
                self.ask(
                    "Your library folder is gone",
                    &format!("{problem}\n\nYour changes are not saved. Create the folder again, or choose another one."),
                    &["Create it again", "Choose another folder\u{2026}", "Later"],
                    move |app, choice| match choice {
                        Some(0) => match std::fs::create_dir_all(&dir) {
                            Ok(()) => {
                                app.session.moved_to_library(&dir);
                                app.save_now();
                            }
                            Err(e) => app.tell("Could not create the folder", &e.to_string()),
                        },
                        Some(1) => app.choose_library(|_, _| {}),
                        _ => {}
                    },
                )
            }
            SaveProblem::ChangedOnDisk(_) => self.ask(
                "The file was changed by another program",
                &format!("{problem}\n\nDesignApp has not overwritten it. Save DesignApp\u{2019}s version over it, or leave the other program\u{2019}s version."),
                &["Save DesignApp\u{2019}s version", "Later"],
                |app, choice| {
                    if choice == Some(0) {
                        app.overwrite_changed_file();
                    }
                },
            ),
            SaveProblem::Disk(_) | SaveProblem::NotConfirmed(_) => self.ask(
                "Your changes are not saved",
                &format!("{problem}\n\nDesignApp keeps trying every few seconds."),
                &["Try again", "Choose another folder\u{2026}", "Later"],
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
        self.pick(Pick::Folder, "Choose your library folder", start, move |app, dir| match dir {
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
            self.tell("Could not use this folder", &e.to_string());
            return;
        }
        self.settings.library = Some(dir.clone());
        if let Err(e) = self.settings.save() {
            self.tell("Could not remember the library folder", &format!("{e}\n\nIt is used until DesignApp is closed."));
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
        let text = format!(
            "Every document saves itself in this folder while you work.\n\nSuggested: {}",
            suggested.as_deref().map(|p| p.display().to_string()).unwrap_or_else(|| "(no home folder found)".into())
        );
        self.ask("Where should DesignApp keep your documents?", &text, &["Use this folder", "Choose another folder\u{2026}"], move |app, choice| {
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
            _ => SaveProblem::Disk("The changes could not be saved.".into()),
        };
        let elsewhere = matches!(problem, SaveProblem::ChangedOnDisk(_));
        let (text, middle) = if elsewhere {
            (format!("{problem}\n\nIf you {action} now, the other program\u{2019}s version stays and DesignApp\u{2019}s version is lost."), "Save DesignApp\u{2019}s version")
        } else {
            (format!("{problem}\n\nIf you {action} now, these changes are lost."), "Choose another folder\u{2026}")
        };
        self.ask("Your changes are not saved", &text, &["Cancel", middle, "Lose the changes"], move |app, choice| match choice {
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
        self.session = session;
        self.dialogs.asked_about_problem = false;
        self.typing.edit = None;
        self.canvas.document_replaced();
        self.pages = Default::default();
        self.right.typography = false;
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
        self.when_saved("start a new document", |app| {
            let library = app.library();
            app.install(Session::new(blank_document(), library.as_deref()));
        });
    }

    /// File > New window: another DesignApp window with a new document (open
    /// a file in it to have two files side by side).
    pub fn new_window(&mut self) {
        let started = std::env::current_exe().and_then(|exe| std::process::Command::new(exe).spawn());
        if let Err(e) = started {
            self.tell("Could not open a new window", &e.to_string());
        }
    }

    /// File > Open… (Ctrl+O).
    pub fn open_document(&mut self) {
        self.when_saved("open another document", |app| {
            let start = app.library();
            app.pick(Pick::Pdf, "Open", start, |app, path| {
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
        match session::open(path, library.as_deref()) {
            Ok(opened) if !opened.changed_outside => self.install(opened.session),
            Ok(opened) => self.ask_changed_outside(opened.session),
            Err(e) => self.tell("Could not open the file", &e.to_string()),
        }
    }

    /// The pages of a file were changed in another program.
    pub fn ask_changed_outside(&mut self, session: Session) {
        self.ask(
            "This file was changed in another program",
            "The pages of this PDF were changed after DesignApp saved it. DesignApp can open the version it saved, but the changes made in the other program will not be shown.",
            &["Open saved version", "Do not open"],
            move |app, choice| {
                if choice == Some(0) {
                    app.install(session);
                }
            },
        );
    }

    /// File > Save a copy… (Ctrl+Shift+S): a snapshot anywhere; later changes
    /// go only to the library document.
    pub fn save_copy(&mut self) {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let name = format!("{}.pdf", self.session.name());
        self.pick(Pick::SaveAs(name), "Save a copy", home, |app, path| {
            let Some(mut path) = path else { return };
            if path.extension().is_none() {
                path.set_extension("pdf");
                if path.exists() {
                    app.tell("Could not save the copy", &format!("{} already exists. Please choose another name.", path.display()));
                    return;
                }
            }
            let own = app.session.file().is_some_and(|f| f.canonicalize().ok() == path.canonicalize().ok());
            if own {
                app.save_now();
                return;
            }
            if let Err(e) = document::file::save_to_path(&app.session.doc, &path) {
                app.tell("Could not save the copy", &e.to_string());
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
        self.when_saved("close DesignApp", |app| app.quit_ready = true);
    }
}
