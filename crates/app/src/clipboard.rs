//! Copy, cut and paste on the system clipboard (Step 13e-1), on Wayland
//! through wl-clipboard-rs (several formats offered at once).
//!
//! - Objects go out as our own data (everything kept), SVG (vectors for
//!   other programs), a PNG picture (see-through around the objects), and,
//!   when there is text among them, plain text and formatted text (HTML).
//! - Selected text while typing goes out as our styled text, plain text and
//!   formatted text.
//! - Paste: our objects at their place (a repeated paste after a move repeats
//!   the move, like Ctrl+D); while typing our styled text or plain text from
//!   others; otherwise text becomes a new text frame in the middle of the view.
//! - Step 15c: pictures from other programs and picture files copied in the
//!   file manager are placed (one selected shape: a single picture fills it);
//!   one copied shape with a picture goes out at the picture's own resolution.

use crate::App;
use document::edit::{Command, Parent};
use document::model::{Id, Object, ObjectKind};
use document::text::{CharStyle, ParagraphStyle, Story, TextFrame, TextSizing};
use document::units::Length;
use editor::clipboard as clip;
use editor::text_edit::TEXT_MIME;
use std::collections::HashSet;
use std::io::Read;
use wl_clipboard_rs::{copy, paste};

/// The last paste: the pasted objects, how far from the original they went,
/// the step between pastes, and how far they were moved afterwards.
pub struct PasteMemory {
    pub ids: Vec<Id>,
    applied: (Length, Length),
    last_step: (Length, Length),
    pub moved: (Length, Length),
}

/// The picture of copied objects: pixels per point (300 per inch), at most
/// this many pixels on the long side. One picture alone goes out at its own
/// resolution instead, up to `OWN_PICTURE_MAX` pixels.
const PICTURE_SCALE: f64 = 300.0 / 72.0;
const PICTURE_MAX: f64 = 4000.0;
const OWN_PICTURE_MAX: f64 = 8000.0;

/// A list of files (copied in a file manager).
const URI_LIST: &str = "text/uri-list";
/// Pictures from other programs we can read, the best first.
const PICTURE_TYPES: [&str; 5] = ["image/png", "image/jpeg", "image/webp", "image/tiff", "image/gif"];

/// Puts these formats on the clipboard at once. `None` as the type = plain
/// text under all the usual plain text names.
fn put(items: Vec<(Option<&str>, Vec<u8>)>) -> Result<(), String> {
    let sources = items
        .into_iter()
        .map(|(mime, bytes)| copy::MimeSource {
            source: copy::Source::Bytes(bytes.into_boxed_slice()),
            mime_type: mime.map_or(copy::MimeType::Text, |m| copy::MimeType::Specific(m.to_string())),
        })
        .collect();
    copy::Options::new().copy_multi(sources).map_err(|e| e.to_string())
}

/// The formats on the clipboard now.
fn offered() -> HashSet<String> {
    paste::get_mime_types(paste::ClipboardType::Regular, paste::Seat::Unspecified).unwrap_or_default()
}

/// One format's contents (`None` = plain text).
fn read(mime: Option<&str>) -> Option<Vec<u8>> {
    let kind = mime.map_or(paste::MimeType::Text, paste::MimeType::Specific);
    let (mut pipe, _) = paste::get_contents(paste::ClipboardType::Regular, paste::Seat::Unspecified, kind).ok()?;
    let mut bytes = Vec::new();
    pipe.read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// Writes a copied picture as a file for the clipboard: in its own new
/// folder under ~/.cache/designapp/clipboard (earlier copies' folders are
/// removed: only the latest copy is on the clipboard).
fn picture_file(name: &str, png: &[u8]) -> Option<std::path::PathBuf> {
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".cache")))?;
    let root = cache.join("designapp").join("clipboard");
    if let Ok(entries) = std::fs::read_dir(&root) {
        for e in entries.flatten() {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let dir = root.join(stamp.to_string());
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(name);
    std::fs::write(&path, png).ok()?;
    Some(path)
}

/// RGBA pixels as a PNG file, marked with its pixels per inch.
fn png_of(width: u32, height: u32, pixels: &[u8], ppi: f64) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        // Programs that care show it at its real size.
        let per_metre = (ppi / 0.0254).round() as u32;
        encoder.set_pixel_dims(Some(png::PixelDimensions { xppu: per_metre, yppu: per_metre, unit: png::Unit::Meter }));
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(pixels).ok()?;
    }
    Some(out)
}

impl App {
    /// Ctrl+C: the selected text (while typing) or the selected objects.
    /// False if there was nothing to copy.
    pub fn copy_selection(&mut self) -> bool {
        let items = if let Some(edit) = &self.typing.edit {
            let Some((plain, json)) = edit.copy(&self.session.doc) else { return false };
            let html = serde_json::from_str::<Story>(&json).map(|s| clip::story_html(&s)).unwrap_or_default();
            vec![(Some(TEXT_MIME), json.into_bytes()), (Some(clip::HTML_MIME), html.into_bytes()), (None, plain.into_bytes())]
        } else {
            let doc = &self.session.doc;
            let ids = &self.canvas.tool.selection.ids;
            let Some((json, svg)) = clip::copy(doc, ids) else { return false };
            let mut items = vec![(Some(clip::MIME), json.into_bytes()), (Some(clip::SVG_MIME), svg.into_bytes())];
            // A picture of the objects, see-through around them.
            let objects: Vec<Object> = ids.iter().filter_map(|id| doc.find_object(*id).cloned()).collect();
            if let Some(b) = editor::hit::bounds_of_all(objects.iter()) {
                let box_pt = [b.left.to_pt(), b.top.to_pt(), b.right.to_pt(), b.bottom.to_pt()];
                let long = (box_pt[2] - box_pt[0]).max(box_pt[3] - box_pt[1]).max(0.001);
                // One shape with a picture: what is seen (cropped), at the
                // picture's own resolution.
                let own = match objects.as_slice() {
                    [o] => editor::images::effective_ppi(doc, o).map(|ppi| ppi / 72.0),
                    _ => None,
                };
                let scale = match own {
                    Some(s) => s.min(OWN_PICTURE_MAX / long),
                    None => PICTURE_SCALE.min(PICTURE_MAX / long),
                };
                let (w, h, pixels) = render::render_objects(doc, &objects, box_pt, scale);
                if let Some(png) = png_of(w, h, &pixels, scale * 72.0) {
                    // Also as a file, so file managers paste it at once
                    // (with only picture data they ask for a file name).
                    let name = match objects.as_slice() {
                        [o] => o.name.as_deref(),
                        _ => None,
                    };
                    let fallback = if objects.len() == 1 && editor::images::image_fill(&objects[0]).is_some() { ui::tr!("copied-picture-name") } else { ui::tr!("copied-objects-name") };
                    if let Some(path) = picture_file(&editor::images::picture_file_name(name, &fallback), &png) {
                        let uri = editor::images::file_uri(&path);
                        items.push((Some(URI_LIST), format!("{uri}\r\n").into_bytes()));
                        items.push((Some("x-special/gnome-copied-files"), format!("copy\n{uri}").into_bytes()));
                    }
                    items.push((Some("image/png"), png));
                }
            }
            // Their text, plain and formatted.
            if let Some((plain, html)) = clip::objects_text(doc, ids) {
                items.push((Some(clip::HTML_MIME), html.into_bytes()));
                items.push((None, plain.into_bytes()));
            }
            items
        };
        match put(items) {
            Ok(()) => {
                // Something new on the clipboard: pasting starts at the original place again.
                self.canvas.paste_memory = None;
                true
            }
            Err(e) => {
                eprintln!("Could not copy: {e}");
                false
            }
        }
    }

    /// Ctrl+X: copy, then delete what was copied (one undo step).
    pub fn cut_selection(&mut self) {
        if !self.copy_selection() {
            return;
        }
        if self.typing.edit.is_some() {
            self.text_backspace();
        } else {
            self.delete_selection();
        }
    }

    /// Ctrl+V.
    pub fn paste_clipboard(&mut self) {
        let types = offered();
        if self.typing.edit.is_some() {
            let session = &mut self.session;
            let Some(edit) = self.typing.edit.as_mut() else { return };
            let (doc, history) = (&mut session.doc, &mut session.history);
            let done = if types.contains(TEXT_MIME) {
                read(Some(TEXT_MIME)).and_then(|b| String::from_utf8(b).ok()).is_some_and(|json| edit.paste_story(doc, history, &json))
            } else {
                read(None).and_then(|b| String::from_utf8(b).ok()).is_some_and(|text| edit.paste_text(doc, history, &text))
            };
            if done {
                self.changed();
            }
            self.wake_caret();
            self.update_overlay();
            return;
        }
        if types.contains(clip::MIME) {
            if let Some(json) = read(Some(clip::MIME)).and_then(|b| String::from_utf8(b).ok()) {
                self.paste_objects(&json);
            }
            return;
        }
        // Pictures (Step 15c): with exactly one shape selected that can hold
        // a picture, a single pasted picture fills it; otherwise new pictures
        // in the middle of the view.
        let fill = match self.canvas.tool.selection.ids.as_slice() {
            [id] => self.session.doc.find_object(*id).filter(|o| editor::images::can_hold_picture(o)).map(|o| o.id),
            _ => None,
        };
        // Files copied in the file manager: picture files are placed, our
        // PDFs open in new windows (other files: their names as text below).
        if types.contains(URI_LIST) {
            let paths: Vec<_> = read(Some(URI_LIST))
                .and_then(|b| String::from_utf8(b).ok())
                .map(|t| t.lines().filter(|l| !l.starts_with('#')).filter_map(editor::images::file_uri_path).collect())
                .unwrap_or_default();
            if !paths.is_empty() && self.receive_files(paths, crate::images::Arrival { at: None, fill }) {
                return;
            }
        }
        // A picture copied in another program.
        if let Some(mime) = PICTURE_TYPES.iter().find(|m| types.contains(**m)) {
            match read(Some(mime)).ok_or_else(|| "empty".to_string()).and_then(|b| document::image::import(&b)) {
                Ok(imported) => self.receive_pictures(vec![(imported, None)], crate::images::Arrival { at: None, fill }),
                Err(e) => self.tell(&ui::tr!("ask-could-not-place"), &e),
            }
            return;
        }
        // Text from inside the app (with its styles) or from others (plain):
        // a new text frame in the middle of the view.
        let story = if types.contains(TEXT_MIME) {
            read(Some(TEXT_MIME)).and_then(|b| serde_json::from_slice::<Story>(&b).ok()).filter(Story::is_valid)
        } else {
            read(None).and_then(|b| String::from_utf8(b).ok()).map(|t| {
                let clean = t.replace("\r\n", "\n").replace('\r', "\n");
                let clean: String = clean.chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).collect();
                Story::plain(clean.trim_end_matches('\n'), CharStyle::standard(), ParagraphStyle::standard())
            })
        };
        if let Some(story) = story.filter(|s| !s.text.is_empty()) {
            self.paste_text_frame(story);
        }
    }

    /// The part of the current page in view (page positions).
    pub fn visible_area(&self) -> Option<editor::hit::Bounds> {
        let a = self.page_point(0.0, 0.0)?;
        let b = self.page_point(self.viewport.width, self.viewport.height)?;
        Some(editor::hit::Bounds::from_corners((Length::from_pt(a.0), Length::from_pt(a.1)), (Length::from_pt(b.0), Length::from_pt(b.1))))
    }

    fn paste_objects(&mut self, json: &str) {
        self.page_in_view();
        let page = self.viewport.page;
        let visible = self.visible_area();
        // If the last pasted objects were moved, this paste repeats the move
        // (like Ctrl+D); a paste right after a paste keeps the last step.
        let zero = (Length::default(), Length::default());
        let (offset, step) = match &self.canvas.paste_memory {
            Some(p) => {
                let step = if p.moved != zero { p.moved } else { p.last_step };
                ((p.applied.0 + step.0, p.applied.1 + step.1), step)
            }
            None => (zero, zero),
        };
        let session = &mut self.session;
        let pasted = clip::paste(&mut session.doc, page, json, visible, offset)
            .and_then(|(command, ids)| session.history.execute(&mut session.doc, command).ok().map(|()| ids));
        if let Some(ids) = pasted {
            self.canvas.paste_memory = Some(PasteMemory { ids: ids.clone(), applied: offset, last_step: step, moved: zero });
            self.canvas.tool.clear();
            self.canvas.tool.selection.ids = ids;
            self.changed();
            self.update_overlay();
        }
    }

    /// Pasted text as a new auto-width text frame in the middle of the view.
    fn paste_text_frame(&mut self, story: Story) {
        self.page_in_view();
        let page = self.viewport.page;
        let Some(page_id) = self.session.doc.pages.get(page).map(|p| p.id) else { return };
        let mut frame = TextFrame { turn: Default::default(),
            x: Length::default(),
            y: Length::default(),
            width: Length::default(),
            height: Length::default(),
            sizing: TextSizing::AutoWidth,
            valign: Default::default(),
            trim: Default::default(),
            story,
        };
        // Lay it out once to know its size, then center it in the view.
        let laid = document::text::layout(&self.session.doc, &frame);
        let (w, h) = (Length::from_pt(laid.width as f64), Length::from_pt(laid.height as f64));
        if let Some(v) = self.visible_area() {
            let half = |lo: Length, hi: Length, size: Length| Length::from_units((lo.units() + hi.units() - size.units()) / 2);
            let step = self.session.doc.display_unit.nudges().1;
            let round = |l: Length| Length::from_units((l.units() as f64 / step.units() as f64).round() as i64 * step.units());
            frame.x = round(half(v.left, v.right, w));
            frame.y = round(half(v.top, v.bottom, h));
        }
        let id = self.session.doc.new_id();
        let index = self.session.doc.pages[page].objects.len();
        let object = Object::new(id, ObjectKind::Text(frame));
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

impl App {
    /// The text field being typed in now, whichever it is.
    fn active_field(&mut self) -> Option<&mut ui::TextField> {
        if self.main_menu.as_ref().is_some_and(|m| m.mode != ui::MenuMode::Bar) {
            return self.main_menu.as_mut().map(|m| &mut m.search);
        }
        if self.doc_rename.is_some() {
            return self.doc_rename.as_mut();
        }
        if self.guide_box_open() {
            return self.guide_box_field();
        }
        if self.right.font_list.is_some() {
            return self.right.font_list.as_mut().map(|l| &mut l.search);
        }
        if self.right.state.editing.is_some() {
            return self.right.state.editing.as_mut().map(|(_, f)| f);
        }
        if self.right.state.picker.as_ref().is_some_and(|p| p.hex_focus) {
            return self.right.state.picker.as_mut().map(|p| &mut p.hex);
        }
        self.layer_rename_field()
    }

    /// Ctrl+C / Ctrl+X / Ctrl+V inside one of our text fields (names,
    /// numbers, searches): plain text on the system clipboard. True if used.
    pub fn field_clipboard(&mut self, letter: Option<char>) -> bool {
        if !self.canvas.ctrl || self.canvas.shift || !matches!(letter, Some('c' | 'x' | 'v')) {
            return false;
        }
        let Some(field) = self.active_field() else { return false };
        match letter {
            Some('v') => {
                if let Some(text) = read(None).and_then(|b| String::from_utf8(b).ok()) {
                    // One line only: a field holds no line breaks.
                    let line = text.lines().next().unwrap_or("").to_string();
                    field.insert(&line);
                }
            }
            _ => {
                let (a, b) = field.selection();
                if a < b {
                    let piece = field.text[a..b].to_string();
                    if letter == Some('x') {
                        field.insert("");
                    }
                    if let Err(e) = put(vec![(None, piece.into_bytes())]) {
                        eprintln!("Could not copy: {e}");
                    }
                }
            }
        }
        self.redraw();
        true
    }
}
