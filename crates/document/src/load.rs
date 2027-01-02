//! Loading a Document from a PDF made by this app (reads the embedded source data).

use crate::light::Places;
use crate::model::{Document, Page, FORMAT_VERSION};
use crate::pdf::{fingerprint, EMBEDDED_NAME};
use crate::units::LENGTH_UNIT;
use lopdf::{Dictionary, Document as PdfDoc, Object, ObjectId};
use std::fmt;

#[derive(Debug)]
pub enum LoadError {
    /// The bytes are not a readable PDF.
    NotAPdf(String),
    /// A valid PDF, but it has no editable data from this app.
    NotAppFile,
    /// Our data is present but damaged.
    BadData(String),
    /// Saved by a newer version of the app than this one.
    UnsupportedVersion(u64),
    /// Saved by an earlier development version, before objects had IDs (Step 5a).
    OldDevelopmentFormat,
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::NotAPdf(e) => write!(f, "This is not a readable PDF file ({e})."),
            LoadError::NotAppFile => write!(
                f,
                "This PDF was not created by this app, so it has no editable data. (Importing ordinary PDFs is not supported yet.)"
            ),
            LoadError::BadData(e) => write!(f, "The editable data in this file is damaged ({e})."),
            LoadError::UnsupportedVersion(v) => write!(
                f,
                "This file was saved by a newer version of the app (format {v}, this app understands up to {FORMAT_VERSION})."
            ),
            LoadError::OldDevelopmentFormat => write!(
                f,
                "This file was made by an older development version of DesignApp, whose data this version no longer reads. Please create it again."
            ),
        }
    }
}

impl std::error::Error for LoadError {}

/// Whether the pages still look the way DesignApp saved them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentStatus {
    /// The pages are exactly as DesignApp saved them.
    Unchanged,
    /// Another program changed the pages after DesignApp saved the file.
    ChangedOutside,
}

/// A loaded document and what we know about its pages.
#[derive(Debug)]
pub struct Loaded {
    pub document: Document,
    pub status: ContentStatus,
    /// Where the file's parts are, so the next save can add to its end.
    pub layout: Option<crate::update::FileLayout>,
    /// The file's newest version was damaged (a save cut off halfway) and
    /// the version before it was read instead.
    pub recovered: bool,
    /// The file, kept open: its pictures are read from it when needed
    /// (only when it was opened from disk).
    pub file: Option<std::sync::Arc<crate::image::OpenFile>>,
    /// The version history in the file (None: there is none, or it is
    /// damaged; the document itself does not need it).
    pub history: Option<crate::versions::InFile>,
}

/// Follow a reference if needed, then expect a dictionary.
fn dict<'a>(pdf: &'a PdfDoc, obj: &'a Object) -> Option<&'a Dictionary> {
    let (_, resolved) = pdf.dereference(obj).ok()?;
    resolved.as_dict().ok()
}

/// The data of our embedded file, if this file specification is ours.
fn stream_of_filespec(pdf: &PdfDoc, spec: &Dictionary) -> Option<Vec<u8>> {
    let name_matches = ["UF", "F"].iter().any(|key| {
        spec.get(key.as_bytes())
            .ok()
            .and_then(|o| o.as_str().ok())
            .map(|s| s == EMBEDDED_NAME.as_bytes())
            .unwrap_or(false)
    });
    if !name_matches {
        return None;
    }
    let ef = dict(pdf, spec.get(b"EF").ok()?)?;
    let file_ref = ef.get(b"F").ok().or_else(|| ef.get(b"UF").ok())?;
    let (_, file_obj) = pdf.dereference(file_ref).ok()?;
    let stream = file_obj.as_stream().ok()?;
    Some(
        stream
            .decompressed_content()
            .unwrap_or_else(|_| stream.content.clone()),
    )
}

/// Find our embedded JSON: first through the catalog's /AF list, then through the
/// ordinary embedded-files name tree.
fn find_embedded(pdf: &PdfDoc) -> Option<Vec<u8>> {
    let catalog = pdf.catalog().ok()?;

    if let Ok(af) = catalog.get(b"AF") {
        if let Ok((_, resolved)) = pdf.dereference(af) {
            if let Ok(list) = resolved.as_array() {
                for item in list {
                    if let Some(spec) = dict(pdf, item) {
                        if let Some(bytes) = stream_of_filespec(pdf, spec) {
                            return Some(bytes);
                        }
                    }
                }
            }
        }
    }

    let names = dict(pdf, catalog.get(b"Names").ok()?)?;
    let embedded = dict(pdf, names.get(b"EmbeddedFiles").ok()?)?;
    let (_, list) = pdf.dereference(embedded.get(b"Names").ok()?).ok()?;
    for pair in list.as_array().ok()?.chunks(2) {
        if pair.len() == 2 {
            if let Some(spec) = dict(pdf, &pair[1]) {
                if let Some(bytes) = stream_of_filespec(pdf, spec) {
                    return Some(bytes);
                }
            }
        }
    }
    None
}

/// All embedded files of the PDF's name tree, by name (the stored fonts are
/// among them).
pub(crate) fn embedded_files(pdf: &PdfDoc) -> Vec<(String, Vec<u8>, Option<ObjectId>)> {
    let mut out = Vec::new();
    let Some(list) = (|| {
        let catalog = pdf.catalog().ok()?;
        let names = dict(pdf, catalog.get(b"Names").ok()?)?;
        let embedded = dict(pdf, names.get(b"EmbeddedFiles").ok()?)?;
        let (_, list) = pdf.dereference(embedded.get(b"Names").ok()?).ok()?;
        list.as_array().ok().cloned()
    })() else {
        return out;
    };
    for pair in list.chunks(2) {
        let [name, spec] = pair else { continue };
        let Ok(name) = name.as_str() else { continue };
        let Some(spec) = dict(pdf, spec) else { continue };
        let Some(ef) = spec.get(b"EF").ok().and_then(|o| dict(pdf, o)) else { continue };
        let Some(file_ref) = ef.get(b"F").ok().or_else(|| ef.get(b"UF").ok()) else { continue };
        let Ok((id, file_obj)) = pdf.dereference(file_ref) else { continue };
        let Ok(stream) = file_obj.as_stream() else { continue };
        if stream.dict.has(b"DesignAppOriginal") {
            continue;
        }
        let bytes = stream.decompressed_content().unwrap_or_else(|_| stream.content.clone());
        out.push((String::from_utf8_lossy(name).into_owned(), bytes, id));
    }
    out
}

/// Look up a page attribute, following /Parent links (page attributes can be inherited).
fn inherited<'a>(pdf: &'a PdfDoc, start: ObjectId, key: &[u8]) -> Option<&'a Object> {
    let mut id = start;
    for _ in 0..32 {
        let d = pdf.get_dictionary(id).ok()?;
        if let Ok(o) = d.get(key) {
            return Some(o);
        }
        id = d.get(b"Parent").ok()?.as_reference().ok()?;
    }
    None
}

/// Does the page's size in the PDF match the size in our data?
fn media_box_matches(pdf: &PdfDoc, page_id: ObjectId, page: &Page) -> bool {
    let Some(obj) = inherited(pdf, page_id, b"MediaBox") else {
        return false;
    };
    let Ok((_, resolved)) = pdf.dereference(obj) else {
        return false;
    };
    let Ok(array) = resolved.as_array() else {
        return false;
    };
    let numbers: Vec<f64> = array
        .iter()
        .filter_map(|o| match o {
            Object::Integer(i) => Some(*i as f64),
            Object::Real(r) => Some(*r as f64),
            _ => None,
        })
        .collect();
    if numbers.len() != 4 {
        return false;
    }
    let width = numbers[2] - numbers[0];
    let height = numbers[3] - numbers[1];
    (width - page.width.to_pt()).abs() < 0.01 && (height - page.height.to_pt()).abs() < 0.01
}

/// Do the pages in the PDF still match what DesignApp saved?
fn content_unchanged(pdf: &PdfDoc, doc: &Document, stored: Option<&str>) -> bool {
    let Some(stored) = stored else {
        return false;
    };
    let pages = pdf.get_pages();
    let own: Vec<&Page> = doc.items().filter(|(i, ..)| !i.loose).flat_map(|(_, p, _)| p).collect();
    if pages.len() != own.len() {
        return false;
    }
    let mut contents: Vec<Vec<u8>> = Vec::new();
    for (page_id, page) in pages.values().zip(own) {
        if !media_box_matches(pdf, *page_id, page) {
            return false;
        }
        contents.push(pdf.get_page_content(*page_id));
    }
    // The groups' drawings (Step 16d): /Gr1, /Gr2 ... in the shared resources.
    if let Some(page_id) = pages.values().next() {
        if let Ok(resources) = pdf.get_dictionary(*page_id).and_then(|p| p.get(b"Resources")).and_then(|r| r.as_reference()).and_then(|id| pdf.get_dictionary(id)) {
            if let Ok(xobjects) = resources.get(b"XObject").and_then(|x| x.as_dict()) {
                for n in 1.. {
                    let Ok(id) = xobjects.get(format!("Gr{n}").as_bytes()).and_then(|x| x.as_reference()) else { break };
                    let Ok(stream) = pdf.get_object(id).and_then(|o| o.as_stream()) else { break };
                    contents.push(stream.decompressed_content().unwrap_or_else(|_| stream.content.clone()));
                }
            }
        }
    }
    fingerprint(&contents) == stored
}

/// Rebuild a Document from the bytes of a PDF saved by this app, and report
/// whether another program changed its pages since.
pub fn from_pdf_bytes_checked(bytes: &[u8]) -> Result<Loaded, LoadError> {
    load(bytes, None, None)
}

/// Like `from_pdf_bytes_checked` for the bytes of `file` (kept open): the
/// pictures stay in the file and are read from it when needed.
pub(crate) fn from_file_bytes(bytes: &[u8], file: std::sync::Arc<crate::image::OpenFile>) -> Result<Loaded, LoadError> {
    load(bytes, Some(file), None)
}

/// The same for a file read without its pictures (`crate::light`).
pub(crate) fn from_light_file(light: &crate::light::LightFile, file: std::sync::Arc<crate::image::OpenFile>) -> Result<Loaded, LoadError> {
    load(&light.bytes, Some(file), Some(&light.places))
}

/// Where everything is, for a file read whole.
fn places_of(pdf: &PdfDoc, bytes: &[u8]) -> Places {
    let objects = pdf.reference_table.entries.iter().filter_map(|(&id, e)| match e {
        lopdf::xref::XrefEntry::Normal { offset, .. } => Some((id, *offset as u64)),
        _ => None,
    });
    let xref = crate::update::startxref(bytes).unwrap_or(u64::MAX);
    let before = bytes.get(xref as usize..).and_then(crate::light::table_before).unwrap_or(0);
    Places {
        before,
        len: bytes.len() as u64,
        xref,
        objects: objects.collect(),
        left_out: Default::default(),
    }
}

/// The document in its stored data, checked. (Its pictures' and fonts' bytes
/// are read on their own; then `get_ready`.)
pub(crate) fn document_from_value(doc_value: serde_json::Value) -> Result<Document, LoadError> {
    // Check the version first, so a newer file gives a clear message
    // instead of a confusing parse error.
    let version = doc_value
        .get("format_version")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| LoadError::BadData("missing format_version".to_string()))?;
    if version > FORMAT_VERSION as u64 {
        return Err(LoadError::UnsupportedVersion(version));
    }

    // Files from before Step 5a have no ID counter (and no object IDs); files from
    // before the 1/360000 mm unit have no length_unit and would open at the wrong size.
    if doc_value.get("next_id").is_none()
        || doc_value.get("length_unit").and_then(|v| v.as_str()) != Some(LENGTH_UNIT)
    {
        return Err(LoadError::OldDevelopmentFormat);
    }

    // Files from before shared page sizes: the first page's size becomes the
    // document page size; pages with another size keep it as their own.
    let mut doc_value = doc_value;
    if doc_value.get("page_size").is_none() {
        let first = doc_value.pointer("/pages/0").cloned();
        let size = match first {
            Some(page) => serde_json::json!({ "width": page["width"], "height": page["height"] }),
            None => serde_json::to_value(crate::model::Size::a4())
                .map_err(|e| LoadError::BadData(e.to_string()))?,
        };
        doc_value["page_size"] = size;
    }

    let mut document: Document =
        serde_json::from_value(doc_value).map_err(|e| LoadError::BadData(e.to_string()))?;
    document.fix_master_sides();
    document.check_ids().map_err(LoadError::BadData)?;
    document.fix_page_sizes();
    Ok(document)
}

/// What is worked out after reading a document, never saved.
pub(crate) fn get_ready(document: &mut Document) {
    crate::wrap::take_over_white(document);
    crate::items::name_all(document);
    // What each frame of a flowing text shows.
    for item in (0..document.item_count()).rev() {
        document.activate(item);
        crate::flow::place(document);
    }
}

fn load(bytes: &[u8], file: Option<std::sync::Arc<crate::image::OpenFile>>, light: Option<&Places>) -> Result<Loaded, LoadError> {
    let pdf = PdfDoc::load_mem(bytes).map_err(|e| LoadError::NotAPdf(e.to_string()))?;
    let whole;
    let places = match light {
        Some(p) => p,
        None => {
            whole = places_of(&pdf, bytes);
            &whole
        }
    };
    let json = find_embedded(&pdf).ok_or(LoadError::NotAppFile)?;

    let mut envelope: serde_json::Value =
        serde_json::from_slice(&json).map_err(|e| LoadError::BadData(e.to_string()))?;
    let stored_fingerprint = envelope
        .get("fingerprint")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let doc_value = envelope
        .get_mut("document")
        .map(|v| v.take())
        .ok_or_else(|| LoadError::BadData("it was probably saved by an older test version of DesignApp; please create it again".to_string()))?;

    let mut document = document_from_value(doc_value)?;
    // The stored fonts: any attached file whose bytes are exactly a font the
    // data lists (found by content, whatever the file is called).
    let mut font_files = std::collections::BTreeMap::new();
    for (name, bytes, id) in embedded_files(&pdf) {
        if name == crate::pdf::EMBEDDED_NAME {
            continue;
        }
        let key = crate::fonts::font_key(&bytes);
        if document.fonts.iter().any(|f| f.key == key) {
            if let Some(id) = id {
                font_files.insert(key.clone(), id);
            }
            document.font_data.insert(key, std::sync::Arc::new(bytes));
        }
    }
    // The pictures: the page pictures that carry a DesignApp key, read back
    // and checked against it (so only exact pictures are used).
    match &file {
        // From disk: each picture stays in the file (checked against its
        // key whenever it is read).
        Some(f) => {
            for (key, data) in pictures_in_file(&pdf, bytes, f, places) {
                document.image_data.insert(key, std::sync::Arc::new(data));
            }
        }
        None => {
            for (key, data) in stored_images(&pdf) {
                if data.key() == key {
                    document.image_data.insert(key, std::sync::Arc::new(data));
                }
            }
        }
    }
    // The kind of file each picture came from (Step 15e-2).
    for object in pdf.objects.values() {
        let Ok(d) = object.as_stream().map(|s| &s.dict) else { continue };
        let text = |name: &[u8]| d.get(name).ok().and_then(|k| k.as_str().ok()).map(|k| String::from_utf8_lossy(k).to_string());
        if let (Some(key), Some(kind)) = (text(b"DesignAppImage"), text(b"DesignAppKind")) {
            if document.image_data.contains_key(&key) && kind.len() <= 8 && kind.chars().all(|c| c.is_ascii_alphanumeric()) {
                document.picture_kinds.insert(key, kind);
            }
        }
    }
    // The pictures' original files (Step 15e-2), checked against their keys.
    for (key, original) in stored_originals(&pdf, bytes, file.as_ref(), places) {
        if document.image_data.contains_key(&key) {
            document.originals.insert(key, std::sync::Arc::new(original));
        }
    }
    // The version history: its packs stay in the file like pictures.
    let (history_in, packs) = history_packs(&pdf);
    let mut history = history_in.map(|h| crate::versions::InFile { paused: h.paused, keep_all: h.keep_all, ..Default::default() });
    if let Some(h) = &mut history {
        for &id in &packs {
            let Ok(stream) = pdf.get_object(id).and_then(|o| o.as_stream()) else { continue };
            let data = match &file {
                Some(f) => stream_span(&pdf, bytes, places, id, &stream.content).map(|span| crate::versions::PackBytes::InFile(f.clone(), span)),
                None => Some(crate::versions::PackBytes::Memory(std::sync::Arc::new(stream.content.clone()))),
            };
            h.packs.extend(data.map(|bytes| crate::versions::Found { bytes }));
            let fonts = stream.dict.get(b"Fonts").ok().and_then(|f| f.as_array().ok()).into_iter().flatten();
            for id in fonts.filter_map(|f| f.as_reference().ok()) {
                let Some(content) = pdf.get_object(id).ok().and_then(|o| o.as_stream().ok()).map(|s| s.decompressed_content().unwrap_or_else(|_| s.content.clone())) else { continue };
                let key = crate::fonts::font_key(&content);
                font_files.entry(key.clone()).or_insert(id);
                h.fonts.entry(key).or_insert_with(|| std::sync::Arc::new(content));
            }
        }
    }
    let status = if content_unchanged(&pdf, &document, stored_fingerprint.as_deref()) {
        ContentStatus::Unchanged
    } else {
        ContentStatus::ChangedOutside
    };
    let layout = {
        // Only files ending in a classic table (files saved before Step 15d-1
        // used the newer stream form): the first save writes those anew.
        let classic = light.is_some() || bytes.get(places.xref as usize..).is_some_and(|b| b.starts_with(b"xref"));
        classic.then(|| crate::update::layout_of(&pdf, places, font_files, &packs, history_in))
    };
    get_ready(&mut document);
    Ok(Loaded { document, status, layout, recovered: false, file, history })
}

/// The version history the catalog names, and its packs, oldest first.
fn history_packs(pdf: &PdfDoc) -> (Option<crate::update::HistoryIn>, Vec<ObjectId>) {
    let found = || {
        let h = dict(pdf, pdf.catalog().ok()?.get(b"DesignAppHistory").ok()?)?;
        let newest = h.get(b"Newest").ok()?.as_reference().ok()?;
        let on = |name: &[u8]| h.get(name).ok().and_then(|p| p.as_bool().ok()).unwrap_or(false);
        Some(crate::update::HistoryIn { newest, paused: on(b"Paused"), keep_all: on(b"KeepAll") })
    };
    let Some(h) = found() else { return (None, Vec::new()) };
    let (mut packs, mut seen, mut next) = (Vec::new(), std::collections::HashSet::new(), Some(h.newest));
    while let Some(id) = next.filter(|id| seen.insert(*id)) {
        packs.push(id);
        next = pdf.get_object(id).ok().and_then(|o| o.as_stream().ok()?.dict.get(b"Before").ok()?.as_reference().ok());
    }
    packs.reverse();
    (Some(h), packs)
}

/// How a keyed page picture is stored.
enum StoredKind {
    Jpeg,
    Pixels(crate::image::Look),
    Packed(crate::image::Look, crate::image::Packing),
}

/// A dictionary entry with references followed.
fn resolved<'a>(pdf: &'a PdfDoc, o: &'a Object) -> &'a Object {
    match o {
        Object::Reference(id) => pdf.get_object(*id).unwrap_or(o),
        _ => o,
    }
}

/// A picture's look from its colour space and bits (see `pdf::color_space`).
fn look_of(pdf: &PdfDoc, d: &lopdf::Dictionary) -> Option<crate::image::Look> {
    use crate::image::{Colors, Look};
    let bits = d.get(b"BitsPerComponent").ok()?.as_i64().ok()? as u8;
    // A device space or a profile: its colours and the profile.
    let base = |o: &Object| -> Option<(Colors, Option<std::sync::Arc<Vec<u8>>>)> {
        match resolved(pdf, o) {
            Object::Name(n) => Some((
                match n.as_slice() {
                    b"DeviceGray" => Colors::Gray,
                    b"DeviceRGB" => Colors::Rgb,
                    b"DeviceCMYK" => Colors::Cmyk,
                    _ => return None,
                },
                None,
            )),
            Object::Array(a) if a.first().and_then(|n| n.as_name().ok()) == Some(b"ICCBased".as_slice()) => {
                let stream = resolved(pdf, a.get(1)?).as_stream().ok()?;
                let n = stream.dict.get(b"N").ok()?.as_i64().ok()?;
                let colors = match n {
                    1 => Colors::Gray,
                    3 => Colors::Rgb,
                    4 => Colors::Cmyk,
                    _ => return None,
                };
                let icc = stream.decompressed_content_with_limit(64 << 20).ok()?;
                Some((colors, Some(std::sync::Arc::new(icc))))
            }
            _ => None,
        }
    };
    let space = resolved(pdf, d.get(b"ColorSpace").ok()?);
    let (colors, icc) = match space {
        Object::Array(a) if a.first().and_then(|n| n.as_name().ok()) == Some(b"Indexed".as_slice()) => {
            let (_, icc) = base(a.get(1)?)?;
            let palette = match resolved(pdf, a.get(3)?) {
                Object::String(bytes, _) => bytes.clone(),
                Object::Stream(s) => s.decompressed_content().ok()?,
                _ => return None,
            };
            (Colors::Indexed(palette), icc)
        }
        other => base(other)?,
    };
    Some(Look { colors, bits, icc })
}

/// How a keyed page picture is stored (None: not a form DesignApp writes).
fn stored_kind(pdf: &PdfDoc, d: &lopdf::Dictionary) -> Option<StoredKind> {
    use crate::image::Packing;
    let filter = d.get(b"Filter").ok().and_then(|f| f.as_name().ok());
    if filter == Some(b"DCTDecode".as_slice()) {
        return Some(StoredKind::Jpeg);
    }
    let look = look_of(pdf, d)?;
    let parms = d.get(b"DecodeParms").ok().map(|p| resolved(pdf, p)).and_then(|p| p.as_dict().ok());
    match filter {
        None => Some(StoredKind::Pixels(look)),
        Some(b"FlateDecode") => match parms.and_then(|p| p.get(b"Predictor").ok()).and_then(|p| p.as_i64().ok()) {
            Some(p) if p >= 10 => Some(StoredKind::Packed(look, Packing::Png)),
            _ => Some(StoredKind::Pixels(look)),
        },
        Some(b"CCITTFaxDecode") => {
            let black_is_1 = parms.and_then(|p| p.get(b"BlackIs1").ok()).and_then(|b| b.as_bool().ok()).unwrap_or(false);
            Some(StoredKind::Packed(look, Packing::Fax { black_is_1 }))
        }
        _ => None,
    }
}

/// Every picture DesignApp saved in the file (keyed page pictures).
fn stored_images(pdf: &PdfDoc) -> Vec<(String, crate::image::ImageData)> {
    use crate::image::{Colors, ImageData, Look};
    let mut out = Vec::new();
    for object in pdf.objects.values() {
        let Ok(stream) = object.as_stream() else { continue };
        let d = &stream.dict;
        let Ok(key) = d.get(b"DesignAppImage").and_then(|k| k.as_str()) else { continue };
        let key = String::from_utf8_lossy(key).to_string();
        let number = |name: &[u8]| d.get(name).ok().and_then(|v| v.as_i64().ok()).unwrap_or(0) as u32;
        let (width, height) = (number(b"Width"), number(b"Height"));
        let Some(kind) = stored_kind(pdf, d) else { continue };
        let look = match kind {
            StoredKind::Jpeg => {
                let Some(info) = crate::image::jpeg_info(&stream.content) else { continue };
                out.push((key, ImageData::Jpeg { bytes: stream.content.clone(), width, height, components: info.components, orientation: info.orientation }));
                continue;
            }
            StoredKind::Packed(look, packing) => {
                out.push((key, ImageData::Packed { width, height, look, packing, bytes: stream.content.clone() }));
                continue;
            }
            StoredKind::Pixels(look) => look,
        };
        // Exactly the expected number of bytes (a damaged or edited file is
        // never trusted further; this also stops oversized unpacking).
        let size = look.row_bytes(width) * height as usize;
        let Ok(data) = stream.decompressed_content_with_limit(size) else { continue };
        if data.len() != size {
            continue;
        }
        let alpha_size = Look { colors: Colors::Gray, bits: look.alpha_bits(), icc: None }.row_bytes(width) * height as usize;
        let alpha = d
            .get(b"SMask")
            .ok()
            .and_then(|r| r.as_reference().ok())
            .and_then(|id| pdf.get_object(id).ok())
            .and_then(|o| o.as_stream().ok())
            .and_then(|m| m.decompressed_content_with_limit(alpha_size).ok())
            .filter(|a| a.len() == alpha_size);
        out.push((key, ImageData::Pixels { width, height, look, data, alpha }));
    }
    out
}

/// Every picture DesignApp saved in the file, as places in the file (its
/// keyed page pictures; nothing is unpacked).
fn pictures_in_file(pdf: &PdfDoc, bytes: &[u8], file: &std::sync::Arc<crate::image::OpenFile>, places: &Places) -> Vec<(String, crate::image::ImageData)> {
    use crate::image::{ImageData, InFile, InFileForm};
    let mut out = Vec::new();
    for (&id, object) in &pdf.objects {
        let Ok(stream) = object.as_stream() else { continue };
        let d = &stream.dict;
        let Ok(key) = d.get(b"DesignAppImage").and_then(|k| k.as_str()) else { continue };
        let key = String::from_utf8_lossy(key).to_string();
        let number = |name: &[u8]| d.get(name).ok().and_then(|v| v.as_i64().ok()).unwrap_or(0) as u32;
        let (width, height) = (number(b"Width"), number(b"Height"));
        let Some(main) = stream_span(pdf, bytes, places, id, &stream.content) else { continue };
        let form = match stored_kind(pdf, d) {
            Some(StoredKind::Jpeg) => {
                let Some(info) = crate::image::jpeg_info_in_file(file, main) else { continue };
                InFileForm::Jpeg { components: info.components, orientation: info.orientation }
            }
            Some(StoredKind::Pixels(look)) => InFileForm::Pixels { look },
            Some(StoredKind::Packed(look, packing)) => InFileForm::Packed { look, packing },
            None => continue,
        };
        let mask = match d.get(b"SMask").ok().and_then(|r| r.as_reference().ok()) {
            Some(mask_id) => {
                let Some(m) = pdf.get_object(mask_id).ok().and_then(|o| o.as_stream().ok()) else { continue };
                let Some(span) = stream_span(pdf, bytes, places, mask_id, &m.content) else { continue };
                Some(span)
            }
            None => None,
        };
        out.push((key.clone(), ImageData::InFile(InFile { key, width, height, form, main, mask, file: file.clone() })));
    }
    out
}

/// The pictures' original files DesignApp saved (by picture key): places in
/// the file when it was read from disk, else their bytes (checked).
fn stored_originals(pdf: &PdfDoc, bytes: &[u8], file: Option<&std::sync::Arc<crate::image::OpenFile>>, places: &Places) -> Vec<(String, crate::image::Original)> {
    use crate::image::{Original, OriginalData};
    let mut out = Vec::new();
    for (&id, object) in &pdf.objects {
        let Ok(stream) = object.as_stream() else { continue };
        let d = &stream.dict;
        let text = |name: &[u8]| d.get(name).ok().and_then(|k| k.as_str().ok()).map(|k| String::from_utf8_lossy(k).to_string());
        let (Some(key), Some(name), Some(bytes_key)) = (text(b"DesignAppOriginal"), text(b"DesignAppName"), text(b"DesignAppBytes")) else { continue };
        let data = match file {
            Some(f) => {
                let Some(span) = stream_span(pdf, bytes, places, id, &stream.content) else { continue };
                OriginalData::InFile { key: bytes_key, span, file: f.clone() }
            }
            None => {
                let content = if d.get(b"Filter").is_ok() { stream.decompressed_content().ok() } else { Some(stream.content.clone()) };
                let Some(content) = content.filter(|c| crate::image::bytes_key(c) == bytes_key) else { continue };
                OriginalData::Memory(std::sync::Arc::new(content))
            }
        };
        out.push((key, Original { name, data }));
    }
    out
}

/// Where a stream's (still packed) bytes start in the file: after "stream"
/// and its line end, at the object's place in the cross-reference table.
/// Checked: the bytes there are exactly the stream's (one that was not read
/// is checked against its key whenever it is used).
fn stream_span(pdf: &PdfDoc, bytes: &[u8], places: &Places, id: ObjectId, content: &[u8]) -> Option<crate::image::Span> {
    let lopdf::xref::XrefEntry::Normal { offset, .. } = pdf.reference_table.get(id.0)? else { return None };
    let from = *offset as usize;
    let packed = match pdf.get_object(id).ok()?.as_stream().ok()?.dict.get(b"Filter").ok().map(|f| f.as_name()) {
        None => false,
        Some(Ok(b"FlateDecode")) => true,
        Some(Ok(b"DCTDecode")) | Some(Ok(b"CCITTFaxDecode")) => false,
        _ => return None,
    };
    if let Some(&(offset, len)) = places.left_out.get(&id.0) {
        return Some(crate::image::Span { offset, len, packed });
    }
    let inside = crate::light::stream_start(bytes.get(from..)?)?;
    let start = from + inside;
    (bytes.get(start..start + content.len())? == content).then_some(crate::image::Span { offset: places.objects.get(&id.0)? + inside as u64, len: content.len() as u64, packed })
}

/// Like `from_pdf_bytes_checked`, without the status.
pub fn from_pdf_bytes(bytes: &[u8]) -> Result<Document, LoadError> {
    from_pdf_bytes_checked(bytes).map(|loaded| loaded.document)
}

/// The raw embedded JSON of a PDF saved by this app (for inspection).
pub fn extract_json(bytes: &[u8]) -> Result<Vec<u8>, LoadError> {
    let pdf = PdfDoc::load_mem(bytes).map_err(|e| LoadError::NotAPdf(e.to_string()))?;
    find_embedded(&pdf).ok_or(LoadError::NotAppFile)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::to_pdf_bytes;
    use lopdf::{dictionary, Stream};

    #[test]
    fn sample_survives_save_and_load() {
        let original = Document::sample();
        let bytes = to_pdf_bytes(&original).unwrap();
        let loaded = from_pdf_bytes(&bytes).unwrap();
        assert_eq!(original, loaded);
    }

    #[test]
    fn fresh_save_is_unchanged() {
        let bytes = to_pdf_bytes(&Document::sample()).unwrap();
        let loaded = from_pdf_bytes_checked(&bytes).unwrap();
        assert_eq!(loaded.status, ContentStatus::Unchanged);
    }

    #[test]
    fn changed_page_content_is_detected() {
        let original = Document::sample();
        let bytes = to_pdf_bytes(&original).unwrap();

        // Simulate another program that keeps our data but changes the page.
        let mut pdf = PdfDoc::load_mem(&bytes).unwrap();
        let page_id = *pdf.get_pages().values().next().unwrap();
        let content_id = pdf
            .get_dictionary(page_id)
            .unwrap()
            .get(b"Contents")
            .unwrap()
            .as_reference()
            .unwrap();
        pdf.objects.insert(
            content_id,
            Object::Stream(Stream::new(
                dictionary! {},
                b"1 0 0 rg\n0 0 50 50 re\nf\n".to_vec(),
            )),
        );
        let mut changed = Vec::new();
        pdf.save_to(&mut changed).unwrap();

        let loaded = from_pdf_bytes_checked(&changed).unwrap();
        assert_eq!(loaded.status, ContentStatus::ChangedOutside);
        assert_eq!(loaded.document, original);
    }

    #[test]
    fn a_change_inside_a_group_is_detected() {
        // The sample's group is written as a transparency group (/Gr1):
        // another program changing only that drawing is noticed too.
        let original = Document::sample();
        let bytes = to_pdf_bytes(&original).unwrap();
        let mut pdf = PdfDoc::load_mem(&bytes).unwrap();
        let page_id = *pdf.get_pages().values().next().unwrap();
        let resources = pdf.get_dictionary(page_id).unwrap().get(b"Resources").unwrap().as_reference().unwrap();
        let form_id = pdf.get_dictionary(resources).unwrap().get(b"XObject").unwrap().as_dict().unwrap().get(b"Gr1").unwrap().as_reference().unwrap();
        if let Ok(Object::Stream(form)) = pdf.get_object_mut(form_id) {
            form.set_content(b"1 0 0 rg\n0 0 50 50 re\nf\n".to_vec());
        }
        let mut changed = Vec::new();
        pdf.save_to(&mut changed).unwrap();
        let loaded = from_pdf_bytes_checked(&changed).unwrap();
        assert_eq!(loaded.status, ContentStatus::ChangedOutside);
    }

    #[test]
    fn extract_returns_the_envelope() {
        let original = Document::sample();
        let bytes = to_pdf_bytes(&original).unwrap();
        let json = extract_json(&bytes).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&json).unwrap();
        let back: Document = serde_json::from_value(value["document"].clone()).unwrap();
        assert_eq!(original, back);
        assert!(value["fingerprint"].as_str().unwrap().starts_with("fnv1a64:"));
    }

    #[test]
    fn garbage_is_not_a_pdf() {
        let err = from_pdf_bytes(b"this is not a pdf").unwrap_err();
        assert!(matches!(err, LoadError::NotAPdf(_)), "got: {err}");
    }

    #[test]
    fn plain_pdf_is_not_an_app_file() {
        // A valid one-page PDF with no embedded data.
        let mut pdf = PdfDoc::with_version("1.7");
        let pages_id = pdf.new_object_id();
        let page_id = pdf.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 100.into(), 100.into()],
        });
        pdf.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![Object::Reference(page_id)],
                "Count" => 1,
            }),
        );
        let catalog_id = pdf.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        pdf.trailer.set("Root", catalog_id);
        let mut bytes = Vec::new();
        pdf.save_to(&mut bytes).unwrap();

        let err = from_pdf_bytes(&bytes).unwrap_err();
        assert!(matches!(err, LoadError::NotAppFile), "got: {err}");
    }

    #[test]
    fn newer_format_is_refused_clearly() {
        let mut doc = Document::sample();
        doc.format_version = 999;
        let bytes = to_pdf_bytes(&doc).unwrap();
        let err = from_pdf_bytes(&bytes).unwrap_err();
        assert!(matches!(err, LoadError::UnsupportedVersion(999)), "got: {err}");
    }

    /// A saved sample whose embedded document data was changed by `edit`,
    /// the way a damaged or old file would look.
    fn bytes_with_edited_json(edit: impl FnOnce(&mut serde_json::Value)) -> Vec<u8> {
        let bytes = to_pdf_bytes(&Document::sample()).unwrap();
        let mut pdf = PdfDoc::load_mem(&bytes).unwrap();
        let json = find_embedded(&pdf).unwrap();
        let mut value: serde_json::Value = serde_json::from_slice(&json).unwrap();
        edit(&mut value["document"]);
        let new_json = serde_json::to_vec(&value).unwrap();
        // Replace the embedded file's stream with the edited JSON.
        let id = pdf
            .objects
            .iter()
            .find(|(_, o)| {
                o.as_stream()
                    .map(|s| s.dict.get(b"Type").ok().and_then(|t| t.as_name().ok()) == Some(&b"EmbeddedFile"[..]))
                    .unwrap_or(false)
            })
            .map(|(id, _)| *id)
            .unwrap();
        pdf.objects.insert(
            id,
            Object::Stream(Stream::new(dictionary! { "Type" => "EmbeddedFile" }, new_json)),
        );
        let mut out = Vec::new();
        pdf.save_to(&mut out).unwrap();
        out
    }

    #[test]
    fn old_development_files_get_a_clear_message() {
        let bytes = bytes_with_edited_json(|doc| {
            doc.as_object_mut().unwrap().remove("next_id");
        });
        let err = from_pdf_bytes(&bytes).unwrap_err();
        assert!(matches!(err, LoadError::OldDevelopmentFormat), "got: {err}");
    }

    #[test]
    fn files_in_the_old_length_unit_are_refused() {
        let bytes = bytes_with_edited_json(|doc| {
            doc.as_object_mut().unwrap().remove("length_unit");
        });
        let err = from_pdf_bytes(&bytes).unwrap_err();
        assert!(matches!(err, LoadError::OldDevelopmentFormat), "got: {err}");
    }

    #[test]
    fn duplicate_ids_are_refused() {
        let bytes = bytes_with_edited_json(|doc| {
            let objects = doc["pages"][0]["objects"].as_array_mut().unwrap();
            let copy = objects[0].clone();
            objects.push(copy);
        });
        let err = from_pdf_bytes(&bytes).unwrap_err();
        assert!(matches!(&err, LoadError::BadData(m) if m.contains("used twice")), "got: {err}");
    }

    #[test]
    fn files_from_before_shared_page_sizes_open() {
        let bytes = bytes_with_edited_json(|doc| {
            doc.as_object_mut().unwrap().remove("page_size");
            doc["pages"][0]["width"] = serde_json::json!(36_000_000); // 100 mm
        });
        let doc = from_pdf_bytes(&bytes).unwrap();
        assert_eq!(doc.page_size.width, crate::units::Length::from_mm(100.0));
        assert!(!doc.pages[0].own_size);
    }

    #[test]
    fn a_page_not_matching_the_document_size_gets_its_own_size() {
        let bytes = bytes_with_edited_json(|doc| {
            doc["pages"][0]["width"] = serde_json::json!(36_000_000);
        });
        let doc = from_pdf_bytes(&bytes).unwrap();
        assert!(doc.pages[0].own_size);
        assert_eq!(doc.pages[0].width, crate::units::Length::from_mm(100.0));
    }

    #[test]
    fn page_settings_survive_save_and_load() {
        let mut doc = Document::sample_pages(3);
        doc.facing_pages = true;
        doc.pages[1].width = crate::units::Length::from_mm(150.0);
        doc.pages[1].own_size = true;
        let loaded = from_pdf_bytes_checked(&to_pdf_bytes(&doc).unwrap()).unwrap();
        assert_eq!(loaded.document, doc);
        assert_eq!(loaded.status, ContentStatus::Unchanged);
    }

    #[test]
    fn margins_bleed_and_guides_survive_save_and_load() {
        use crate::model::{Guide, LayoutGrid, Margins};
        use crate::units::Length;
        let mut doc = Document::sample_pages(2);
        doc.margins = Margins { top: Length::from_mm(12.5), ..Margins::standard() };
        doc.grid = LayoutGrid { columns: 4, rows: 2, ..LayoutGrid::default() };
        doc.bleed = Margins::all(Length::from_mm(5.0));
        doc.pages[1].margins = Some(Margins::all(Length::from_mm(20.0)));
        doc.pages[1].guides = vec![Guide { vertical: false, at: Length::from_mm(33.3), spread: true, slant: None }];
        let loaded = from_pdf_bytes(&to_pdf_bytes(&doc).unwrap()).unwrap();
        assert_eq!(loaded, doc);
    }

    #[test]
    fn older_files_get_standard_margins_and_bleed() {
        let bytes = bytes_with_edited_json(|doc| {
            let d = doc.as_object_mut().unwrap();
            d.remove("margins");
            d.remove("grid");
            d.remove("bleed");
        });
        let doc = from_pdf_bytes(&bytes).unwrap();
        assert_eq!(doc.margins, crate::model::Margins::standard());
        assert_eq!(doc.bleed, crate::model::Margins::standard_bleed());
        assert_eq!(doc.grid.columns, 1);
    }

    #[test]
    fn stored_fonts_survive_save_and_load() {
        let mut doc = Document::sample();
        let [(name, bytes), _] = crate::fonts::builtin_fonts();
        let key = doc.add_font(name, bytes.to_vec()).unwrap();
        assert_eq!(doc.add_font(name, bytes.to_vec()).unwrap(), key, "stored once");
        assert_eq!(doc.fonts.len(), 1);
        let pdf = to_pdf_bytes(&doc).unwrap();
        let loaded = from_pdf_bytes_checked(&pdf).unwrap();
        assert_eq!(loaded.document, doc);
        assert_eq!(loaded.document.font_data[&key].as_slice(), bytes);
        assert_eq!(loaded.status, ContentStatus::Unchanged);
    }

    #[test]
    fn pictures_survive_save_and_load_exactly() {
        use crate::model::{ImageFill, ImageMode, Object, ObjectKind, BoxShape, Style};
        use crate::units::Length;
        let mut doc = Document::sample();
        let jpeg = crate::image::import(&crate::image::tests::jpeg(8, 6)).unwrap().data;
        let png = crate::image::import(&crate::image::tests::png(5, 4)).unwrap().data;
        let keys = [doc.add_image(jpeg), doc.add_image(png)];
        for (i, key) in keys.iter().enumerate() {
            let id = doc.new_id();
            let style = Style { fill: None, stroke: None, image: Some(ImageFill { image: key.clone(), mode: ImageMode::Fit, crop: None, tile_width: None, clear: None }) };
            let shape = BoxShape { turn: Default::default(), x: Length::from_mm(10.0 + 60.0 * i as f64), y: Length::from_mm(10.0), width: Length::from_mm(50.0), height: Length::from_mm(40.0), corner: Default::default(), style };
            let kind = if i == 0 { ObjectKind::Rect(shape) } else { ObjectKind::Ellipse(shape) };
            doc.pages[0].objects.push(Object::new(id, kind));
        }
        let pdf = to_pdf_bytes(&doc).unwrap();
        let loaded = from_pdf_bytes_checked(&pdf).unwrap();
        assert_eq!(loaded.status, ContentStatus::Unchanged);
        assert_eq!(loaded.document, doc);
        // The JPEG is stored byte for byte.
        let raw = lopdf::Document::load_mem(&pdf).unwrap();
        let found = raw.objects.values().filter_map(|o| o.as_stream().ok()).any(|s| s.content == crate::image::tests::jpeg(8, 6));
        assert!(found);
    }
}
