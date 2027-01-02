//! The application state, without any window code: the open document, its undo
//! history, the library folder, and auto-saving. The window (GTK) only shows
//! this state and passes the user's actions to it.

pub mod across;
pub mod align;
pub mod area;
pub mod autolayout;
pub mod clipboard;
pub mod clock;
pub mod draw;
pub mod find;
pub mod flow;
pub mod font_library;
pub mod group;
pub mod guides;
pub mod history_view;
pub mod hit;
pub mod images;
pub mod memory;
pub mod input;
pub mod layers;
pub mod library;
pub mod masters;
pub mod measure;
pub mod page_numbers;
pub mod pagesize;
pub mod props;
pub mod reorder;
pub mod rotate;
pub mod select;
pub mod screen;
pub mod session;
pub mod settings;
pub mod snap;
pub mod spacing;
pub mod story_view;
pub mod text_edit;
pub mod text_fonts;
pub mod text_style;
pub mod text_styles;

#[cfg(test)]
pub(crate) mod test_dir {
    use std::path::PathBuf;

    /// A fresh, empty folder for one test.
    pub fn fresh(name: &str) -> PathBuf {
        let dir = std::env::temp_dir()
            .join(format!("designapp-editor-test-{}", std::process::id()))
            .join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
}
pub mod ui_font;
