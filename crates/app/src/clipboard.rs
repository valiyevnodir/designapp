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
use document::text::{Story, TextFrame, TextSizing};
use document::units::Length;
use editor::clipboard as clip;
use editor::text_edit::TEXT_MIME;
use std::collections::HashSet;
use std::io::Read;
use wl_clipboard_rs::{copy, paste};

/// The last paste: the pasted objects, how far from the original they went,
/// the step between pastes, and how far they were moved afterwards.
pub struct PasteMemory {
    pub page: Option<Id>,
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

/// How many earlier copied picture files are kept in the cache.
const KEEP_COPIES: usize = 5;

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
/// folder under ~/.cache/designapp/clipboard (only the latest
/// `KEEP_COPIES` copies' folders are kept).
fn picture_file(name: &str, bytes: &[u8]) -> Option<std::path::PathBuf> {
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".cache")))?;
    let root = cache.join("designapp").join("clipboard");
    // Earlier copies' folders go, but the latest few stay: a file manager
    // or Klipper may still paste one of them a moment later.
    if let Ok(entries) = std::fs::read_dir(&root) {
        let mut folders: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        folders.sort();
        let old = folders.len().saturating_sub(KEEP_COPIES);
        for f in &folders[..old] {
            let _ = std::fs::remove_dir_all(f);
        }
    }
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let dir = root.join(stamp.to_string());
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(name);
    std::fs::write(&path, bytes).ok()?;
    Some(path)
}

/// RGBA pixels as a PNG file, marked with its pixels per inch.
fn png_of(width: u32, height: u32, pixels: &[u8], ppi: f64) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        // Big copies must be quick (the file managers wait for them).
        encoder.set_compression(png::Compression::Fast);
        // Programs that care show it at its real size.
        let per_metre = (ppi / 0.0254).round() as u32;
        encoder.set_pixel_dims(Some(png::PixelDimensions { xppu: per_metre, yppu: per_metre, unit: png::Unit::Meter }));
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(pixels).ok()?;
    }
    Some(out)
}

/// Counts copies, so a slow picture never replaces a newer copy.
static COPY_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Puts `base` plus these picture formats on the clipboard, unless a newer
/// copy was made meanwhile.
fn offer(generation: u64, base: &[(Option<&'static str>, Vec<u8>)], extra: Vec<(Option<&'static str>, Vec<u8>)>) {
    if COPY_GENERATION.load(std::sync::atomic::Ordering::SeqCst) != generation {
        return;
    }
    let mut all = base.to_vec();
    all.extend(extra);
    if let Err(e) = put(all) {
        eprintln!("Could not copy the picture: {e}");
    }
}

/// The clipboard entries naming a file (file managers paste it at once;
/// with only picture data they ask for a file name).
fn file_items(name: &str, bytes: &[u8]) -> Vec<(Option<&'static str>, Vec<u8>)> {
    let Some(path) = picture_file(name, bytes) else { return Vec::new() };
    let uri = editor::images::file_uri(&path);
    vec![
        (Some(URI_LIST), format!("{uri}\r\n").into_bytes()),
        (Some("x-special/gnome-copied-files"), format!("copy\n{uri}").into_bytes()),
    ]
}

/// Makes the picture formats of copied objects in steps and offers them as
/// soon as they are ready (runs in a background thread): a PNG of what is
/// seen (see-through around them) and a file for file managers. One shape
/// with a picture: the file is what is seen in the picture's own kind and
/// quality (Step 15e-2): the whole picture = its original file / the JPEG
/// as it is / ...; a cropped one = the part seen, cut from the stored pixels
/// (TIFF stays TIFF, WebP stays WebP, others PNG); turned, round or tiled =
/// the drawing. The file comes FIRST (a whole JPEG takes milliseconds), the
/// PNG of what is seen (seconds for a big photo) after it.
fn offer_pictures(generation: u64, base: Vec<(Option<&'static str>, Vec<u8>)>, doc: &document::model::Document, objects: &[Object], names: &(String, String)) {
    let timing = std::env::var_os("DESIGNAPP_COPY_TIMING").is_some();
    let started = std::time::Instant::now();
    let Some(b) = editor::hit::bounds_of_all(objects.iter()) else { return };
    let name = match objects {
        [o] => o.name.as_deref(),
        _ => None,
    };
    let single = match objects {
        [o] => editor::images::image_fill(o).map(|fill| (o, fill)),
        _ => None,
    };
    let fallback = if single.is_some() { &names.0 } else { &names.1 };
    // Step 1: the picture's own file, when it can be made without drawing.
    let mut file = Vec::new();
    if let Some((o, fill)) = single {
        let ppi = editor::images::effective_ppi(doc, o).unwrap_or(300.0);
        if let Some(editor::images::CopyView::Part(part)) = editor::images::copy_view(doc, o) {
            if let Some((bytes, ext)) = document::picture_file::part_file(doc, &fill.image, part, ppi) {
                file = file_items(&editor::images::picture_file_name(name, fallback, &ext), &bytes);
                if timing {
                    eprintln!("copy: {} file ({} bytes) after {:?}", ext, bytes.len(), started.elapsed());
                }
                offer(generation, &base, file.clone());
            }
        }
    }
    // Step 2: what is seen, drawn.
    let box_pt = [b.left.to_pt(), b.top.to_pt(), b.right.to_pt(), b.bottom.to_pt()];
    let long = (box_pt[2] - box_pt[0]).max(box_pt[3] - box_pt[1]).max(0.001);
    let scale = match single {
        Some((o, _)) => editor::images::effective_ppi(doc, o).map_or(PICTURE_SCALE, |ppi| ppi / 72.0).min(OWN_PICTURE_MAX / long),
        None => PICTURE_SCALE.min(PICTURE_MAX / long),
    };
    if COPY_GENERATION.load(std::sync::atomic::Ordering::SeqCst) != generation {
        return;
    }
    let (w, h, pixels) = render::render_objects(doc, objects, box_pt, scale);
    let Some(png) = png_of(w, h, &pixels, scale * 72.0) else { return };
    if timing {
        eprintln!("copy: drawn {w} x {h} after {:?}", started.elapsed());
    }
    if file.is_empty() {
        let drawn = single.and_then(|(_, fill)| document::picture_file::rgba_file(doc, &fill.image, w, h, &pixels, scale * 72.0));
        file = match &drawn {
            Some((bytes, ext)) => file_items(&editor::images::picture_file_name(name, fallback, ext), bytes),
            None => file_items(&editor::images::picture_file_name(name, fallback, "png"), &png),
        };
    }
    file.push((Some("image/png"), png));
    offer(generation, &base, file);
    if timing {
        eprintln!("copy: all offered after {:?}", started.elapsed());
    }
}

/// A copied canvas (its number; the canvas itself stays in the window it was
/// copied in, with its pictures and styles).
const CANVAS_MIME: &str = "application/x-designapp-canvas";

impl App {
    /// Ctrl+C: the selected text (while typing) or the selected objects.
    /// False if there was nothing to copy.
    pub fn copy_selection(&mut self) -> bool {
        // A whole canvas: kept here, only its number goes on the clipboard.
        let wide = self.wide_now();
        let (canvases, objects) = if wide { self.split_selection() } else { Default::default() };
        if wide && !objects.is_empty() {
            // Of canvases and objects together: the objects.
            let all = std::mem::replace(&mut self.canvas.tool.selection.ids, objects);
            let done = if self.wide_now() { self.across(|app| app.copy_selection()) } else { self.copy_gathered() };
            self.canvas.tool.selection.ids = all;
            return done;
        }
        if self.whole_item_selected() || !canvases.is_empty() {
            let item: Vec<_> = if canvases.is_empty() {
                document::items::snapshot(&self.session.doc).into_iter().collect()
            } else {
                canvases.iter().filter_map(|id| editor::across::item_by_id(&self.session.doc, *id)).collect()
            };
            if item.is_empty() {
                return false;
            }
            let number = COPY_GENERATION.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            let text = format!("{}-{number}", std::process::id());
            self.canvas.copied_item = Some((number, item));
            return put(vec![(Some(CANVAS_MIME), text.into_bytes())]).is_ok();
        }
        let items = if let Some(edit) = &self.typing.edit {
            let Some((plain, json)) = edit.copy(&self.session.doc) else { return false };
            // Page numbers go to other programs as the numbers they show.
            let doc = &self.session.doc;
            let page = document::pages::page_of_object(doc, edit.shown).map(|i| doc.pages[i].id);
            let written = |s: &Story| document::text::on_page(doc, page, || document::text::story_written(doc, s));
            let plain = document::text::on_page(doc, page, || document::text::fields_written(doc, &plain));
            let html = serde_json::from_str::<Story>(&json).map(|s| clip::story_html(&written(&s))).unwrap_or_default();
            vec![(Some(TEXT_MIME), json.into_bytes()), (Some(clip::HTML_MIME), html.into_bytes()), (None, plain.into_bytes())]
        } else {
            let doc = &self.session.doc;
            let ids = &self.canvas.tool.selection.ids;
            let Some((json, svg)) = clip::copy(doc, ids) else { return false };
            let mut items = vec![(Some(clip::MIME), json.into_bytes()), (Some(clip::SVG_MIME), svg.into_bytes())];
            // Their text, plain and formatted.
            if let Some((plain, html)) = clip::objects_text(doc, ids) {
                items.push((Some(clip::HTML_MIME), html.into_bytes()));
                items.push((None, plain.into_bytes()));
            }
            items
        };
        let objects: Option<Vec<Object>> = self.typing.edit.is_none().then(|| {
            let doc = &self.session.doc;
            self.canvas.tool.selection.ids.iter().filter_map(|id| doc.find_object(*id).cloned()).collect()
        });
        let generation = COPY_GENERATION.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        match put(items.clone()) {
            Ok(()) => {
                // Something new on the clipboard: pasting starts at the original place again.
                self.canvas.paste_memory = None;
                // Pictures take a while for big photos: the window goes on
                // while a background thread makes them and offers them
                // (with everything above) as they get ready. Started only
                // after the first offer, so it can never be overwritten by
                // it; a newer copy made meanwhile wins.
                if let Some(objects) = objects {
                    let doc = self.session.doc.clone();
                    let names = (ui::tr!("copied-picture-name"), ui::tr!("copied-objects-name"));
                    std::thread::spawn(move || offer_pictures(generation, items, &doc, &objects, &names));
                }
                true
            }
            Err(e) => {
                eprintln!("Could not copy: {e}");
                false
            }
        }
    }

    /// Copies objects that all lie on one page, maybe not the one worked in.
    fn copy_gathered(&mut self) -> bool {
        let Some(g) = editor::across::gather(&self.session.doc, self.viewport.page, &self.canvas.tool.selection.ids) else { return false };
        let real = std::mem::replace(&mut self.session.doc, g.doc);
        self.canvas.wide.inside = true;
        let done = self.copy_selection();
        self.canvas.wide.inside = false;
        self.session.doc = real;
        done
    }

    /// Ctrl+X: copy, then delete what was copied (one undo step).
    pub fn cut_selection(&mut self) {
        if !self.copy_selection() {
            return;
        }
        if self.typing.edit.is_some() {
            self.text_backspace();
        } else if self.whole_item_selected() {
            self.delete_item();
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
            // (A long text may end pages further on.)
            self.show_caret();
            return;
        }
        if types.contains(CANVAS_MIME) {
            let text = read(Some(CANVAS_MIME)).and_then(|b| String::from_utf8(b).ok()).unwrap_or_default();
            // (From this window: another one's number means nothing here.)
            let number = text.strip_prefix(&format!("{}-", std::process::id())).and_then(|n| n.parse().ok()).unwrap_or(0);
            self.paste_item(number);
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
        if types.contains(TEXT_MIME) {
            let clip = read(Some(TEXT_MIME)).and_then(|b| serde_json::from_slice::<document::styles::StoryClip>(&b).ok()).filter(|c| c.story.is_valid() && !c.story.text.is_empty());
            if let Some(clip) = clip {
                let (story, styles) = clip.into_doc(&self.session.doc);
                self.paste_text_frame_with(story, styles);
            }
            return;
        }
        let story = {
            read(None).and_then(|b| String::from_utf8(b).ok()).map(|t| {
                let clean = t.replace("\r\n", "\n").replace('\r', "\n");
                let clean: String = clean.chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).collect();
                let normal = document::styles::look(&self.session.doc, document::styles::NORMAL);
                Story::plain(clean.trim_end_matches('\n'), normal.chars, normal.para)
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
        let visible = self.paste_area();
        let page = self.viewport.page;
        let page_id = self.session.doc.pages.get(page).map(|p| p.id);
        // If the last pasted objects were moved, this paste repeats the move
        // (like Ctrl+D); a paste right after a paste keeps the last step.
        let zero = (Length::default(), Length::default());
        let (offset, step) = match &self.canvas.paste_memory {
            // The repeated move only on the page the last copy went to
            // (moved to another page, its numbers mean another place).
            Some(p) if p.page == page_id => {
                let step = if p.moved != zero { p.moved } else { p.last_step };
                ((p.applied.0 + step.0, p.applied.1 + step.1), step)
            }
            _ => (zero, zero),
        };
        let session = &mut self.session;
        let pasted = clip::paste(&mut session.doc, page, json, visible, offset)
            .and_then(|(command, ids)| session.history.execute(&mut session.doc, command).ok().map(|()| ids));
        if let Some(ids) = pasted {
            self.canvas.paste_memory = Some(PasteMemory { page: page_id, ids: ids.clone(), applied: offset, last_step: step, moved: zero });
            self.canvas.tool.clear();
            self.canvas.tool.selection.ids = ids;
            self.changed();
            self.update_overlay();
        }
    }

    /// Pasted text as a new auto-width text frame in the middle of the view.
    fn paste_text_frame(&mut self, story: Story) {
        self.paste_text_frame_with(story, None)
    }

    /// A new text frame with the story; `styles`: the document's new text
    /// styles list (pasted text brought its styles), in the same undo step.
    fn paste_text_frame_with(&mut self, story: Story, styles: Option<Vec<document::styles::TextStyle>>) {
        let visible = self.paste_area();
        let page = self.viewport.page;
        let Some(page_id) = self.session.doc.pages.get(page).map(|p| p.id) else { return };
        let mut frame = TextFrame { flow: Default::default(), turn: Default::default(),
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
        if let Some(v) = visible {
            let half = |lo: Length, hi: Length, size: Length| Length::from_units((lo.units() + hi.units() - size.units()) / 2);
            let step = self.session.doc.unit().nudge();
            let round = |l: Length| step.round(l);
            frame.x = round(half(v.left, v.right, w));
            frame.y = round(half(v.top, v.bottom, h));
        }
        let id = self.session.doc.new_id();
        let index = self.session.doc.pages[page].objects.len();
        let object = Object::new(id, ObjectKind::Text(frame));
        let mut command = Command::Insert { parent: Parent::Page(page_id), index, object };
        if let Some(styles) = styles {
            command = Command::Batch(vec![Command::SetTextStyles { styles }, command]);
        }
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
        if self.find_focused() {
            return self.find_field();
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
