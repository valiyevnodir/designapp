//! Export (Steps 18a, 18b): a section at the bottom of the right panel
//! (Figma, Inkscape). With nothing selected it exports pages (this page,
//! all pages or typed pages), with a selection the selection. File types:
//! PNG, JPEG, WebP, TIFF at a chosen resolution (pixels = size on paper x
//! ppi), and PDF for print (bleed, crop marks, page information). The
//! settings are kept in the document with the page or objects exported
//! (owner, 8 Dec); never exported ones start from the last used settings.
//! Files are made in a background thread; a toast says when they are done.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};

use document::edit::Command;
use document::model::{ExportPages, ExportSettings, PicturePacking};
use document::picture_file::ExportFormat;
use ui::{tr, ChoiceOption, Control, Menu, MenuItem};

use crate::App;

const SECTION: u32 = 1500;
const PAGES: u32 = 1501;
const RANGE: u32 = 1502;
const FORMAT: u32 = 1503;
const PPI: u32 = 1504;
const PPI_PRESET: u32 = 1505;
const QUALITY: u32 = 1506;
const SEE_THROUGH: u32 = 1507;
const ONE_FILE: u32 = 1508;
const CROP_MARKS: u32 = 1509;
const PAGE_INFO: u32 = 1510;
const EXPORT: u32 = 1511;
const PIC_PPI: u32 = 1512;
const PIC_PRESET: u32 = 1513;
const PIC_PACK: u32 = 1514;
const CUT_PICTURES: u32 = 1515;
const MORE: u32 = 1516;
/// The tick boxes of the items (up to 30 are listed).
const ITEMS: u32 = 1517;
const MOST_ITEMS: usize = 30;

pub fn is_export_id(id: u32) -> bool {
    (1500..1550).contains(&id)
}

/// The file type list (our own menu): entries 2700 + the type's place.
const MENU_FORMAT: u32 = 2700;

pub fn is_export_menu(id: u32) -> bool {
    (MENU_FORMAT..MENU_FORMAT + 10).contains(&id)
}

/// Its name in `folded_sections`.
const FOLD_KEY: &str = "export";

/// "More options" (PDF): closed unless this is in `folded_sections`.
const MORE_OPEN: &str = "export-more-open";

const ROW: f64 = 32.0;
const FIELD_H: f64 = 26.0;
const PRESETS: [f64; 3] = [72.0, 150.0, 300.0];
/// Pictures in a PDF for print (Step 20d): Original, then these.
const PICTURE_PRESETS: [f64; 3] = [300.0, 150.0, 100.0];
/// A label drag on "Pictures" starts here when it says Original.
const PICTURE_START: f64 = 300.0;

/// The section's state (in the right panel's state).
#[derive(Default)]
pub struct ExportState {
    /// A label drag's starting value (ppi or quality).
    pub scrub: Option<f64>,
    /// The items ticked for the export (None: the one being worked in).
    pub ticked: Option<Vec<document::model::Id>>,
    /// The settings while a label is dragged (stored when it ends: one step).
    pub live: Option<ExportSettings>,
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

/// A file type's name in the list and on its button.
fn format_name(f: ExportFormat) -> String {
    match f {
        ExportFormat::Png => "PNG".into(),
        ExportFormat::Jpeg => "JPEG".into(),
        ExportFormat::Webp => "WebP".into(),
        ExportFormat::Tiff => "TIFF".into(),
        ExportFormat::Pdf => tr!("export-pdf-print"),
    }
}

/// One picture to make: which page (or the selection's objects and box).
#[derive(Clone)]
enum Item {
    Page(usize),
    Objects(Vec<document::model::Object>, [f64; 4]),
}

impl App {
    /// File > Export… (Ctrl+Shift+E): shows the panels, opens the Export
    /// section and scrolls the panel to it.
    pub fn open_export(&mut self) {
        if self.settings.panels_hidden {
            self.toggle_panels();
        }
        self.right.line_style = false;
        self.right.typography = false;
        self.settings.folded_sections.retain(|s| s != FOLD_KEY);
        self.save_settings_quietly();
        let top = crate::bars::TOOLBAR_H + 8.0;
        if let Some(r) = self.right_controls().controls.iter().find(|c| matches!(c, Control::Section { id: SECTION, .. })).map(|c| c.rect()) {
            self.right.scroll += r[1] - top;
            self.right_scroll(None, Some(0.0));
        }
        self.redraw();
    }

    fn selecting(&self) -> bool {
        !self.canvas.tool.selection.ids.is_empty()
    }

    fn current_page_index_export(&self) -> usize {
        self.viewport.page.min(self.session.doc.pages.len().saturating_sub(1))
    }

    /// The settings shown and used now: while a label is dragged its live
    /// copy; with a selection the first selected object's own settings;
    /// else the current page's; else the last used. A selection cannot be
    /// a PDF for print (PNG instead).
    fn export_settings(&self) -> ExportSettings {
        if let Some(live) = &self.right.export.live {
            return live.clone();
        }
        let doc = &self.session.doc;
        let own = if self.selecting() {
            self.canvas.tool.selection.ids.iter().filter_map(|id| doc.find_object(*id)).find_map(|o| o.export.clone())
        } else {
            doc.pages.get(self.current_page_index_export()).and_then(|p| p.export.clone())
        };
        // Never exported: the last used settings at the document's ppi (Step 20).
        let mut s = own.unwrap_or_else(|| ExportSettings { ppi: doc.density().ppi(), ..self.settings.last_export.clone() });
        if self.selecting() && !s.format.is_picture() {
            s.format = ExportFormat::Png;
        }
        s
    }

    /// Stores changed settings with what is exported (one undo step) and
    /// as the last used ones.
    fn set_export(&mut self, new: ExportSettings) {
        self.right.export.live = None;
        self.settings.last_export = new.clone();
        self.save_settings_quietly();
        let doc = &self.session.doc;
        let commands: Vec<Command> = if self.selecting() {
            self.canvas.tool.selection.ids.iter().filter_map(|id| doc.find_object(*id)).filter(|o| o.export.as_ref() != Some(&new)).map(|o| {
                let mut object = o.clone();
                object.export = Some(new.clone());
                Command::Replace { object }
            }).collect()
        } else {
            doc.pages.get(self.current_page_index_export()).filter(|p| p.export.as_ref() != Some(&new)).map(|p| Command::SetPageExport { page: p.id, export: Some(new.clone()) }).into_iter().collect()
        };
        if commands.is_empty() {
            self.redraw();
            return;
        }
        let command = if commands.len() == 1 { commands.into_iter().next().unwrap() } else { Command::Batch(commands) };
        if self.session.history.execute(&mut self.session.doc, command).is_ok() {
            self.changed();
        }
        self.redraw();
    }

    /// The Export section (at the bottom of the panel, below `y`).
    pub fn export_controls(&self, c: &mut Vec<Control>, mut y: f64, left: f64, right: f64) -> f64 {
        let row = |y: f64| [left, y + (ROW - FIELD_H) / 2.0, right, y + (ROW + FIELD_H) / 2.0];
        let open = !self.settings.folded_sections.iter().any(|s| s == FOLD_KEY);
        let title = if self.selecting() { tr!("export-title-selection") } else { tr!("export-title") };
        c.push(Control::Section { id: SECTION, rect: [left - 4.0, y + 2.0, right, y + ROW - 2.0], text: title, open });
        y += ROW;
        if !open {
            return y;
        }
        let s = self.export_settings();
        let label = |text: String, y: f64, c: &mut Vec<Control>| c.push(Control::Note { rect: [left, y, left + 84.0, y + ROW], text, dim: true });
        // The items of the canvas, each to a file of its own.
        let ticked = self.ticked_items();
        if !self.selecting() && (self.item_choices().len() > 1 || self.many_ticked()) {
            label(tr!("export-items"), y, c);
            y += ROW - 6.0;
            for (k, (index, id)) in self.item_choices().into_iter().enumerate().take(MOST_ITEMS) {
                c.push(Control::Toggle { id: ITEMS + k as u32, rect: row(y), label: self.item_name(index), on: ticked.contains(&id) });
                y += ROW - 4.0;
            }
            y += 8.0;
        }
        // Which pages (not for a selection; several items: all of them).
        if !self.selecting() && !self.many_ticked() {
            let names = [tr!("export-this-page"), tr!("export-all-pages"), tr!("export-some-pages")];
            let index = match s.pages {
                ExportPages::This => 0,
                ExportPages::All => 1,
                ExportPages::Range => 2,
            };
            c.push(Control::Choice { id: PAGES, rect: row(y), options: options(&names), selected: Some(index) });
            y += ROW;
            if s.pages == ExportPages::Range {
                let r = row(y);
                c.push(Control::Field { id: RANGE, rect: [left + 88.0, r[1], right, r[3]], text: if s.range.trim().is_empty() { "all".into() } else { s.range.clone() }, label: Some((tr!("export-pages-label"), [left, r[1], left + 86.0, r[3]])), scrub: false });
                y += ROW;
                c.push(Control::Note { rect: [left + 88.0, y - 6.0, right, y + ROW - 10.0], text: tr!("export-range-hint"), dim: true });
                y += ROW - 8.0;
            }
        }
        // The file type: a list (more types will come).
        label(tr!("export-format"), y, c);
        let r = row(y);
        c.push(Control::Button { id: FORMAT, rect: [left + 88.0, r[1], right, r[3]], text: format!("{} ▾", format_name(s.format)) });
        y += ROW;
        if s.format.is_picture() {
            // Resolution: a field and the usual values.
            let r = row(y);
            c.push(Control::Field { id: PPI, rect: [left + 88.0, r[1], right, r[3]], text: format_ppi(s.ppi), label: Some((tr!("export-resolution"), [left, r[1], left + 86.0, r[3]])), scrub: true });
            y += ROW;
            let r = row(y);
            let preset = PRESETS.iter().position(|v| (*v - s.ppi).abs() < 1e-9);
            let names: Vec<String> = PRESETS.iter().map(|v| format_ppi(*v)).collect();
            c.push(Control::Choice { id: PPI_PRESET, rect: [left + 88.0, r[1], right, r[3]], options: options(&names), selected: preset });
            y += ROW;
            if !self.many_ticked() {
                c.push(Control::Note { rect: [left + 88.0, y, right, y + ROW], text: self.export_size_note(&s), dim: true });
                y += ROW;
            }
            if s.format == ExportFormat::Jpeg {
                let r = row(y);
                c.push(Control::Field { id: QUALITY, rect: [left + 88.0, r[1], right, r[3]], text: format!("{}%", s.quality), label: Some((tr!("export-quality"), [left, r[1], left + 86.0, r[3]])), scrub: true });
            } else {
                c.push(Control::Toggle { id: SEE_THROUGH, rect: row(y), label: tr!("export-see-through"), on: s.see_through });
            }
            y += ROW;
            // Several pages as TIFF: one file with every page, or a file each.
            if self.tiff_pages_possible(&s) || (s.format == ExportFormat::Tiff && self.many_ticked()) {
                c.push(Control::Toggle { id: ONE_FILE, rect: row(y), label: tr!("export-one-tiff"), on: s.one_file });
                y += ROW;
            }
        } else {
            // PDF: everything else folded under "More options" (owner, 20 Dec),
            // closed until opened.
            let more = self.settings.folded_sections.iter().any(|k| k == MORE_OPEN);
            c.push(Control::Section { id: MORE, rect: [left - 4.0, y + 2.0, right, y + ROW - 2.0], text: tr!("export-more"), open: more });
            y += ROW;
            if more {
                let hint = |text: String, y: &mut f64, c: &mut Vec<Control>| {
                    for line in crate::text_panel::wrap(&text, right - left) {
                        c.push(Control::Note { rect: [left, *y, right, *y + 20.0], text: line, dim: true });
                        *y += 20.0;
                    }
                    *y += ROW - 20.0;
                };
                // Compression (owner, 20 Dec): None (as stored), Lossless zip, Lossy JPEG.
                c.push(Control::Note { rect: [left, y, right, y + ROW], text: tr!("export-compression"), dim: true });
                y += ROW - 6.0;
                let names = [tr!("export-compress-none"), tr!("export-compress-zip"), tr!("export-compress-jpeg")];
                let selected = match s.picture_packing {
                    PicturePacking::Fast => 0,
                    PicturePacking::Smaller => 1,
                    PicturePacking::Jpeg => 2,
                };
                c.push(Control::Choice { id: PIC_PACK, rect: row(y), options: options(&names), selected: Some(selected) });
                y += ROW;
                if s.picture_packing == PicturePacking::Jpeg {
                    let r = row(y);
                    c.push(Control::Field { id: QUALITY, rect: [left + 88.0, r[1], right, r[3]], text: format!("{}%", s.quality), label: Some((tr!("export-quality"), [left, r[1], left + 86.0, r[3]])), scrub: true });
                    y += ROW;
                }
                hint(
                    match s.picture_packing {
                        PicturePacking::Fast => tr!("export-compress-none-hint"),
                        PicturePacking::Smaller => tr!("export-compress-zip-hint"),
                        PicturePacking::Jpeg => tr!("export-compress-jpeg-hint"),
                    },
                    &mut y,
                    c,
                );
                // Pictures (Step 20d): Original or a resolution they come down to.
                let r = row(y);
                let text = s.picture_ppi.map_or_else(|| tr!("export-original"), format_ppi);
                c.push(Control::Field { id: PIC_PPI, rect: [left + 88.0, r[1], right, r[3]], text, label: Some((tr!("export-pictures"), [left, r[1], left + 86.0, r[3]])), scrub: true });
                y += ROW;
                let r = row(y);
                let mut names = vec![tr!("export-original")];
                names.extend(PICTURE_PRESETS.iter().map(|v| format!("{v}")));
                let selected = match s.picture_ppi {
                    None => Some(0),
                    Some(v) => PICTURE_PRESETS.iter().position(|p| (*p - v).abs() < 1e-9).map(|i| i + 1),
                };
                c.push(Control::Choice { id: PIC_PRESET, rect: [left + 88.0, r[1], right, r[3]], options: options(&names), selected });
                y += ROW;
                hint(tr!("export-pictures-hint"), &mut y, c);
                // Cropped JPEGs: whole with the rest hidden, or cut without
                // loss on their own grid.
                c.push(Control::Toggle { id: CUT_PICTURES, rect: row(y), label: tr!("export-cut-pictures"), on: s.cut_pictures });
                y += ROW;
                hint(if s.cut_pictures { tr!("export-cut-pictures-on") } else { tr!("export-cut-pictures-off") }, &mut y, c);
                c.push(Control::Toggle { id: CROP_MARKS, rect: row(y), label: tr!("export-crop-marks"), on: s.crop_marks });
                y += ROW;
                c.push(Control::Toggle { id: PAGE_INFO, rect: row(y), label: tr!("export-page-info"), on: s.page_info });
                y += ROW;
            }
            c.push(Control::Note { rect: [left, y, right, y + ROW], text: self.bleed_note(), dim: true });
            y += ROW;
        }
        let r = row(y);
        c.push(Control::Button { id: EXPORT, rect: [left, r[1], right, r[3]], text: tr!("export-button") });
        y + ROW
    }

    /// The items that can be exported: place and ID (not the loose objects:
    /// those are exported by selecting them).
    fn item_choices(&self) -> Vec<(usize, document::model::Id)> {
        self.session.doc.items().enumerate().filter(|(_, (i, ..))| !i.loose).map(|(k, (i, ..))| (k, i.id)).collect()
    }

    fn ticked_items(&self) -> Vec<document::model::Id> {
        let all = self.item_choices();
        match &self.right.export.ticked {
            Some(t) => all.into_iter().map(|(_, id)| id).filter(|id| t.contains(id)).collect(),
            // Nothing selected (or loose objects worked in): every canvas.
            None if self.no_canvas_chosen() => all.into_iter().map(|(_, id)| id).collect(),
            None => vec![self.session.doc.item.id],
        }
    }

    fn no_canvas_chosen(&self) -> bool {
        self.session.doc.item.loose || self.nothing_selected()
    }

    /// Whole canvases are exported (not pages of the one worked in).
    fn many_ticked(&self) -> bool {
        let several = self.item_choices().len() > 1;
        !self.selecting() && (self.session.doc.item.loose || (several && (self.nothing_selected() || self.ticked_items() != [self.session.doc.item.id])))
    }

    /// Every ticked item exported whole, into a folder: one PDF each, or a
    /// picture of every page.
    fn export_ticked(&mut self, s: ExportSettings) {
        let ticked = self.ticked_items();
        if ticked.is_empty() {
            self.tell(&tr!("export-title"), &tr!("export-no-items"));
            return;
        }
        self.settings.last_export = s.clone();
        self.save_settings_quietly();
        let name = self.session.name().to_string();
        let ext = s.format.extension();
        // (Two items may have the same name.)
        let mut names: Vec<String> = Vec::new();
        let mut jobs: Vec<(usize, usize, Vec<String>)> = Vec::new();
        for (index, id) in self.item_choices() {
            if !ticked.contains(&id) {
                continue;
            }
            let clean: String = self.item_name(index).chars().map(|c| if "/\\:*?\"<>|".contains(c) || c.is_control() { '-' } else { c }).collect();
            let base = format!("{name} - {clean}");
            let mut own = base.clone();
            let mut n = 2;
            while names.contains(&own) {
                own = format!("{base} ({n})");
                n += 1;
            }
            names.push(own.clone());
            let pages = self.session.doc.items().nth(index).map_or(0, |(_, p, _)| p.len());
            let whole = pages == 1 || s.format == ExportFormat::Pdf || (s.format == ExportFormat::Tiff && s.one_file);
            let files = if whole { vec![format!("{own}.{ext}")] } else { (1..=pages).map(|p| format!("{own} - {} {p}.{ext}", tr!("export-page-word"))).collect() };
            jobs.push((index, pages, files));
        }
        let start = std::env::var_os("HOME").map(|h| PathBuf::from(h).join(if s.format == ExportFormat::Pdf { "Documents" } else { "Pictures" }));
        self.pick(crate::dialogs::Pick::Folder, &tr!("export-choose-folder"), start, move |app, dir| {
            let Some(dir) = dir else { return };
            let jobs: Vec<(usize, usize, Vec<PathBuf>)> = jobs.into_iter().map(|(i, n, files)| (i, n, files.into_iter().map(|f| dir.join(f)).collect())).collect();
            let existing = jobs.iter().flat_map(|j| &j.2).filter(|p| p.exists()).count();
            if existing == 0 {
                app.run_item_export(s, jobs);
                return;
            }
            let buttons = [tr!("export-replace"), tr!("button-cancel")];
            app.ask(&tr!("export-title"), &tr!("ask-export-replace", count = existing), &buttons, move |app, answer| {
                if answer == Some(0) {
                    app.run_item_export(s, jobs);
                }
            });
        });
    }

    fn run_item_export(&mut self, s: ExportSettings, jobs: Vec<(usize, usize, Vec<PathBuf>)>) {
        let mut doc = self.session.doc.saved_form().into_owned();
        let title = self.session.name().to_string();
        let proxy = self.dialogs.proxy.clone();
        let (tx, rx) = channel();
        self.right.export.job = Some(rx);
        let when = editor::clock::local_now();
        std::thread::spawn(move || {
            let count: usize = jobs.iter().map(|j| j.2.len()).sum();
            let folder = jobs[0].2[0].parent().map(|p| p.display().to_string()).unwrap_or_default();
            let result = jobs.iter().try_for_each(|(item, pages, paths)| export_item(&mut doc, *item, *pages, paths, &s, &title, &when));
            let _ = tx.send(result.map(|()| tr!("export-done-many", count = count, folder = folder)));
            if let Some(p) = proxy {
                p.wake_up();
            }
        });
        self.redraw();
    }

    /// "Bleed: 3 mm" (as set in the page settings; "none" when zero).
    fn bleed_note(&self) -> String {
        let doc = &self.session.doc;
        let b = doc.bleed;
        let unit = doc.unit();
        let values = [b.top, b.bottom, b.inside, b.outside];
        let text = if values.iter().all(|v| *v == values[0]) {
            if values[0].units() == 0 { tr!("export-bleed-none") } else { format!("{} {}", unit.format(values[0]), unit.name()) }
        } else {
            format!("{} {}", values.iter().map(|v| unit.format(*v)).collect::<Vec<_>>().join(" / "), unit.name())
        };
        tr!("export-bleed", bleed = text)
    }

    /// "2480 × 3508 px" (the first page or the selection; several pages:
    /// the count too), or why it cannot be made.
    fn export_size_note(&self, s: &ExportSettings) -> String {
        let scale = s.ppi / 72.0;
        let items = self.export_items(s);
        let size = match items.first() {
            Some(Item::Page(i)) => {
                let p = &self.session.doc.pages[*i];
                (p.width.to_pt(), p.height.to_pt())
            }
            Some(Item::Objects(_, b)) => (b[2] - b[0], b[3] - b[1]),
            None => return tr!("export-no-pages"),
        };
        let note = match render::export_size(size.0, size.1, scale) {
            Some((w, h)) => tr!("export-pixels", width = w.to_string(), height = h.to_string()),
            None => tr!("export-too-big", most = render::MAX_EXPORT_SIDE.to_string()),
        };
        if items.len() > 1 {
            format!("{note} · {}", tr!("export-pages", count = items.len()))
        } else {
            note
        }
    }

    /// The page indexes to export (pages, not a selection).
    fn export_pages(&self, s: &ExportSettings) -> Vec<usize> {
        let n = self.session.doc.pages.len();
        match s.pages {
            ExportPages::This => vec![self.current_page_index_export()],
            ExportPages::All => (0..n).collect(),
            ExportPages::Range => document::model::parse_page_range(&s.range, n).unwrap_or_default(),
        }
    }

    /// The pictures to make.
    fn export_items(&self, s: &ExportSettings) -> Vec<Item> {
        let doc = &self.session.doc;
        if self.selecting() {
            let objects: Vec<document::model::Object> = self.canvas.tool.selection.ids.iter().filter_map(|id| doc.find_object(*id)).filter(|o| !o.hidden).cloned().collect();
            return match editor::hit::bounds_of_all(objects.iter()) {
                Some(b) => vec![Item::Objects(objects, [b.left.to_pt(), b.top.to_pt(), b.right.to_pt(), b.bottom.to_pt()])],
                None => Vec::new(),
            };
        }
        self.export_pages(s).into_iter().map(Item::Page).collect()
    }

    /// Several pages as TIFF: they can go into one file.
    fn tiff_pages_possible(&self, s: &ExportSettings) -> bool {
        s.format == ExportFormat::Tiff && !self.selecting() && self.export_pages(s).len() > 1
    }

    pub fn export_click(&mut self, id: u32) {
        let mut s = self.export_settings();
        match id {
            SECTION => {
                let folded = &mut self.settings.folded_sections;
                match folded.iter().position(|k| k == FOLD_KEY) {
                    Some(i) => {
                        folded.remove(i);
                    }
                    None => folded.push(FOLD_KEY.into()),
                }
                self.save_settings_quietly();
            }
            MORE => {
                let folded = &mut self.settings.folded_sections;
                match folded.iter().position(|k| k == MORE_OPEN) {
                    Some(i) => {
                        folded.remove(i);
                    }
                    None => folded.push(MORE_OPEN.into()),
                }
                self.save_settings_quietly();
            }
            CUT_PICTURES => {
                s.cut_pictures = !s.cut_pictures;
                self.set_export(s);
            }
            FORMAT => self.open_format_list(),
            ONE_FILE => {
                s.one_file = !s.one_file;
                self.set_export(s);
            }
            SEE_THROUGH => {
                s.see_through = !s.see_through;
                self.set_export(s);
            }
            CROP_MARKS => {
                s.crop_marks = !s.crop_marks;
                self.set_export(s);
            }
            PAGE_INFO => {
                s.page_info = !s.page_info;
                self.set_export(s);
            }
            EXPORT if self.many_ticked() => self.export_ticked(s),
            EXPORT => self.start_export(),
            _ if (ITEMS..ITEMS + MOST_ITEMS as u32).contains(&id) => {
                if let Some((_, item)) = self.item_choices().get((id - ITEMS) as usize).copied() {
                    let mut ticked = self.ticked_items();
                    match ticked.iter().position(|t| *t == item) {
                        Some(i) => {
                            ticked.remove(i);
                        }
                        None => ticked.push(item),
                    }
                    self.right.export.ticked = Some(ticked);
                }
            }
            _ => {}
        }
        self.redraw();
    }

    /// The file type list under its button.
    fn open_format_list(&mut self) {
        let current = self.export_settings().format;
        let selecting = self.selecting();
        let items: Vec<MenuItem> = ExportFormat::ALL
            .iter()
            .enumerate()
            .map(|(i, f)| MenuItem {
                id: MENU_FORMAT + i as u32,
                label: if *f == current { format!("{} ✓", format_name(*f)) } else { format_name(*f) },
                shortcut: String::new(),
                // A selection is exported as a picture.
                enabled: f.is_picture() || !selecting,
                picture: None,
            })
            .collect();
        let rect = self.right_controls().controls.iter().find(|c| matches!(c, Control::Button { id: FORMAT, .. })).map(|c| c.rect());
        let rect = rect.unwrap_or([self.mouse.0, self.mouse.1, self.mouse.0, self.mouse.1]);
        self.pages.menu = Some(Menu::at_button(rect, items, self.window_size()));
    }

    pub fn export_menu_choose(&mut self, id: u32) {
        let Some(&format) = ExportFormat::ALL.get((id - MENU_FORMAT) as usize) else { return };
        let mut s = self.export_settings();
        s.format = format;
        self.set_export(s);
    }

    pub fn export_choose(&mut self, id: u32, i: usize) {
        let mut s = self.export_settings();
        match id {
            PAGES => s.pages = [ExportPages::This, ExportPages::All, ExportPages::Range][i.min(2)],
            PPI_PRESET => s.ppi = PRESETS[i.min(2)],
            PIC_PRESET => s.picture_ppi = if i == 0 { None } else { Some(PICTURE_PRESETS[(i - 1).min(2)]) },
            PIC_PACK => s.picture_packing = [PicturePacking::Fast, PicturePacking::Smaller, PicturePacking::Jpeg][i.min(2)],
            _ => return,
        }
        self.set_export(s);
    }

    pub fn export_commit(&mut self, id: u32, text: &str) {
        let mut s = self.export_settings();
        if id == RANGE {
            s.range = text.trim().to_string();
            self.set_export(s);
            return;
        }
        let t = text.trim().trim_end_matches('%').trim_end_matches("ppi").trim();
        // Empty or "Original" = every picture keeps its pixels.
        if id == PIC_PPI && (t.is_empty() || t.eq_ignore_ascii_case(&tr!("export-original")) || t.eq_ignore_ascii_case("original")) {
            s.picture_ppi = None;
            self.set_export(s);
            return;
        }
        let Some(v) = editor::input::parse_number(t) else { return };
        match id {
            PPI if v > 0.0 => s.ppi = v.clamp(1.0, 10000.0),
            PIC_PPI if v > 0.0 => s.picture_ppi = Some(v.clamp(1.0, 10000.0)),
            QUALITY => s.quality = v.round().clamp(1.0, 100.0) as u8,
            _ => return,
        }
        self.set_export(s);
    }

    pub fn export_scrub_start(&mut self, id: u32) {
        let s = self.export_settings();
        self.right.export.scrub = Some(match id {
            QUALITY => s.quality as f64,
            PIC_PPI => s.picture_ppi.unwrap_or(PICTURE_START),
            _ => s.ppi,
        });
        self.right.export.live = Some(s);
        self.begin_endless_drag();
    }

    /// Label drag: ppi 1 per 4 pixels (Shift 10, Ctrl 0.1), quality 1% (Shift 10).
    pub fn export_scrub(&mut self, id: u32, dx: f64) {
        let Some(start) = self.right.export.scrub else { return };
        let Some(live) = self.right.export.live.as_mut() else { return };
        let steps = (dx / 4.0).round();
        if id == QUALITY {
            let step = if self.canvas.shift { 10.0 } else { 1.0 };
            live.quality = (start + steps * step).round().clamp(1.0, 100.0) as u8;
        } else {
            let step = if self.canvas.shift { 10.0 } else if self.canvas.ctrl { 0.1 } else { 1.0 };
            let v = ((start + steps * step) * 10.0).round().clamp(10.0, 100000.0) / 10.0;
            if id == PIC_PPI {
                live.picture_ppi = Some(v);
            } else {
                live.ppi = v;
            }
        }
        self.redraw();
    }

    pub fn export_scrub_end(&mut self) {
        self.right.export.scrub = None;
        if let Some(live) = self.right.export.live.take() {
            self.set_export(live);
        }
        self.end_endless_drag();
    }

    fn save_settings_quietly(&self) {
        if let Err(e) = self.settings.save() {
            eprintln!("Could not save the settings: {e}");
        }
    }

    /// The Export button: asks where (a file, or a folder for several
    /// pictures), then makes the files in the background.
    fn start_export(&mut self) {
        let s = self.export_settings();
        let items = self.export_items(&s);
        if self.right.export.job.is_some() {
            return;
        }
        if items.is_empty() {
            if s.pages == ExportPages::Range && !self.selecting() {
                self.tell(&tr!("export-title"), &tr!("export-bad-range", count = self.session.doc.pages.len()));
            }
            return;
        }
        // Stored with what is exported (also when nothing was changed).
        self.set_export(s.clone());
        let ext = s.format.extension();
        let name = self.session.name().to_string();
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let one_file = s.format == ExportFormat::Pdf || (self.tiff_pages_possible(&s) && s.one_file);
        let start = home.map(|h| h.join(if s.format == ExportFormat::Pdf { "Documents" } else { "Pictures" }));
        if items.len() > 1 && !one_file {
            self.pick(crate::dialogs::Pick::Folder, &tr!("export-choose-folder"), start, move |app, dir| {
                let Some(dir) = dir else { return };
                let paths: Vec<PathBuf> = items.iter().map(|item| {
                    let n = if let Item::Page(i) = item { i + 1 } else { 1 };
                    dir.join(format!("{name} - {} {n}.{ext}", tr!("export-page-word")))
                }).collect();
                let existing = paths.iter().filter(|p| p.exists()).count();
                if existing > 0 {
                    let buttons = [tr!("export-replace"), tr!("button-cancel")];
                    app.ask(&tr!("export-title"), &tr!("ask-export-replace", count = existing), &buttons, move |app, answer| {
                        if answer == Some(0) {
                            app.run_export(s, items, paths);
                        }
                    });
                } else {
                    app.run_export(s, items, paths);
                }
            });
            return;
        }
        let file = match (&items[0], items.len(), self.session.doc.pages.len()) {
            (Item::Page(i), 1, n) if n > 1 && s.format.is_picture() => format!("{name} - {} {}.{ext}", tr!("export-page-word"), i + 1),
            (Item::Page(_), _, _) => format!("{name}.{ext}"),
            (Item::Objects(objects, _), _, _) => match objects.as_slice() {
                [o] => format!("{}.{ext}", o.name.clone().unwrap_or_else(|| name.clone())),
                _ => format!("{name}.{ext}"),
            },
        };
        self.pick(crate::dialogs::Pick::SavePicture(file, ext.to_string()), &tr!("export-title"), start, move |app, path| {
            let Some(mut path) = path else { return };
            if path.extension().is_none() {
                path.set_extension(ext);
            }
            app.run_export(s, items, vec![path]);
        });
    }

    fn run_export(&mut self, s: ExportSettings, items: Vec<Item>, paths: Vec<PathBuf>) {
        let doc = self.session.doc.clone();
        let see_through = s.see_through && s.format.has_see_through();
        let title = self.session.name().to_string();
        let proxy = self.dialogs.proxy.clone();
        let (tx, rx) = channel();
        self.right.export.job = Some(rx);
        // The page information line: file name, page n of m, date and time.
        let when = editor::clock::local_now();
        std::thread::spawn(move || {
            let result = if s.format == ExportFormat::Pdf {
                let pages: Vec<usize> = items.iter().filter_map(|i| if let Item::Page(p) = i { Some(*p) } else { None }).collect();
                let file = paths[0].file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let info = s.page_info.then(|| pages.iter().map(|p| page_info_line(&file, *p + 1, doc.pages.len(), &when)).collect());
                let options = document::pdf::PrintOptions { crop_marks: s.crop_marks, info, title, page_only: false, paper: None, picture_ppi: s.picture_ppi, picture_packing: (s.picture_packing, s.quality), cut_pictures: s.cut_pictures };
                export_print_pdf(&doc, &pages, &options, &paths[0])
            } else if items.len() > 1 && paths.len() == 1 {
                export_one_tiff(&doc, &items, &paths[0], s.ppi, see_through)
            } else {
                export_all(&doc, &items, &paths, s.format, s.ppi, s.quality, see_through)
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

/// One item exported whole: a PDF, one TIFF, or a picture of every page.
fn export_item(doc: &mut document::model::Document, item: usize, pages: usize, paths: &[PathBuf], s: &ExportSettings, title: &str, when: &str) -> Result<(), String> {
    doc.activate(item);
    let see_through = s.see_through && s.format.has_see_through();
    let all: Vec<usize> = (0..pages).collect();
    let items: Vec<Item> = all.iter().copied().map(Item::Page).collect();
    if s.format == ExportFormat::Pdf {
        let file = paths[0].file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let info = s.page_info.then(|| all.iter().map(|p| page_info_line(&file, p + 1, pages, when)).collect());
        let options = document::pdf::PrintOptions { crop_marks: s.crop_marks, info, title: title.to_string(), page_only: false, paper: None, picture_ppi: s.picture_ppi, picture_packing: (s.picture_packing, s.quality), cut_pictures: s.cut_pictures };
        export_print_pdf(doc, &all, &options, &paths[0])?;
    } else if pages > 1 && paths.len() == 1 {
        export_one_tiff(doc, &items, &paths[0], s.ppi, see_through)?;
    } else {
        export_all(doc, &items, paths, s.format, s.ppi, s.quality, see_through)?;
    }
    Ok(())
}

/// "Poster.pdf   Page 2 of 4   2026-12-08 14:30".
fn page_info_line(file: &str, page: usize, count: usize, when: &str) -> String {
    format!("{file}     {}     {when}", tr!("export-info-page", page = page, count = count))
}

/// The pages as a PDF for print, written safely; the message for the user.
fn export_print_pdf(doc: &document::model::Document, pages: &[usize], options: &document::pdf::PrintOptions, path: &Path) -> Result<String, String> {
    // Next to the file itself: a disk with room for it, and never in memory.
    let spill = document::spill::Spill::new(path.parent().unwrap_or(Path::new("."))).ok();
    write_streamed(path, |out| document::pdf::write_print_pdf(doc, pages, options, out, spill.as_ref()).map_err(|e| e.to_string()))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    drop(spill);
    render::give_back_memory();
    Ok(tr!("export-done-one", file = path.display().to_string()))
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
    let file = tiff.finish().ok_or_else(|| tr!("export-tiff-too-big"))?;
    write_safely(path, &file).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(tr!("export-done-tiff", count = items.len(), file = path.display().to_string()))
}

/// Written to a hidden file first, then renamed over the target (never a
/// half-written picture).
fn write_safely(path: &Path, bytes: &[u8]) -> Result<(), String> {
    write_streamed(path, |out| out.write_all(bytes).map_err(|e| e.to_string()))
}

/// `write_safely` for a file made while it is written.
fn write_streamed(path: &Path, write: impl FnOnce(&mut dyn std::io::Write) -> Result<(), String>) -> Result<(), String> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let temp = dir.join(format!(".{name}.part"));
    let text = |e: std::io::Error| e.to_string();
    let done = std::fs::File::create(&temp).map_err(text).and_then(|file| {
        let mut out = std::io::BufWriter::with_capacity(1 << 20, file);
        write(&mut out)?;
        out.into_inner().map_err(|e| e.to_string())?.sync_all().map_err(text)?;
        std::fs::rename(&temp, path).map_err(text)
    });
    if done.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_item_is_exported_to_its_own_file() {
        use document::units::Length;
        let mut doc = document::model::Document::sample();
        let (c, _) = document::items::new_item(&mut doc);
        c.apply(&mut doc).unwrap();
        doc.activate(1);
        let size = document::model::Size { width: Length::from_mm(100.0), height: Length::from_mm(50.0) };
        Command::SetDocumentPageSize { size }.apply(&mut doc).unwrap();
        doc.activate(0);
        let dir = std::env::temp_dir().join(format!("designapp-items-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let s = ExportSettings { format: ExportFormat::Pdf, ..Default::default() };
        for (item, wide) in [(0, 210.0), (1, 100.0)] {
            let path = dir.join(format!("{item}.pdf"));
            export_item(&mut doc, item, 1, std::slice::from_ref(&path), &s, "T", "now").unwrap();
            let bytes = std::fs::read(&path).unwrap();
            let text = String::from_utf8_lossy(&bytes);
            let at = text.find("/TrimBox").unwrap();
            let numbers: Vec<f64> = text[at + 8..].trim_start_matches([' ', '[']).split([' ', ']']).take(4).filter_map(|n| n.parse().ok()).collect();
            assert!((numbers[2] - numbers[0] - Length::from_mm(wide).to_pt()).abs() < 0.01, "{numbers:?}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn pages_and_selections_are_written_as_picture_files() {
        let doc = document::model::Document::sample();
        let dir = std::env::temp_dir().join(format!("designapp-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for format in ExportFormat::ALL.into_iter().filter(|f| f.is_picture()) {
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
        // A PDF for print of two pages with the information line.
        let path = dir.join("print.pdf");
        let info = Some(vec![page_info_line("print.pdf", 1, 2, "2026-12-08 12:00"), page_info_line("print.pdf", 2, 2, "2026-12-08 12:00")]);
        let options = document::pdf::PrintOptions { crop_marks: true, info, title: "Sample".into(), page_only: false, paper: None, picture_ppi: None, picture_packing: Default::default(), cut_pictures: false };
        let done = export_print_pdf(&doc, &[0, 1], &options, &path).unwrap();
        assert!(done.contains("print.pdf"), "{done}");
        let pdf = std::fs::read(&path).unwrap();
        assert!(pdf.starts_with(b"%PDF-") && pdf.windows(7).any(|w| w == b"TrimBox"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
