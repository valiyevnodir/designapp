//! Placing pictures (Step 15a): File > Place image… (Ctrl+Shift+K) opens the
//! system's file dialog; the picture lands in the middle of the view on the
//! current page, as a rectangle filled with it, selected (one undo step).

use std::path::Path;

use document::edit::{Command, Parent};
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
        let result = std::fs::read(path).map_err(|e| e.to_string()).and_then(|bytes| document::image::import(&bytes));
        let imported = match result {
            Ok(i) => i,
            Err(e) => return self.tell(&tr!("ask-could-not-place"), &e),
        };
        let name = path.file_name().map(|n| n.to_string_lossy().to_string());
        self.place_picture(imported, name);
    }

    /// Places an imported picture in the middle of the view.
    pub fn place_picture(&mut self, imported: document::image::Imported, name: Option<String>) {
        self.page_in_view();
        let page = self.viewport.page;
        let Some(page_id) = self.session.doc.pages.get(page).map(|p| p.id) else { return };
        let center = self.visible_area().map(|v| {
            (Length::from_units((v.left.units() + v.right.units()) / 2), Length::from_units((v.top.units() + v.bottom.units()) / 2))
        });
        let object = editor::images::placed(&mut self.session.doc, page, imported.data, imported.ppi, name, center);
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

/// The usual pictures folder (~/Pictures), when there is one.
fn dirs_pictures() -> Option<std::path::PathBuf> {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from)?;
    let pictures = home.join("Pictures");
    Some(if pictures.is_dir() { pictures } else { home })
}
