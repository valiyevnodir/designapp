//! Placing pictures (Step 15a): File > Place image… (Ctrl+Shift+K) opens the
//! system's file dialog; the picture lands in the middle of the view on the
//! current page, as a rectangle filled with it, selected (one undo step).
//! Step 15c: files dropped or pasted, pictures pasted from other programs.

use std::path::{Path, PathBuf};

use document::edit::{Command, Parent};
use document::model::Id;
use document::units::Length;
use ui::tr;

use crate::App;

impl App {
    pub fn place_image(&mut self) {
        let start = dirs_pictures();
        self.pick(crate::dialogs::Pick::Image, &tr!("file-place-image"), start, |app, path| {
            if let Some(path) = path {
                app.place_image_file(&path);
            }
        });
    }

    /// Reads a picture file and places it.
    pub fn place_image_file(&mut self, path: &Path) {
        self.read_picture(path, |app, imported, name| app.place_picture(imported, name));
    }

    /// Reads a picture file; a TIFF with several pages first asks which page
    /// (Step 15f-1). `then` gets the picture and its name ("scan, page
    /// 3.tif" for a page); problems are explained in a message.
    pub fn read_picture(&mut self, path: &Path, then: impl FnOnce(&mut App, document::image::Imported, Option<String>) + 'static) {
        let name = path.file_name().map(|n| n.to_string_lossy().to_string());
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) => return self.tell(&tr!("ask-could-not-place"), &e.to_string()),
        };
        if document::image::page_count(&bytes) <= 1 {
            return match document::image::import(&bytes) {
                Ok(imported) => then(self, imported, name),
                Err(e) => self.tell(&tr!("ask-could-not-place"), &e),
            };
        }
        self.ask_which_page(std::sync::Arc::new(bytes), name, move |app, result| match result {
            Some(Ok((imported, name))) => then(app, imported, name),
            Some(Err(e)) => app.tell(&tr!("ask-could-not-place"), &e),
            None => {}
        });
    }

    /// The page chooser for a file with several pages: `then` gets the
    /// chosen page read (with its name), or None when cancelled.
    #[allow(clippy::type_complexity)]
    fn ask_which_page(&mut self, bytes: std::sync::Arc<Vec<u8>>, name: Option<String>, then: impl FnOnce(&mut App, Option<Result<(document::image::Imported, Option<String>), String>>) + 'static) {
        let count = document::image::page_count(&bytes);
        let file = name.clone().unwrap_or_default();
        let text = tr!("ask-which-page-text", name = file.as_str(), count = count as i64);
        self.ask_page(&tr!("ask-which-page"), &text, bytes.clone(), move |app, page| {
            let Some(page) = page else { return then(app, None) };
            let result = document::image::import_page(&bytes, page).map(|imported| (imported, Some(page_name(name.as_deref(), page))));
            then(app, Some(result));
        });
    }

    /// Places an imported picture in the middle of the view.
    pub fn place_picture(&mut self, imported: document::image::Imported, name: Option<String>) {
        self.page_in_view();
        let page = self.viewport.page;
        let Some(page_id) = self.session.doc.pages.get(page).map(|p| p.id) else { return };
        let center = self.visible_area().map(|v| {
            (Length::from_units((v.left.units() + v.right.units()) / 2), Length::from_units((v.top.units() + v.bottom.units()) / 2))
        });
        self.session.doc.remember_import(&imported, name.as_deref());
        let mut object = editor::images::placed(&mut self.session.doc, page, imported.data, imported.ppi, name, center);
        if let Some(layers) = &imported.layers {
            object = editor::images::with_layers(&mut self.session.doc, object, layers);
        }
        let id = object.id;
        let index = self.session.doc.pages[page].objects.len();
        let command = Command::Insert { parent: Parent::Page(page_id), index, object };
        let session = &mut self.session;
        if session.history.execute(&mut session.doc, command).is_ok() {
            self.canvas.tool.clear();
            self.canvas.tool.selection.ids = vec![id];
            self.changed();
            self.update_overlay();
        }
    }
}

/// The name of page `page` (from 0) of a picture file: "scan, page 3.tif".
pub fn page_name(file: Option<&str>, page: usize) -> String {
    let file = file.unwrap_or("");
    let (stem, ext) = match file.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, format!(".{ext}")),
        _ => (file, String::new()),
    };
    format!("{}{ext}", tr!("picture-page-name", name = stem, page = (page + 1) as i64))
}

/// The usual pictures folder (~/Pictures), when there is one.
fn dirs_pictures() -> Option<std::path::PathBuf> {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from)?;
    let pictures = home.join("Pictures");
    Some(if pictures.is_dir() { pictures } else { home })
}

/// Picture files and pictures arriving from outside (Step 15c): dropped
/// from the file manager, or pasted.
pub struct Arrival {
    /// Where they go: a page and a point on it, or None = the middle of the view.
    pub at: Option<(usize, (f64, f64))>,
    /// The one shape a single picture fills instead of becoming a new one.
    pub fill: Option<Id>,
}

impl App {
    /// Files dropped or pasted: our PDFs open in a new window each, picture
    /// files are placed (one onto `arrival.fill` fills it). Files that are
    /// neither, or cannot be read, are reported together. False if none of
    /// the files was a PDF or a picture.
    pub fn receive_files(&mut self, paths: Vec<PathBuf>, arrival: Arrival) -> bool {
        let mut pictures = Vec::new();
        let mut several_pages = Vec::new();
        let mut problems = Vec::new();
        let mut used = false;
        for path in paths {
            let name = path.file_name().map(|n| n.to_string_lossy().to_string());
            if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
                self.new_window_with(Some(&path));
                used = true;
                continue;
            }
            let bytes = match std::fs::read(&path) {
                Ok(b) => b,
                Err(e) => {
                    problems.push(format!("{}: {e}", name.unwrap_or_default()));
                    continue;
                }
            };
            if document::image::page_count(&bytes) > 1 {
                several_pages.push((std::sync::Arc::new(bytes), name));
                continue;
            }
            match document::image::import(&bytes) {
                Ok(imported) => pictures.push((imported, name)),
                Err(e) => problems.push(format!("{}: {e}", name.unwrap_or_default())),
            }
        }
        used |= !pictures.is_empty() || !several_pages.is_empty();
        if used {
            self.choose_pages(several_pages, pictures, arrival, problems);
        }
        used
    }

    /// Asks for the page of each file with several pages, one after the
    /// other (Cancel = that file is left out), then places all the pictures
    /// together and reports the files that could not be read.
    #[allow(clippy::type_complexity)]
    fn choose_pages(
        &mut self,
        mut several_pages: Vec<(std::sync::Arc<Vec<u8>>, Option<String>)>,
        mut pictures: Vec<(document::image::Imported, Option<String>)>,
        arrival: Arrival,
        mut problems: Vec<String>,
    ) {
        if !several_pages.is_empty() {
            let (bytes, name) = several_pages.remove(0);
            let file = name.clone().unwrap_or_default();
            self.ask_which_page(bytes, name, move |app, result| {
                match result {
                    Some(Ok(picture)) => pictures.push(picture),
                    Some(Err(e)) => problems.push(format!("{file}: {e}")),
                    None => {}
                }
                app.choose_pages(several_pages, pictures, arrival, problems);
            });
            return;
        }
        if !pictures.is_empty() {
            self.receive_pictures(pictures, arrival);
        }
        if !problems.is_empty() {
            self.tell(&tr!("ask-could-not-place-some"), &problems.join("\n"));
        }
    }

    /// Pictures arriving: one picture with a shape to fill fills it (the
    /// shape's own picture settings kept); otherwise new pictures side by
    /// side, centered on the point (or the middle of the view), selected.
    /// One undo step.
    pub fn receive_pictures(&mut self, pictures: Vec<(document::image::Imported, Option<String>)>, arrival: Arrival) {
        if let (Some(id), [_]) = (arrival.fill, pictures.as_slice()) {
            let (imported, name) = pictures.into_iter().next().expect("one picture");
            self.session.doc.remember_import(&imported, name.as_deref());
            let key = self.session.doc.add_image(imported.data);
            let doc = &self.session.doc;
            let Some(object) = doc.find_object(id).and_then(|o| editor::images::with_picture(doc, o, &key)) else { return };
            if let Some(page) = document::pages::page_of_object(doc, id) {
                self.switch_page(page);
            }
            let session = &mut self.session;
            if session.history.execute(&mut session.doc, Command::Replace { object }).is_ok() {
                self.canvas.tool.clear();
                self.canvas.tool.selection.ids = vec![id];
                self.changed();
            }
            return;
        }
        let (page, center) = match arrival.at {
            Some((page, (x, y))) => {
                self.switch_page(page);
                (page, Some((Length::from_pt(x), Length::from_pt(y))))
            }
            None => {
                self.page_in_view();
                let center = self.visible_area().map(|v| {
                    (Length::from_units((v.left.units() + v.right.units()) / 2), Length::from_units((v.top.units() + v.bottom.units()) / 2))
                });
                (self.viewport.page, center)
            }
        };
        let Some(page_id) = self.session.doc.pages.get(page).map(|p| p.id) else { return };
        for (imported, name) in &pictures {
            self.session.doc.remember_import(imported, name.as_deref());
        }
        let layers: Vec<_> = pictures.iter().map(|(i, _)| i.layers.clone()).collect();
        let list = pictures.into_iter().map(|(i, name)| (i.data, i.ppi, name)).collect();
        let placed = editor::images::placed_row(&mut self.session.doc, page, list, center);
        let objects: Vec<_> = placed
            .into_iter()
            .zip(layers)
            .map(|(object, layers)| match layers {
                Some(layers) => editor::images::with_layers(&mut self.session.doc, object, &layers),
                None => object,
            })
            .collect();
        let ids: Vec<Id> = objects.iter().map(|o| o.id).collect();
        let start = self.session.doc.pages[page].objects.len();
        let commands = objects.into_iter().enumerate().map(|(k, object)| Command::Insert { parent: Parent::Page(page_id), index: start + k, object }).collect();
        let session = &mut self.session;
        if session.history.execute(&mut session.doc, Command::Batch(commands)).is_ok() {
            self.canvas.tool.clear();
            self.canvas.tool.selection.ids = ids;
            self.changed();
        }
    }
}
