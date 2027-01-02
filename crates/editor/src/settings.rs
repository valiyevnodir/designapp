//! The user's settings, kept in the standard Linux place:
//! `$XDG_CONFIG_HOME/designapp/settings.json`, usually `~/.config/designapp/settings.json`.

use crate::snap::RefPoint;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    /// The folder where documents live and auto-save. None until the user chooses.
    #[serde(default)]
    pub library: Option<PathBuf>,
    /// Memory use chosen by hand (None = automatic, `memory::effective`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_mode: Option<crate::memory::MemoryMode>,
    /// The version history as a graph (false: as a list). None = not chosen:
    /// a list with Light memory use, else the graph.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_graph: Option<bool>,
    /// The version history's own width (None: as wide as the right panel).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_width: Option<f64>,
    /// Snap to the page and other objects while dragging (View > Snapping).
    #[serde(default = "yes")]
    pub snapping: bool,
    /// The selection point the numbers and mm rounding refer to.
    #[serde(default)]
    pub reference_point: RefPoint,
    /// Hide the parts of objects outside their page (or spread), the way they
    /// print (View > Clip content to pages). Screen only.
    #[serde(default)]
    pub clip_content: bool,
    /// Show margins (with columns and rows), bleed and guides (View menu).
    #[serde(default = "yes")]
    pub show_margins: bool,
    #[serde(default = "yes")]
    pub show_bleed: bool,
    #[serde(default = "yes")]
    pub show_guides: bool,
    /// Guides cannot be moved or deleted (View > Lock guides).
    #[serde(default)]
    pub lock_guides: bool,
    /// Rulers along the top and left (View > Show rulers).
    #[serde(default = "yes")]
    pub show_rulers: bool,
    /// The tab ruler over a text frame while typing (View > Tab ruler;
    /// off by default: Tab works without it).
    #[serde(default)]
    pub show_tab_ruler: bool,
    /// Font families chosen lately (newest first), at the top of the font list.
    #[serde(default)]
    pub recent_fonts: Vec<String>,
    /// The new window's left panel width (window pixels; it can be dragged).
    #[serde(default = "left_panel_width")]
    pub left_panel_width: f64,
    /// The new window's right panel width (window pixels; it can be dragged).
    #[serde(default = "right_panel_width")]
    pub right_panel_width: f64,
    /// The story editor's width (Step 22; it can be dragged).
    #[serde(default = "story_width")]
    pub story_width: f64,
    /// Sections of the new window's panels that are folded away (by name).
    #[serde(default)]
    pub folded_sections: Vec<String>,
    /// The side panels are hidden (Ctrl+\ in the new window).
    #[serde(default)]
    pub panels_hidden: bool,
    /// The export settings used last (Step 18b): pages and objects never
    /// exported start from them (each keeps its own once exported).
    #[serde(default)]
    pub last_export: document::model::ExportSettings,
    /// The unit chosen last (Step 20): new documents start in it.
    #[serde(default)]
    pub last_unit: document::units::Unit,
    /// Printing (Step 18c): the folder the last "Print to file" went to;
    /// the print window starts there, the file named after the document.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub print_folder: Option<PathBuf>,
    /// The last print went to a printer: the print window starts on the
    /// printer (not on "Print to file").
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub printed_on_printer: bool,
    /// Screens whose real width was measured by hand (Step 20c, View >
    /// Screen size…): the screen's name -> its width in mm. Wins over the
    /// size the screen reports.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub screen_widths: std::collections::BTreeMap<String, f64>,
}

/// The left panel's width at first.
pub const LEFT_PANEL_WIDTH: f64 = 200.0;

fn left_panel_width() -> f64 {
    LEFT_PANEL_WIDTH
}

/// The right panel's width at first.
pub const RIGHT_PANEL_WIDTH: f64 = 280.0;

fn right_panel_width() -> f64 {
    RIGHT_PANEL_WIDTH
}

/// The story editor's width at first.
pub const STORY_WIDTH: f64 = 400.0;

fn story_width() -> f64 {
    STORY_WIDTH
}

fn yes() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            library: None,
            memory_mode: None,
            history_graph: None,
            history_width: None,
            snapping: true,
            reference_point: RefPoint::default(),
            clip_content: false,
            show_margins: true,
            show_bleed: true,
            show_guides: true,
            lock_guides: false,
            show_rulers: true,
            show_tab_ruler: false,
            recent_fonts: Vec::new(),
            left_panel_width: LEFT_PANEL_WIDTH,
            right_panel_width: RIGHT_PANEL_WIDTH,
            story_width: STORY_WIDTH,
            folded_sections: Vec::new(),
            panels_hidden: false,
            last_export: Default::default(),
            last_unit: Default::default(),
            print_folder: None,
            printed_on_printer: false,
            screen_widths: Default::default(),
        }
    }
}

/// The settings folder, or None if neither XDG_CONFIG_HOME nor HOME is set.
pub fn config_dir() -> Option<PathBuf> {
    let base = match std::env::var_os("XDG_CONFIG_HOME") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => PathBuf::from(std::env::var_os("HOME")?).join(".config"),
    };
    Some(base.join("designapp"))
}

/// The suggested library folder: `~/Documents/DesignApp`.
pub fn default_library() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join("Documents").join("DesignApp"))
}

impl Settings {
    /// Read the settings from `dir`. Missing or unreadable settings give the defaults.
    pub fn load_from(dir: &Path) -> Settings {
        fs::read(dir.join("settings.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// Write the settings into `dir` (created if needed), safely: temporary
    /// file, flush, rename.
    pub fn save_to(&self, dir: &Path) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        let json = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        let tmp = dir.join(".settings.json.tmp");
        let mut file = File::create(&tmp)?;
        file.write_all(&json)?;
        file.sync_all()?;
        fs::rename(&tmp, dir.join("settings.json"))
    }

    pub fn load() -> Settings {
        config_dir()
            .map(|dir| Settings::load_from(&dir))
            .unwrap_or_default()
    }

    pub fn save(&self) -> io::Result<()> {
        let dir = config_dir()
            .ok_or_else(|| io::Error::other("no home folder (HOME is not set)"))?;
        self.save_to(&dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir;

    #[test]
    fn settings_round_trip() {
        let dir = test_dir::fresh("settings");
        assert_eq!(Settings::load_from(&dir), Settings::default());
        let settings = Settings {
            library: Some(PathBuf::from("/home/someone/Documents/DesignApp")),
            memory_mode: Some(crate::memory::MemoryMode::Light),
            history_graph: Some(true),
            history_width: Some(500.0),
            snapping: false,
            reference_point: RefPoint::Center,
            clip_content: true,
            show_margins: false,
            show_bleed: true,
            show_guides: false,
            lock_guides: true,
            show_rulers: false,
            show_tab_ruler: true,
            recent_fonts: vec!["Noto Sans".into()],
            left_panel_width: 260.0,
            right_panel_width: 300.0,
            story_width: 420.0,
            folded_sections: vec!["bleed".into()],
            panels_hidden: true,
            last_export: document::model::ExportSettings {
                format: document::picture_file::ExportFormat::Pdf,
                ppi: 150.5,
                pages: document::model::ExportPages::Range,
                range: "1-3, 5".into(),
                page_info: true,
                ..Default::default()
            },
            last_unit: document::units::Unit::Px(document::units::Density::SCREEN),
            print_folder: Some(PathBuf::from("/home/someone/Prints")),
            printed_on_printer: true,
            screen_widths: [("eDP-1".to_string(), 309.5)].into(),
        };
        settings.save_to(&dir).unwrap();
        assert_eq!(Settings::load_from(&dir), settings);
    }

    #[test]
    fn older_settings_files_get_the_new_defaults() {
        let dir = test_dir::fresh("settings-old");
        fs::write(dir.join("settings.json"), br#"{ "library": "/x" }"#).unwrap();
        let s = Settings::load_from(&dir);
        assert_eq!(s.library, Some(PathBuf::from("/x")));
        assert!(s.snapping);
        assert_eq!(s.reference_point, RefPoint::TopLeft);
    }

    #[test]
    fn damaged_settings_give_defaults() {
        let dir = test_dir::fresh("settings-damaged");
        fs::write(dir.join("settings.json"), b"{ not json").unwrap();
        assert_eq!(Settings::load_from(&dir), Settings::default());
    }
}
