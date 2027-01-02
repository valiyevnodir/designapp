//! The Image section of the right panel (Step 15b), right after Fill: for
//! shapes filled with a picture, the mode (Fill / Fit / Crop / Tile), the
//! picture's real pixels per inch (typing a ppi resizes the shape so the
//! picture prints at exactly that; in Tile mode it sets the tile size), the
//! tile size, Replace image… and Remove. Shapes that can hold a picture but
//! have none get an "Add image…" button.

use document::edit::Command;
use document::clear::ClearColor;
use document::model::{Color, ImageMode, Object};
use document::units::Length;
use ui::{tr, ChoiceOption, Control};

use crate::App;

const MODE: u32 = 900;
const PPI: u32 = 901;
const TILE: u32 = 902;
const REPLACE: u32 = 903;
const REMOVE: u32 = 904;
const ADD: u32 = 905;
/// The see-through background (Step 22): on, its colour, how close.
const CLEAR: u32 = 906;
pub const CLEAR_SWATCH: u32 = 907;
const CLEAR_HEX: u32 = 908;
const CLEAR_NEAR: u32 = 909;
const CLEAR_ALL: u32 = 910;

pub fn is_image_id(id: u32) -> bool {
    (900..950).contains(&id)
}

const ROW: f64 = 32.0;
const FIELD_H: f64 = 26.0;
const MODES: [ImageMode; 4] = [ImageMode::Fill, ImageMode::Fit, ImageMode::Crop, ImageMode::Tile];

/// The panel shows how close a colour must be to count as background (100 % =
/// only exactly this colour; owner, 27 Dec); files hold how far away it may be.
fn closeness(near: u8) -> u8 {
    100 - near.min(100)
}

/// One value shared by all, or "Mixed".
fn same<T: PartialEq + Copy>(values: impl Iterator<Item = T>) -> Option<Option<T>> {
    let mut out = None;
    for v in values {
        match out {
            None => out = Some(Some(v)),
            Some(Some(o)) if o != v => return Some(None),
            _ => {}
        }
    }
    out
}

fn format_ppi(v: f64) -> String {
    let r = (v * 10.0).round() / 10.0;
    if (r - r.round()).abs() < 1e-9 { format!("{}", r as i64) } else { format!("{r:.1}") }
}

impl App {
    /// The selected shapes that can hold a picture.
    fn picture_shapes(&self) -> Vec<&Object> {
        let doc = &self.session.doc;
        self.canvas.tool.selection.ids.iter().filter_map(|id| doc.find_object(*id)).filter(|o| editor::images::can_hold_picture(o)).collect()
    }

    /// The selected shapes that have a picture.
    fn pictured(&self) -> Vec<&Object> {
        self.picture_shapes().into_iter().filter(|o| editor::images::image_fill(o).is_some()).collect()
    }

    pub fn image_controls(&self, c: &mut Vec<Control>, mut y: f64, left: f64, right: f64) -> f64 {
        let shapes = self.picture_shapes();
        if shapes.is_empty() {
            return y;
        }
        let doc = &self.session.doc;
        let row = |y: f64| [left, y + (ROW - FIELD_H) / 2.0, right, y + (ROW + FIELD_H) / 2.0];
        let pictured = self.pictured();
        if pictured.is_empty() {
            let r = row(y);
            c.push(Control::Button { id: ADD, rect: r, text: tr!("image-add") });
            return y + ROW;
        }
        // Mode.
        let r = row(y);
        c.push(Control::Note { rect: [left, y, left + 60.0, y + ROW], text: tr!("image-heading"), dim: true });
        let options = [tr!("image-fill"), tr!("image-fit"), tr!("image-crop"), tr!("image-tile")]
            .into_iter()
            .map(|t| ChoiceOption { icon: None, text: Some(t), tip: String::new() })
            .collect();
        let mode = same(pictured.iter().filter_map(|o| editor::images::image_fill(o).map(|f| f.mode))).flatten();
        c.push(Control::Choice { id: MODE, rect: [left + 64.0, r[1], right, r[3]], options, selected: mode.and_then(|m| MODES.iter().position(|x| *x == m)) });
        y += ROW;
        // The real pixels per inch, and the size in pixels (or the tile size).
        let r = row(y);
        let ppis: Vec<f64> = pictured.iter().filter_map(|o| editor::images::effective_ppi(doc, o)).collect();
        let ppi = match same(ppis.iter().map(|v| (v * 10.0).round() as i64)) {
            Some(Some(_)) => format_ppi(ppis[0]),
            _ => tr!("mixed"),
        };
        let half = (r[2] - r[0] - 8.0) / 2.0;
        c.push(Control::Field { id: PPI, rect: [r[0] + 30.0, r[1], r[0] + half, r[3]], text: ppi, label: Some((tr!("image-ppi"), [r[0], r[1], r[0] + 28.0, r[3]])), scrub: true });
        let x1 = r[0] + half + 8.0;
        if mode == Some(ImageMode::Tile) {
            let unit = self.session.doc.unit();
            let widths: Vec<Length> = pictured
                .iter()
                .filter_map(|o| editor::images::picture_rect(doc, o).map(|p| Length::from_pt(p[2] - p[0])))
                .collect();
            let text = match same(widths.iter().copied()) {
                Some(Some(w)) => unit.format(w),
                _ => tr!("mixed"),
            };
            c.push(Control::Field { id: TILE, rect: [x1 + 34.0, r[1], r[2], r[3]], text, label: Some((tr!("image-tile-size"), [x1, r[1], x1 + 32.0, r[3]])), scrub: true });
        } else {
            let sizes = same(pictured.iter().filter_map(|o| editor::images::pixel_size(doc, o)));
            if let Some(Some((w, h))) = sizes {
                c.push(Control::Note { rect: [x1, y, r[2], y + ROW], text: tr!("image-pixels", w = w as f64, h = h as f64), dim: true });
            }
        }
        y += ROW;
        // The background made see-through: its colour and how close to it.
        let clears: Vec<Option<ClearColor>> = pictured.iter().filter_map(|o| editor::images::image_fill(o).map(|f| f.clear)).collect();
        let on = clears.iter().all(|c| c.is_some());
        c.push(Control::Toggle { id: CLEAR, rect: row(y), label: tr!("image-clear"), on });
        y += ROW;
        if on {
            let color = same(clears.iter().flatten().map(|c| c.color)).flatten();
            let near = same(clears.iter().flatten().map(|c| c.near)).flatten();
            let r = row(y);
            let sx = r[0] + 104.0;
            c.push(Control::Note { rect: [left, y, sx, y + ROW], text: tr!("image-clear-color"), dim: true });
            c.push(Control::Swatch { id: CLEAR_SWATCH, rect: [sx, r[1], sx + FIELD_H, r[3]], color: color.map(|c| [c.r, c.g, c.b]), mixed: color.is_none() });
            c.push(Control::Field { id: CLEAR_HEX, rect: [sx + FIELD_H + 6.0, r[1], r[2], r[3]], text: color.map_or_else(|| tr!("mixed"), |c| ui::hex_text([c.r, c.g, c.b])), label: None, scrub: false });
            y += ROW;
            let r = row(y);
            let text = near.map_or_else(|| tr!("mixed"), |n| tr!("image-clear-near", percent = closeness(n) as u32));
            c.push(Control::Note { rect: [left, y, left + 128.0, y + ROW], text, dim: true });
            c.push(Control::Slider { id: CLEAR_NEAR, rect: [left + 134.0, r[1], right - 6.0, r[3]], min: 0.0, max: 100.0, value: near.map(|n| closeness(n) as f64) });
            y += ROW;
            let all = clears.iter().flatten().all(|c| c.everywhere);
            c.push(Control::Toggle { id: CLEAR_ALL, rect: row(y), label: tr!("image-clear-all"), on: all });
            y += ROW;
        }
        // Replace / Remove.
        let r = row(y);
        c.push(Control::Button { id: REPLACE, rect: [r[0], r[1], r[0] + half, r[3]], text: tr!("image-replace") });
        c.push(Control::Button { id: REMOVE, rect: [x1, r[1], r[2], r[3]], text: tr!("image-remove") });
        y + ROW
    }

    /// Changed copies of objects, as one undo step (`live`: replacing the
    /// previous step of the same drag).
    fn apply_objects(&mut self, objects: Vec<Object>, live: bool) {
        let session = &mut self.session;
        if live && self.right.live_step {
            let _ = session.history.take_back(&mut session.doc);
            self.right.live_step = false;
        }
        if objects.is_empty() {
            return;
        }
        let command = Command::Batch(objects.into_iter().map(|object| Command::Replace { object }).collect());
        if session.history.execute(&mut session.doc, command).is_ok() {
            if live {
                self.right.live_step = true;
            }
            self.changed();
        }
        self.update_overlay();
    }

    fn each_pictured(&self, f: impl Fn(&document::model::Document, &Object) -> Option<Object>) -> Vec<Object> {
        let doc = &self.session.doc;
        self.pictured().into_iter().filter_map(|o| f(doc, o)).filter(|n| doc.find_object(n.id) != Some(n)).collect()
    }

    fn set_ppi(&mut self, ppi: f64, live: bool) {
        let reference = self.canvas.tool.reference;
        let objects = self.each_pictured(|doc, o| editor::images::with_ppi(doc, o, ppi, reference));
        self.apply_objects(objects, live);
    }

    /// Changes the see-through background of the selected photos that have one.
    fn change_clear(&mut self, change: impl Fn(&mut ClearColor), live: bool) {
        // (A drag: from the objects as they were before it.)
        if live && self.right.live_step {
            let session = &mut self.session;
            let _ = session.history.take_back(&mut session.doc);
            self.right.live_step = false;
        }
        let objects = self.each_pictured(|_, o| {
            let mut clear = editor::images::image_fill(o)?.clear?;
            change(&mut clear);
            editor::images::with_clear(o, Some(clear))
        });
        self.apply_objects(objects, live);
        self.redraw();
    }

    /// The picker's colour (`live`: while it is dragged).
    pub fn image_color(&mut self, [r, g, b]: [u8; 3], live: bool) {
        self.change_clear(|c| c.color = Color { r, g, b }, live);
    }

    pub fn image_slide(&mut self, v: f64) {
        self.change_clear(|c| c.near = closeness(v.round().clamp(0.0, 100.0) as u8), true);
    }

    fn set_tile(&mut self, width: Length, live: bool) {
        let objects = self.each_pictured(|_, o| {
            let mut n = o.clone();
            let style = match &mut n.kind {
                document::model::ObjectKind::Rect(r) | document::model::ObjectKind::Ellipse(r) => &mut r.style,
                document::model::ObjectKind::Frame(f) => &mut f.style,
                _ => return None,
            };
            style.image.as_mut()?.tile_width = Some(width.max(Length::from_mm(0.1)));
            Some(n)
        });
        self.apply_objects(objects, live);
    }

    pub fn image_commit(&mut self, id: u32, text: &str) {
        match id {
            CLEAR_HEX => {
                if let Some(c) = editor::input::parse_hex_color(text) {
                    self.image_color([c.r, c.g, c.b], false);
                }
            }
            PPI => {
                let t = text.trim().trim_end_matches("ppi").trim_end_matches("dpi").trim();
                if let Some(v) = editor::input::parse_number(t).filter(|v| *v > 0.0) {
                    self.set_ppi(v, false);
                }
            }
            TILE => {
                if let Ok(w) = editor::input::parse_length_at(text, self.session.doc.unit(), self.session.doc.density()) {
                    self.set_tile(w, false);
                }
            }
            _ => {}
        }
    }

    pub fn image_scrub_start(&mut self, id: u32) {
        self.right.live_step = false;
        let doc = &self.session.doc;
        let first = self.pictured().first().copied().cloned();
        self.right.image_scrub = first.and_then(|o| match id {
            PPI => editor::images::effective_ppi(doc, &o),
            TILE => editor::images::picture_rect(doc, &o).map(|p| p[2] - p[0]),
            _ => None,
        });
        self.begin_endless_drag();
    }

    /// A label drag: ppi 1 per 4 pixels (Shift 10, Ctrl 0.1); the tile size
    /// by the unit's steps.
    pub fn image_scrub(&mut self, id: u32, dx: f64) {
        let Some(start) = self.right.image_scrub else { return };
        let steps = (dx / 4.0).round();
        match id {
            PPI => {
                let step = if self.canvas.shift { 10.0 } else if self.canvas.ctrl { 0.1 } else { 1.0 };
                self.set_ppi((start + steps * step).max(1.0), true);
            }
            TILE => {
                let (fine, normal, big) = self.session.doc.unit().nudges();
                let step = if self.canvas.shift { big } else if self.canvas.ctrl { fine } else { normal };
                let w = Length::from_pt(start) + Length::from_units(step.units() * steps as i64);
                self.set_tile(w, true);
            }
            _ => {}
        }
    }

    pub fn image_choose(&mut self, id: u32, i: usize) {
        if id != MODE {
            return;
        }
        let Some(mode) = MODES.get(i).copied() else { return };
        let objects = self.each_pictured(|doc, o| editor::images::with_mode(doc, o, mode));
        self.apply_objects(objects, false);
    }

    pub fn image_click(&mut self, id: u32) {
        match id {
            CLEAR_ALL => {
                let all = self.pictured().iter().filter_map(|o| editor::images::image_fill(o)?.clear).all(|c| c.everywhere);
                self.change_clear(|c| c.everywhere = !all, false);
            }
            CLEAR => {
                let on = self.pictured().iter().all(|o| editor::images::image_fill(o).is_some_and(|f| f.clear.is_some()));
                let objects = self.each_pictured(|doc, o| {
                    let fill = editor::images::image_fill(o)?;
                    // Its colour: what most of the photo's edge has.
                    let clear = match fill.clear {
                        _ if on => None,
                        Some(c) => Some(c),
                        None => {
                            let color = document::wrap::edge_color(&fill.image, doc.image_data.get(&fill.image)?).unwrap_or(Color { r: 255, g: 255, b: 255 });
                            Some(ClearColor { color, near: document::clear::NEAR, everywhere: false })
                        }
                    };
                    editor::images::with_clear(o, clear)
                });
                self.apply_objects(objects, false);
            }
            REMOVE => {
                let objects = self.each_pictured(|_, o| editor::images::without_picture(o));
                self.apply_objects(objects, false);
            }
            REPLACE | ADD => {
                let start = std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join("Pictures"));
                self.pick(crate::dialogs::Pick::Image, &tr!("file-place-image"), start, |app, path| {
                    if let Some(path) = path {
                        app.fill_with_picture_file(&path);
                    }
                });
            }
            _ => {}
        }
    }

    /// The selected shapes get the picture in this file (their own settings
    /// kept; shapes without a picture get it as Fill), as one undo step.
    pub fn fill_with_picture_file(&mut self, path: &std::path::Path) {
        self.read_picture(path, |app, imported, name| {
            app.session.doc.remember_import(&imported, name.as_deref());
            let key = app.session.doc.add_image(imported.data);
            let doc = &app.session.doc;
            let objects: Vec<Object> = app.picture_shapes().into_iter().filter_map(|o| editor::images::with_picture(doc, o, &key)).collect();
            app.apply_objects(objects, false);
        });
    }
}
