//! File > Export… (Step 18a): pages or the selection as pictures (PNG, JPEG,
//! WebP, TIFF) at a chosen resolution. A window like the Line style window,
//! beside the right panel (at the window's right edge when the panels are
//! hidden). The pixel size = the size on paper x ppi. The pictures are drawn
//! and written in a background thread; a message says when they are done.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};

use document::picture_file::ExportFormat;
use ui::{tr, ChoiceOption, Control};

use crate::App;

const WHAT: u32 = 1500;
const FORMAT: u32 = 1501;
const PPI: u32 = 1502;
const PPI_PRESET: u32 = 1503;
const QUALITY: u32 = 1504;
const SEE_THROUGH: u32 = 1505;
const EXPORT: u32 = 1506;
const ONE_FILE: u32 = 1507;

pub fn is_export_id(id: u32) -> bool {
    (1500..1550).contains(&id)
}

const ROW: f64 = 32.0;
const FIELD_H: f64 = 26.0;
const EXPORT_W: f64 = 320.0;
const PRESETS: [f64; 3] = [72.0, 150.0, 300.0];

/// What is exported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum What {
    #[default]
    Page,
    AllPages,
    Selection,
}

/// The window's state (in the right panel's state).
#[derive(Default)]
pub struct ExportState {
    pub open: bool,
    pub what: What,
    /// A label drag's starting value (ppi or quality).
    pub scrub: Option<f64>,
    /// The export running in the background: its answer (a message).
    pub job: Option<Receiver<Result<String, String>>>,
}

fn options(names: &[String]) -> Vec<ChoiceOption> {
    names.iter().map(|t| ChoiceOption { icon: None, text: Some(t.clone()), tip: String::new() }).collect()
}

fn format_ppi(v: f64) -> String {
    let t = format!("{:.2}", v);
    let t = t.trim_end_matches('0').trim_end_matches('.');
    format!("{t} ppi")
}

/// One picture to make: which page (or the selection's objects and box).
#[derive(Clone)]
enum Item {
    Page(usize),
    Objects(Vec<document::model::Object>, [f64; 4]),
}

impl App {
    /// File > Export… (Ctrl+Shift+E): opens or closes the window.
    pub fn open_export(&mut self) {
        let e = &mut self.right.export;
        e.open = !e.open;
        if e.open {
            self.right.line_style = false;
            self.right.typography = false;
            e.what = if self.canvas.tool.selection.ids.is_empty() { What::Page } else { What::Selection };
        }
        self.redraw();
    }

    pub fn export_rect(&self) -> Option<[f64; 4]> {
        if !self.right.export.open {
            return None;
        }
        let mut scratch = Vec::new();
        let height = self.export_rows(&mut scratch, 0.0, 0.0, EXPORT_W - 24.0) + 10.0;
        let (w, _) = self.window_size();
        let x1 = w - self.right_width() - 8.0;
        let top = crate::bars::TOOLBAR_H + 8.0;
        Some([x1 - EXPORT_W, top, x1, top + height])
    }

    pub fn on_export(&self, p: (f64, f64)) -> bool {
        self.export_rect().is_some_and(|r| p.0 >= r[0] && p.0 < r[2] && p.1 >= r[1] && p.1 < r[3])
    }

    /// Esc: closes the window; true if it was open.
    pub fn close_export(&mut self) -> bool {
        std::mem::take(&mut self.right.export.open)
    }

    /// A press while the window is open: on it, it works; elsewhere it
    /// closes it and the press does its normal work too (one click selects
    /// an object and closes the window). Never used up: false.
    pub fn export_press(&mut self, p: (f64, f64)) -> bool {
        if self.export_rect().is_some() && !self.on_export(p) {
            self.right.export.open = false;
            self.redraw();
        }
        false
    }

    pub fn export_controls(&self, c: &mut Vec<Control>) {
        let Some(r) = self.export_rect() else { return };
        self.export_rows(c, r[0] + 12.0, r[1] + 6.0, r[2] - 12.0);
    }

    /// What will be exported now (the selection only while something is selected).
    fn export_what(&self) -> What {
        let what = self.right.export.what;
        if what == What::Selection && self.canvas.tool.selection.ids.is_empty() {
            What::Page
        } else {
            what
        }
    }

    fn export_rows(&self, c: &mut Vec<Control>, left: f64, mut y: f64, right: f64) -> f64 {
        let row = |y: f64| [left, y + (ROW - FIELD_H) / 2.0, right, y + (ROW + FIELD_H) / 2.0];
        let s = &self.settings;
        c.push(Control::Heading { rect: [left, y, right, y + ROW], text: tr!("export-title") });
        y += ROW;
        // What: this page, all pages, the selection.
        let mut names = vec![tr!("export-this-page"), tr!("export-all-pages")];
        let selected = !self.canvas.tool.selection.ids.is_empty();
        if selected {
            names.push(tr!("export-selection"));
        }
        let what = self.export_what();
        let index = match what {
            What::Page => 0,
            What::AllPages => 1,
            What::Selection => 2,
        };
        c.push(Control::Choice { id: WHAT, rect: row(y), options: options(&names), selected: Some(index) });
        y += ROW;
        // Format.
        let names: Vec<String> = ["PNG", "JPEG", "WebP", "TIFF"].iter().map(|t| t.to_string()).collect();
        let format = ExportFormat::ALL.iter().position(|f| *f == s.export_format);
        c.push(Control::Choice { id: FORMAT, rect: row(y), options: options(&names), selected: format });
        y += ROW;
        // Resolution: a field and the usual values.
        let r = row(y);
        c.push(Control::Field { id: PPI, rect: [left + 92.0, r[1], left + 170.0, r[3]], text: format_ppi(s.export_ppi), label: Some((tr!("export-resolution"), [left, r[1], left + 90.0, r[3]])), scrub: true });
        let preset = PRESETS.iter().position(|v| (*v - s.export_ppi).abs() < 1e-9);
        let names: Vec<String> = PRESETS.iter().map(|v| v.to_string()).collect();
        c.push(Control::Choice { id: PPI_PRESET, rect: [left + 176.0, r[1], right, r[3]], options: options(&names), selected: preset });
        y += ROW;
        // The size in pixels.
        c.push(Control::Note { rect: [left, y, right, y + ROW], text: self.export_size_note(), dim: true });
        y += ROW;
        if s.export_format == ExportFormat::Jpeg {
            let r = row(y);
            c.push(Control::Field { id: QUALITY, rect: [left + 92.0, r[1], left + 170.0, r[3]], text: format!("{}%", s.export_quality), label: Some((tr!("export-quality"), [left, r[1], left + 90.0, r[3]])), scrub: true });
            y += ROW;
        } else {
            let r = row(y);
            c.push(Control::Toggle { id: SEE_THROUGH, rect: r, label: tr!("export-see-through"), on: s.export_see_through });
            y += ROW;
        }
        // All pages as TIFF: one file with every page, or a file each.
        if self.tiff_pages_possible() {
            c.push(Control::Toggle { id: ONE_FILE, rect: row(y), label: tr!("export-one-tiff"), on: s.export_tiff_one_file });
            y += ROW;
        }
        let r = row(y);
        c.push(Control::Button { id: EXPORT, rect: [right - 120.0, r[1], right, r[3]], text: tr!("export-button") });
        y += ROW;
        y
    }

    /// "2480 × 3508 px" (the current page or the selection; all pages:
    /// the count too), or why it cannot be made.
    fn export_size_note(&self) -> String {
        let scale = self.settings.export_ppi / 72.0;
        let size = match self.export_items().first() {
            Some(Item::Page(i)) => {
                let i = if self.export_what() == What::AllPages { self.current_page_index_export() } else { *i };
                let p = &self.session.doc.pages[i];
                (p.width.to_pt(), p.height.to_pt())
            }
            Some(Item::Objects(_, b)) => (b[2] - b[0], b[3] - b[1]),
            None => return String::new(),
        };
        let note = match render::export_size(size.0, size.1, scale) {
            Some((w, h)) => tr!("export-pixels", width = w.to_string(), height = h.to_string()),
            None => tr!("export-too-big", most = render::MAX_EXPORT_SIDE.to_string()),
        };
        let n = self.session.doc.pages.len();
        if self.export_what() == What::AllPages && n > 1 {
            format!("{note} · {}", tr!("export-pages", count = n))
        } else {
            note
        }
    }

    fn current_page_index_export(&self) -> usize {
        self.viewport.page.min(self.session.doc.pages.len().saturating_sub(1))
    }

    /// The pictures to make.
    fn export_items(&self) -> Vec<Item> {
        let doc = &self.session.doc;
        match self.export_what() {
            What::Page => vec![Item::Page(self.current_page_index_export())],
            What::AllPages => (0..doc.pages.len()).map(Item::Page).collect(),
            What::Selection => {
                let objects: Vec<document::model::Object> = self.canvas.tool.selection.ids.iter().filter_map(|id| doc.find_object(*id)).filter(|o| !o.hidden).cloned().collect();
                match editor::hit::bounds_of_all(objects.iter()) {
                    Some(b) => vec![Item::Objects(objects, [b.left.to_pt(), b.top.to_pt(), b.right.to_pt(), b.bottom.to_pt()])],
                    None => Vec::new(),
                }
            }
        }
    }

    /// All pages (more than one) as TIFF: they can go into one file.
    fn tiff_pages_possible(&self) -> bool {
        self.export_what() == What::AllPages && self.settings.export_format == ExportFormat::Tiff && self.session.doc.pages.len() > 1
    }

    fn one_tiff(&self) -> bool {
        self.tiff_pages_possible() && self.settings.export_tiff_one_file
    }

    pub fn export_click(&mut self, id: u32) {
        match id {
            ONE_FILE => {
                self.settings.export_tiff_one_file = !self.settings.export_tiff_one_file;
                self.save_settings_quietly();
            }
            SEE_THROUGH => {
                self.settings.export_see_through = !self.settings.export_see_through;
                self.save_settings_quietly();
            }
            EXPORT => self.start_export(),
            _ => {}
        }
        self.redraw();
    }

    pub fn export_choose(&mut self, id: u32, i: usize) {
        match id {
            WHAT => self.right.export.what = [What::Page, What::AllPages, What::Selection][i.min(2)],
            FORMAT => self.settings.export_format = ExportFormat::ALL[i.min(3)],
            PPI_PRESET => self.settings.export_ppi = PRESETS[i.min(2)],
            _ => {}
        }
        self.save_settings_quietly();
        self.redraw();
    }

    pub fn export_commit(&mut self, id: u32, text: &str) {
        let t = text.trim().trim_end_matches('%').trim_end_matches("ppi").trim();
        let Some(v) = editor::input::parse_number(t) else { return };
        match id {
            PPI if v > 0.0 => self.settings.export_ppi = v.clamp(1.0, 10000.0),
            QUALITY => self.settings.export_quality = v.round().clamp(1.0, 100.0) as u8,
            _ => return,
        }
        self.save_settings_quietly();
        self.redraw();
    }

    pub fn export_scrub_start(&mut self, id: u32) {
        self.right.export.scrub = Some(if id == QUALITY { self.settings.export_quality as f64 } else { self.settings.export_ppi });
        self.begin_endless_drag();
    }

    /// Label drag: ppi 1 per 4 pixels (Shift 10, Ctrl 0.1), quality 1% (Shift 10).
    pub fn export_scrub(&mut self, id: u32, dx: f64) {
        let Some(start) = self.right.export.scrub else { return };
        let steps = (dx / 4.0).round();
        if id == QUALITY {
            let step = if self.canvas.shift { 10.0 } else { 1.0 };
            self.settings.export_quality = (start + steps * step).round().clamp(1.0, 100.0) as u8;
        } else {
            let step = if self.canvas.shift { 10.0 } else if self.canvas.ctrl { 0.1 } else { 1.0 };
            self.settings.export_ppi = ((start + steps * step) * 10.0).round().clamp(10.0, 100000.0) / 10.0;
        }
        self.redraw();
    }

    pub fn export_scrub_end(&mut self) {
        self.right.export.scrub = None;
        self.save_settings_quietly();
        self.end_endless_drag();
    }

    fn save_settings_quietly(&self) {
        if let Err(e) = self.settings.save() {
            eprintln!("Could not save the settings: {e}");
        }
    }

    /// The Export button: asks where (a file, or a folder for all pages),
    /// then makes the pictures in the background.
    fn start_export(&mut self) {
        let items = self.export_items();
        if items.is_empty() || self.right.export.job.is_some() {
            return;
        }
        let ext = self.settings.export_format.extension();
        let name = self.session.name().to_string();
        let start = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Pictures"));
        if items.len() > 1 && !self.one_tiff() {
            let count = items.len();
            self.pick(crate::dialogs::Pick::Folder, &tr!("export-choose-folder"), start, move |app, dir| {
                let Some(dir) = dir else { return };
                let paths: Vec<PathBuf> = (1..=count).map(|n| dir.join(format!("{name} - {} {n}.{ext}", tr!("export-page-word")))).collect();
                let existing = paths.iter().filter(|p| p.exists()).count();
                if existing > 0 {
                    let buttons = [tr!("export-replace"), tr!("button-cancel")];
                    app.ask(&tr!("export-title"), &tr!("ask-export-replace", count = existing), &buttons, move |app, answer| {
                        if answer == Some(0) {
                            app.run_export(items, paths);
                        }
                    });
                } else {
                    app.run_export(items, paths);
                }
            });
            return;
        }
        let file = match (&items[0], self.session.doc.pages.len()) {
            _ if self.one_tiff() => format!("{name}.{ext}"),
            (Item::Page(i), n) if n > 1 => format!("{name} - {} {}.{ext}", tr!("export-page-word"), i + 1),
            (Item::Page(_), _) => format!("{name}.{ext}"),
            (Item::Objects(objects, _), _) => match objects.as_slice() {
                [o] => format!("{}.{ext}", o.name.clone().unwrap_or_else(|| name.clone())),
                _ => format!("{name}.{ext}"),
            },
        };
        self.pick(crate::dialogs::Pick::SavePicture(file, ext.to_string()), &tr!("export-title"), start, move |app, path| {
            let Some(mut path) = path else { return };
            if path.extension().is_none() {
                path.set_extension(ext);
            }
            app.run_export(items, vec![path]);
        });
    }

    fn run_export(&mut self, items: Vec<Item>, paths: Vec<PathBuf>) {
        let doc = self.session.doc.clone();
        let (format, ppi, quality, see_through) = (self.settings.export_format, self.settings.export_ppi, self.settings.export_quality, self.settings.export_see_through && self.settings.export_format.has_see_through());
        let proxy = self.dialogs.proxy.clone();
        let (tx, rx) = channel();
        self.right.export.job = Some(rx);
        self.right.export.open = false;
        std::thread::spawn(move || {
            let result = if items.len() > 1 && paths.len() == 1 {
                export_one_tiff(&doc, &items, &paths[0], ppi, see_through)
            } else {
                export_all(&doc, &items, &paths, format, ppi, quality, see_through)
            };
            let _ = tx.send(result);
            if let Some(p) = proxy {
                p.wake_up();
            }
        });
        self.redraw();
    }

    /// The window was woken: an export may have finished.
    pub fn export_finished(&mut self) {
        let Some(rx) = &self.right.export.job else { return };
        let Ok(result) = rx.try_recv() else { return };
        self.right.export.job = None;
        match result {
            Ok(text) => self.toast(&text),
            Err(text) => self.tell(&tr!("export-failed"), &text),
        }
    }
}

/// Makes and writes every picture; the message for the user.
fn export_all(doc: &document::model::Document, items: &[Item], paths: &[PathBuf], format: ExportFormat, ppi: f64, quality: u8, see_through: bool) -> Result<String, String> {
    let scale = ppi / 72.0;
    for (item, path) in items.iter().zip(paths) {
        let drawn = match item {
            Item::Page(i) => render::render_page(doc, *i, scale, see_through),
            Item::Objects(objects, b) => render::render_selection(doc, objects, *b, scale, see_through),
        };
        let Some((w, h, rgba)) = drawn else {
            return Err(tr!("export-too-big", most = render::MAX_EXPORT_SIDE.to_string()));
        };
        let bytes = document::picture_file::export_file(w, h, &rgba, ppi, format, quality).ok_or_else(|| tr!("export-could-not-pack"))?;
        write_safely(path, &bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(match paths {
        [one] => tr!("export-done-one", file = one.display().to_string()),
        _ => tr!("export-done-many", count = paths.len(), folder = paths[0].parent().map(|p| p.display().to_string()).unwrap_or_default()),
    })
}

/// Every page drawn and packed into one TIFF, a page each.
fn export_one_tiff(doc: &document::model::Document, items: &[Item], path: &Path, ppi: f64, see_through: bool) -> Result<String, String> {
    let mut tiff = document::picture_file::TiffPages::default();
    for item in items {
        let drawn = match item {
            Item::Page(i) => render::render_page(doc, *i, ppi / 72.0, see_through),
            Item::Objects(objects, b) => render::render_selection(doc, objects, *b, ppi / 72.0, see_through),
        };
        let (w, h, rgba) = drawn.ok_or_else(|| tr!("export-too-big", most = render::MAX_EXPORT_SIDE.to_string()))?;
        tiff.add(w, h, &rgba, ppi).ok_or_else(|| tr!("export-could-not-pack"))?;
    }
    write_safely(path, &tiff.finish()).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(tr!("export-done-tiff", count = items.len(), file = path.display().to_string()))
}

/// Written to a hidden file first, then renamed over the target (never a
/// half-written picture).
fn write_safely(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let dir = path.parent().unwrap_or(Path::new("."));
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let temp = dir.join(format!(".{name}.part"));
    {
        let mut f = std::fs::File::create(&temp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&temp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_and_selections_are_written_as_picture_files() {
        let doc = document::model::Document::sample();
        let dir = std::env::temp_dir().join(format!("designapp-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for format in ExportFormat::ALL {
            let path = dir.join(format!("page.{}", format.extension()));
            let done = export_all(&doc, &[Item::Page(0)], std::slice::from_ref(&path), format, 72.0, 90, false).unwrap();
            assert!(done.contains("page."), "{done}");
            let back = image::load_from_memory(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!((back.width(), back.height()), (595, 842), "A4 at 72 ppi, {format:?}");
        }
        // The selection: just its box, see-through around the shapes.
        let rect = doc.pages[0].objects[0].clone();
        let b = editor::hit::bounds(&rect).unwrap();
        let path = dir.join("rect.png");
        let area = [b.left.to_pt(), b.top.to_pt(), b.right.to_pt(), b.bottom.to_pt()];
        export_all(&doc, &[Item::Objects(vec![rect], area)], std::slice::from_ref(&path), ExportFormat::Png, 144.0, 90, true).unwrap();
        let back = image::load_from_memory(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!((back.width(), back.height()), (567, 283), "100 x 50 mm at 144 ppi");
        assert!(!dir.join(".rect.png.part").exists(), "no leftovers");
        // All pages in one TIFF.
        let mut doc = doc;
        doc.add_page(document::units::Length::from_mm(100.0), document::units::Length::from_mm(50.0));
        let path = dir.join("all.tif");
        let done = export_one_tiff(&doc, &[Item::Page(0), Item::Page(1)], &path, 72.0, false).unwrap();
        assert!(done.contains("all.tif"), "{done}");
        assert_eq!(document::image::page_count(&std::fs::read(&path).unwrap()), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
