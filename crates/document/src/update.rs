//! Saving by adding to the end of the file (Step 15d-1): an "incremental
//! update", a standard part of PDF (ISO 32000, 7.5.6).
//!
//! The big parts of a working file (pictures, whole font files) are written
//! once. Each later save adds only the small parts (the pages and the
//! editable data) plus any NEW picture or font file at the end of the file,
//! with a cross-reference table that points to the newest versions and back
//! to the previous table (/Prev). The old bytes are never touched: until the
//! new end is completely written, the file still ends with the previous,
//! complete version.
//!
//! The replaced small parts stay in the file unused ("dead"). When they add
//! up to `TIDY_AFTER` bytes and a quarter of the file, or when the document is closed, the file is
//! written anew in full ("tidying up").

use crate::model::Document;
use crate::pdf::{build, Result};
use lopdf::{Document as PdfDoc, Object};
/// A PDF object's number and generation.
pub use lopdf::ObjectId;
use std::collections::BTreeMap;
use std::io::Write;

/// Tidy up once the replaced parts add up to this many bytes (owner, 29 Nov
/// 2026), and to a quarter of the file (owner, 23 Dec 2026: a file of 1.5 GB
/// was written anew at every second save).
pub const TIDY_AFTER: u64 = 10 * 1024 * 1024;

/// Where a saved file's parts are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileLayout {
    /// The file's length in bytes.
    pub len: u64,
    /// Where its newest cross-reference table starts.
    pub prev_xref: u64,
    /// The next free object number.
    pub next_id: u32,
    /// The pictures in the file (by key): picture and see-through channel.
    pub images: BTreeMap<String, (ObjectId, Option<ObjectId>)>,
    /// The whole font files in the file (by font key), and the pages' whole
    /// fonts (`pdf_text::FontPlaces`).
    pub fonts: BTreeMap<String, ObjectId>,
    /// The pictures' original files in the file (by picture key, Step 15e-2).
    pub originals: BTreeMap<String, ObjectId>,
    /// About how many bytes the newest small parts take (they become dead
    /// with the next save).
    pub tail: u64,
    /// About how many bytes of replaced parts the file carries.
    pub dead: u64,
    /// The pages' drawings (written only when they change).
    pub(crate) pages: PageStreams,
    pub(crate) kept: KeptDrawings,
    /// The version history in the file (None: there is none).
    pub history: Option<HistoryIn>,
}

/// Where a file's version history is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HistoryIn {
    /// Its newest pack (each names the one before it).
    pub newest: ObjectId,
    /// Nothing is added to it at the moment.
    pub paused: bool,
    /// Nothing is thinned out, however old.
    pub keep_all: bool,
}

impl FileLayout {
    /// Time to write the file anew?
    pub fn tidy_due(&self) -> bool {
        self.dead >= TIDY_AFTER.max(self.len / 4)
    }

    /// The same when the document is closed (owner, 24 Dec 2026: from a
    /// tenth of the file on; writing a big file anew each time wears the disk).
    pub fn tidy_due_on_close(&self) -> bool {
        self.dead > 0 && self.dead >= self.len / 10
    }
}

/// The pages' drawings in a file: by what they draw (`page_key`), the
/// stream and its size.
pub(crate) type PageStreams = BTreeMap<(u64, u64, u64), (ObjectId, u64)>;

/// Names a page's drawing by its bytes (two sums made differently, and the
/// length: never the same for two drawings).
pub(crate) fn page_key(content: &[u8]) -> (u64, u64, u64) {
    use std::hash::Hasher;
    let mut a = std::hash::DefaultHasher::new();
    a.write(content);
    let mut b = std::hash::DefaultHasher::new();
    b.write_u64(0x9E37_79B9_7F4A_7C15);
    b.write(content);
    (a.finish(), b.finish(), content.len() as u64)
}

/// What goes on from one save to the next in memory (`pdf_text::Kept`). It
/// says nothing about the file, so any two are the same.
#[derive(Clone, Default)]
pub struct KeptDrawings(std::sync::Arc<std::sync::Mutex<crate::pdf_text::Kept>>);

impl KeptDrawings {
    pub(crate) fn take(&self) -> crate::pdf_text::Kept {
        self.0.lock().map(|mut k| std::mem::take(&mut *k)).unwrap_or_default()
    }

    pub(crate) fn put(&self, kept: crate::pdf_text::Kept) {
        if let Ok(mut k) = self.0.lock() {
            *k = kept;
        }
    }
}

impl PartialEq for KeptDrawings {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for KeptDrawings {}

impl std::fmt::Debug for KeptDrawings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("KeptDrawings")
    }
}

/// What a save adds to the end of the file.
pub struct Update {
    /// The bytes to add.
    pub bytes: Vec<u8>,
    /// The file's layout afterwards.
    pub layout: FileLayout,
}

/// The bytes to add to a file with `layout` so that it holds `doc`.
pub fn update_bytes(doc: &Document, layout: &FileLayout) -> Result<Update> {
    let mut bytes = Vec::new();
    let written = Prepared::update(doc, layout)?.write(&mut bytes)?;
    Ok(Update { bytes, layout: written.layout })
}

/// A save worked out and ready to be written: a whole file, or what is added
/// to the end of one. Pictures are copied piece by piece while writing.
pub struct Prepared {
    built: crate::pdf::Built,
    /// The file it is added to (None: a whole file).
    before: Option<FileLayout>,
}

/// What `Prepared::write` wrote.
pub struct Written {
    /// The file's layout afterwards.
    pub layout: FileLayout,
    /// Where each stream's bytes land in the file (by object).
    pub streams: BTreeMap<ObjectId, crate::image::Span>,
    /// The history's packs among them, oldest first.
    pub packs: Vec<ObjectId>,
}

/// Counts the bytes going through it.
struct Counted<'a> {
    out: &'a mut dyn Write,
    at: u64,
}

impl Write for Counted<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let n = self.out.write(bytes)?;
        self.at += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.out.flush()
    }
}

impl Prepared {
    pub fn whole(doc: &Document) -> Result<Prepared> {
        Self::whole_with(doc, None)
    }

    /// A whole file with a version history (`carry` holds all of it).
    pub fn whole_with(doc: &Document, carry: Option<&crate::versions::Carry>) -> Result<Prepared> {
        Ok(Prepared { built: build(doc, None, carry)?, before: None })
    }

    pub fn update(doc: &Document, layout: &FileLayout) -> Result<Prepared> {
        Self::update_with(doc, layout, None)
    }

    /// `update`, also adding `carry` to the file's version history.
    pub fn update_with(doc: &Document, layout: &FileLayout, carry: Option<&crate::versions::Carry>) -> Result<Prepared> {
        Ok(Prepared { built: build(doc, Some(layout), carry)?, before: Some(layout.clone()) })
    }

    /// The editable data in it (uncompressed), for checking.
    pub fn json(&self) -> &[u8] {
        &self.built.json
    }

    /// Writes it; the same bytes every time.
    pub fn write(&self, out: &mut dyn Write) -> Result<Written> {
        self.write_with(out, LAST_PLACE)
    }

    fn write_with(&self, out: &mut dyn Write, last_place: u64) -> Result<Written> {
        let built = &self.built;
        let base = self.before.as_ref().map_or(0, |l| l.len);
        let Ended { len, table: xref, next_id, streams } = write_objects(&built.pdf, &built.later, self.before.as_ref().map(|l| (l.len, l.prev_xref)), out, last_place)?;
        let layout = FileLayout {
            len,
            prev_xref: xref,
            next_id,
            images: built.images.clone(),
            fonts: built.fonts.clone(),
            originals: built.originals.clone(),
            tail: (len - base).saturating_sub(built.blob_bytes),
            dead: self.before.as_ref().map_or(0, |l| l.dead + l.tail) + built.dropped,
            pages: built.pages.clone(),
            kept: built.kept.clone(),
            history: built.history,
        };
        Ok(Written { layout, streams, packs: built.packs.clone() })
    }
}

/// The biggest place the classic table can name (10 digits, about 10 GB).
/// With anything further on, the table is written in the newer form (a
/// "cross-reference stream", PDF 1.5 of 2003), whose places take 6 bytes
/// here: up to 281,000 GB, more than disks' file systems hold.
pub(crate) const LAST_PLACE: u64 = 9_999_999_999;

/// How a written file ends.
pub(crate) struct Ended {
    /// The file's length.
    pub len: u64,
    /// Where its newest table starts.
    pub table: u64,
    /// The first object number not used yet.
    pub next_id: u32,
    /// Where each stream's bytes are.
    pub streams: BTreeMap<ObjectId, crate::image::Span>,
}

/// Writes a whole PDF file, or (`before`: the file's length and its newest
/// table's place) what is added to the end of one, with the classic table
/// every PDF reader knows, as long as every place is up to `last_place`.
pub(crate) fn write_objects(
    pdf: &PdfDoc,
    later: &crate::pdf::LaterStreams,
    before: Option<(u64, u64)>,
    out: &mut dyn Write,
    last_place: u64,
) -> Result<Ended> {
    let mut out = Counted { out, at: before.map_or(0, |b| b.0) };
    // A second line of four bytes above 127 marks a file with binary parts.
    out.write_all(if before.is_some() { b"\n" } else { b"%PDF-1.7\n%\xBB\xAD\xC0\xDE\n" })?;
    // Every object's place (None: a number not in use).
    let mut offsets: Vec<(u32, Option<u64>)> = Vec::with_capacity(pdf.objects.len() + 1);
    if before.is_none() {
        offsets.push((0, None));
    }
    let mut streams = BTreeMap::new();
    let mut small = Vec::new();
    for (id, object) in &pdf.objects {
        if before.is_none() {
            // A whole file's table lists every number from 0 on.
            while let Some(&(last, _)) = offsets.last().filter(|l| l.0 + 1 < id.0) {
                offsets.push((last + 1, None));
            }
        }
        offsets.push((id.0, Some(out.at)));
        small.clear();
        writeln!(small, "{} {} obj", id.0, id.1)?;
        let Object::Stream(stream) = object else {
            write_object(&mut small, object)?;
            small.extend_from_slice(b"\nendobj\n");
            out.write_all(&small)?;
            continue;
        };
        let later = later.get(id);
        let len = later.map_or(stream.content.len() as u64, |l| l.len());
        write_dictionary(&mut small, &stream.dict, Some(len))?;
        small.extend_from_slice(b"\nstream\n");
        out.write_all(&small)?;
        let packed = stream.dict.get(b"Filter").ok().and_then(|f| f.as_name().ok()) == Some(b"FlateDecode".as_slice());
        streams.insert(*id, crate::image::Span { offset: out.at, len, packed });
        match later {
            Some(l) => l.write(&mut out)?,
            None => out.write_all(&stream.content)?,
        }
        out.write_all(b"\nendstream\nendobj\n")?;
    }
    let xref = out.at;
    let next_id = pdf.max_id + 1;
    let mut trailer = lopdf::Dictionary::new();
    trailer.set("Size", next_id as i64);
    trailer.set("Root", pdf.trailer.get(b"Root")?.clone());
    if let Ok(info) = pdf.trailer.get(b"Info") {
        trailer.set("Info", info.clone());
    }
    if let Some((_, table)) = before {
        trailer.set("Prev", table as i64);
    }
    if xref > last_place {
        // The table is an object of its own, listed in itself.
        offsets.push((next_id, Some(xref)));
        let mut index: Vec<Object> = Vec::new();
        let mut places = Vec::with_capacity(offsets.len() * 9);
        for (k, &(id, offset)) in offsets.iter().enumerate() {
            if k == 0 || offsets[k - 1].0 + 1 != id {
                let run = offsets[k..].iter().zip(id..).take_while(|(o, id)| o.0 == *id).count();
                index.push((id as i64).into());
                index.push((run as i64).into());
            }
            places.push(offset.is_some() as u8);
            places.extend_from_slice(&offset.unwrap_or(0).to_be_bytes()[2..]);
            places.extend_from_slice(&if offset.is_some() { 0u16 } else { u16::MAX }.to_be_bytes());
        }
        trailer.set("Type", Object::Name(b"XRef".to_vec()));
        trailer.set("Size", next_id as i64 + 1);
        trailer.set("Index", index);
        trailer.set("W", vec![1.into(), 6.into(), 2.into()]);
        let mut end = format!("{next_id} 0 obj\n").into_bytes();
        write_dictionary(&mut end, &trailer, Some(places.len() as u64))?;
        end.extend_from_slice(b"\nstream\n");
        end.extend_from_slice(&places);
        write!(end, "\nendstream\nendobj\nstartxref\n{xref}\n%%EOF\n")?;
        out.write_all(&end)?;
        return Ok(Ended { len: out.at, table: xref, next_id: next_id + 1, streams });
    }
    let mut end = b"xref\n".to_vec();
    // Subsections of consecutive object numbers; each entry is exactly 20 bytes.
    let mut i = 0;
    while i < offsets.len() {
        let mut j = i + 1;
        while j < offsets.len() && offsets[j].0 == offsets[j - 1].0 + 1 {
            j += 1;
        }
        writeln!(end, "{} {}", offsets[i].0, j - i)?;
        for (_, offset) in &offsets[i..j] {
            match offset {
                Some(offset) => writeln!(end, "{offset:010} 00000 n ")?,
                None => writeln!(end, "0000000000 65535 f ")?,
            }
        }
        i = j;
    }
    end.extend_from_slice(b"trailer\n");
    write_object(&mut end, &Object::Dictionary(trailer))?;
    write!(end, "\nstartxref\n{xref}\n%%EOF\n")?;
    out.write_all(&end)?;
    Ok(Ended { len: out.at, table: xref, next_id, streams })
}

/// One PDF object in the file's own syntax (ISO 32000, 7.3). Strings are
/// written in hexadecimal form (same meaning, nothing to escape).
fn write_object(out: &mut Vec<u8>, object: &Object) -> std::io::Result<()> {
    match object {
        Object::Null => out.extend_from_slice(b"null"),
        Object::Boolean(b) => out.extend_from_slice(if *b { b"true" } else { b"false" }),
        Object::Integer(i) => write!(out, "{i}")?,
        Object::Real(r) => write!(out, "{r}")?,
        Object::Name(name) => write_name(out, name),
        Object::String(bytes, _) => {
            out.push(b'<');
            for b in bytes {
                write!(out, "{b:02X}")?;
            }
            out.push(b'>');
        }
        Object::Array(items) => {
            out.push(b'[');
            for (k, item) in items.iter().enumerate() {
                if k > 0 {
                    out.push(b' ');
                }
                write_object(out, item)?;
            }
            out.push(b']');
        }
        Object::Dictionary(d) => write_dictionary(out, d, None)?,
        Object::Stream(stream) => {
            write_dictionary(out, &stream.dict, Some(stream.content.len() as u64))?;
            out.extend_from_slice(b"\nstream\n");
            out.extend_from_slice(&stream.content);
            out.extend_from_slice(b"\nendstream");
        }
        Object::Reference(id) => write!(out, "{} {} R", id.0, id.1)?,
    }
    Ok(())
}

/// A dictionary; for a stream, `length` replaces any /Length it holds.
fn write_dictionary(out: &mut Vec<u8>, d: &lopdf::Dictionary, length: Option<u64>) -> std::io::Result<()> {
    out.extend_from_slice(b"<<");
    for (key, value) in d.iter() {
        if length.is_some() && key.as_slice() == b"Length" {
            continue;
        }
        write_name(out, key);
        out.push(b' ');
        write_object(out, value)?;
    }
    if let Some(n) = length {
        write!(out, "/Length {n}")?;
    }
    out.extend_from_slice(b">>");
    Ok(())
}

/// A name: characters outside ! to ~ and the delimiters written as #xx.
fn write_name(out: &mut Vec<u8>, name: &[u8]) {
    out.push(b'/');
    for &b in name {
        if b"()<>[]{}/%#".contains(&b) || !(33..=126).contains(&b) {
            out.extend_from_slice(format!("#{b:02X}").as_bytes());
        } else {
            out.push(b);
        }
    }
}

/// Where the newest cross-reference table starts (the number after the
/// last "startxref").
pub fn startxref(bytes: &[u8]) -> Option<u64> {
    let from = bytes.len().saturating_sub(1024);
    let tail = &bytes[from..];
    let at = tail.windows(9).rposition(|w| w == b"startxref")?;
    let rest = std::str::from_utf8(&tail[at + 9..]).ok()?;
    rest.split_whitespace().next()?.parse().ok()
}

/// The layout of a working file just read (pictures by their keys, font
/// files by `fonts`: font key -> object). Everything that is not a picture
/// or font file counts as the newest small parts.
pub(crate) fn layout_of(pdf: &PdfDoc, places: &crate::light::Places, mut fonts: BTreeMap<String, ObjectId>, packs: &[ObjectId], history: Option<HistoryIn>) -> FileLayout {
    let mut images = BTreeMap::new();
    for (id, object) in &pdf.objects {
        let Ok(stream) = object.as_stream() else { continue };
        let Ok(key) = stream.dict.get(b"DesignAppImage").and_then(|k| k.as_str()) else { continue };
        let mask = stream.dict.get(b"SMask").ok().and_then(|r| r.as_reference().ok());
        images.insert(String::from_utf8_lossy(key).to_string(), (*id, mask));
    }
    // (And the see-through channels made for photos, `clear`.)
    for (id, object) in &pdf.objects {
        let Ok(stream) = object.as_stream() else { continue };
        if let Ok(key) = stream.dict.get(b"DesignAppClear").and_then(|k| k.as_str()) {
            images.insert(String::from_utf8_lossy(key).to_string(), (*id, None));
        }
    }
    let mut originals = BTreeMap::new();
    for (id, object) in &pdf.objects {
        let Ok(stream) = object.as_stream() else { continue };
        let Ok(key) = stream.dict.get(b"DesignAppOriginal").and_then(|k| k.as_str()) else { continue };
        originals.insert(String::from_utf8_lossy(key).to_string(), *id);
    }
    // Every save writes all the small parts anew: those before the newest
    // save are replaced ones. (Pictures and whole fonts are written once.)
    // (The pages' whole fonts too; an attached file can serve as one.)
    let mut font_streams: std::collections::BTreeSet<ObjectId> = fonts.values().copied().collect();
    for (key, id, file) in crate::pdf_text::whole_fonts(pdf) {
        fonts.insert(key, id);
        font_streams.extend(file);
    }
    let blob_ids = images.values().flat_map(|&(a, b)| [Some(a), b]).flatten().chain(font_streams).chain(originals.values().copied());
    // The pictures' colour profiles are written once too.
    let profiles = pdf.objects.iter().filter(|(_, o)| o.as_stream().is_ok_and(|s| s.dict.has(b"N") && !s.dict.has(b"Type"))).map(|(id, _)| *id);
    let blob_ids = blob_ids.chain(profiles).chain(packs.iter().copied());
    let (mut blob_bytes, mut older_blobs) = (0, 0);
    for id in blob_ids {
        let size = places.left_out.get(&id.0).map(|s| s.1);
        let size = size.or_else(|| Some(pdf.get_object(id).ok()?.as_stream().ok()?.content.len() as u64)).unwrap_or(0);
        blob_bytes += size;
        if places.objects.get(&id.0).is_some_and(|&at| at < places.before) {
            older_blobs += size;
        }
    }
    // The pages' drawings: those of the newest version, wherever they are.
    let mut pages = PageStreams::new();
    for page in pdf.get_pages().values() {
        let id = pdf.get_dictionary(*page).ok().and_then(|p| p.get(b"Contents").ok()?.as_reference().ok());
        let Some((id, stream)) = id.and_then(|id| Some((id, pdf.get_object(id).ok()?.as_stream().ok()?))) else { continue };
        let size = stream.content.len() as u64;
        let key = match stream.dict.has(b"Filter") {
            true => stream.decompressed_content().map(|c| page_key(&c)),
            false => Ok(page_key(&stream.content)),
        };
        let Ok(key) = key else { continue };
        if pages.insert(key, (id, size)).is_none() {
            blob_bytes += size;
            if places.objects.get(&id.0).is_some_and(|&at| at < places.before) {
                older_blobs += size;
            }
        }
    }
    let dead = places.before.saturating_sub(older_blobs);
    let max_id = pdf.max_id.max(pdf.trailer.get(b"Size").ok().and_then(|s| s.as_i64().ok()).unwrap_or(0).saturating_sub(1) as u32);
    FileLayout {
        len: places.len,
        prev_xref: places.xref,
        next_id: max_id + 1,
        images,
        fonts,
        originals,
        tail: places.len.saturating_sub(blob_bytes + dead),
        dead,
        pages,
        kept: KeptDrawings::default(),
        history,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::ImageData;
    use crate::model::{BoxShape, ImageFill, ImageMode, Object as DocObject, ObjectKind, Style};
    use crate::units::Length;

    fn with_picture() -> Document {
        let mut doc = Document::sample_pages(1);
        let data = ImageData::Pixels { width: 64, height: 32, look: crate::image::Look::plain(3), data: (0..64 * 32 * 3).map(|i| (i * 7 % 251) as u8).collect(), alpha: None };
        let key = doc.add_image(data);
        let id = doc.new_id();
        let style = Style { fill: None, stroke: None, image: Some(ImageFill { image: key, mode: ImageMode::Fill, crop: None, tile_width: None, clear: None }) };
        let kind = ObjectKind::Rect(BoxShape { turn: Default::default(), x: Length::from_mm(10.0), y: Length::from_mm(10.0), width: Length::from_mm(64.0), height: Length::from_mm(32.0), corner: Default::default(), style });
        doc.pages[0].objects.push(DocObject::new(id, kind));
        doc
    }

    #[test]
    fn a_file_is_tidied_at_10_mb_or_a_quarter_of_it_whichever_is_more() {
        const MB: u64 = 1024 * 1024;
        let (_, layout) = crate::pdf::to_pdf_with_layout(&Document::sample()).unwrap();
        let due = |len: u64, dead: u64| FileLayout { len: len * MB, dead: dead * MB, ..layout.clone() }.tidy_due();
        assert!(!due(20, 9) && due(20, 10));
        let on_close = |len: u64, dead: u64| FileLayout { len, dead, ..layout.clone() }.tidy_due_on_close();
        assert!(!on_close(1000, 99) && on_close(1000, 100) && !on_close(5, 0));
        assert!(!due(1500, 374) && due(1500, 375));
    }

    #[test]
    fn added_saves_open_as_the_newest_version_and_never_repeat_pictures() {
        let mut doc = with_picture();
        let (mut file, mut layout) = crate::pdf::to_pdf_with_layout(&doc).unwrap();
        let first_len = file.len();
        for step in 0..5 {
            // Move the picture a little: a small change.
            if let ObjectKind::Rect(r) = &mut doc.pages[0].objects.last_mut().unwrap().kind {
                r.x = Length::from_mm(20.0 + step as f64);
            }
            let update = update_bytes(&doc, &layout).unwrap();
            assert_eq!(update.layout.len as usize, file.len() + update.bytes.len());
            // The picture is not written again: the added part is small.
            assert!(update.bytes.len() < 8 * 1024, "added {} bytes", update.bytes.len());
            file.extend_from_slice(&update.bytes);
            layout = update.layout;
            let loaded = crate::load::from_pdf_bytes_checked(&file).unwrap();
            assert_eq!(loaded.status, crate::load::ContentStatus::Unchanged);
            let mut back = loaded.document;
            assert_eq!(back.image_data, doc.image_data);
            back.image_data.clear();
            back.font_data.clear();
            let mut mine = doc.clone();
            mine.image_data.clear();
            mine.font_data.clear();
            assert_eq!(back, mine);
            // Reading the file again gives the same layout to go on from.
            let again = loaded.layout.unwrap();
            assert_eq!((again.len, again.prev_xref, again.images.clone()), (layout.len, layout.prev_xref, layout.images.clone()));
        }
        assert!(layout.dead > 0 && file.len() > first_len);
    }

    /// The pages' whole fonts are in the file once: a later save adds only
    /// what changed, also after opening the file again.
    #[test]
    fn whole_fonts_are_written_once() {
        let mut doc = crate::text::sample_document();
        let (mut file, layout) = crate::pdf::to_pdf_with_layout(&doc).unwrap();
        let mut from = layout;
        for save in 0..3 {
            doc.pages[0].objects[0].name = Some(format!("save {save}"));
            let update = update_bytes(&doc, &from).unwrap();
            assert!(update.bytes.len() < 40 * 1024, "save {save} added {} bytes", update.bytes.len());
            file.extend(&update.bytes);
            let back = crate::load::from_pdf_bytes_checked(&file).unwrap();
            assert_eq!(back.status, crate::load::ContentStatus::Unchanged);
            let read = back.layout.unwrap();
            assert_eq!(read.fonts, update.layout.fonts);
            assert_eq!(read.fonts.keys().filter(|k| k.starts_with("page:")).count(), 5);
            // (Little counts as replaced: the fonts are still in use.)
            assert!(read.dead < 200 * 1024 && update.layout.dead < 200 * 1024, "{} {}", read.dead, update.layout.dead);
            from = read;
        }
    }

    #[test]
    fn the_end_of_the_file_points_to_the_newest_table() {
        let doc = with_picture();
        let (file, layout) = crate::pdf::to_pdf_with_layout(&doc).unwrap();
        assert_eq!(startxref(&file), Some(layout.prev_xref));
        assert!(file[layout.prev_xref as usize..].starts_with(b"xref"));
    }

    /// The table's newer form (used past 10 GB), in a whole file and on top
    /// of a classic one: read the same by us and by the PDF library.
    #[test]
    fn the_newer_table_form_reads_back_the_same() {
        let dir = std::env::temp_dir().join(format!("designapp-xref-stream-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.pdf");
        for first_limit in [0, LAST_PLACE] {
            let mut doc = with_picture();
            let mut bytes = Vec::new();
            let mut written = Prepared::whole(&doc).unwrap().write_with(&mut bytes, first_limit).unwrap();
            for save in 0..3 {
                std::fs::write(&path, &bytes).unwrap();
                assert_eq!(written.layout.len, bytes.len() as u64);
                let light = crate::file::open_checked_from_path(&path).unwrap();
                assert_eq!((light.status, light.recovered), (crate::load::ContentStatus::Unchanged, false), "save {save}");
                let layout = light.layout.expect("saves can be added");
                assert_eq!((layout.next_id, layout.prev_xref, &layout.images), (written.layout.next_id, written.layout.prev_xref, &written.layout.images));
                let whole = crate::load::from_pdf_bytes(&bytes).unwrap();
                assert!(light.document == doc && whole == doc, "save {save}");
                doc.pages[0].objects[0] = {
                    let mut o = doc.pages[0].objects[0].clone();
                    o.name = Some(format!("save {save}"));
                    o
                };
                written = Prepared::update(&doc, &written.layout).unwrap().write_with(&mut bytes, 0).unwrap();
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A file of 11 GB (nearly all of it a gap that takes no room on the
    /// disk): saved into, opened, and opened again after a save cut off
    /// halfway, all without reading it whole.
    #[test]
    #[cfg(target_os = "linux")]
    fn files_over_10_gb_are_saved_opened_and_recovered() {
        use crate::file::{append_and_check, open_checked_from_path, save_whole_with_layout};
        const GB: u64 = 1_000_000_000;
        let dir = std::env::temp_dir().join(format!("designapp-11-gb-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("big.pdf");
        let mut doc = with_picture();
        let mut layout = save_whole_with_layout(&doc, &path).unwrap();
        layout.len = 11 * GB;
        let resize = |len: u64| std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_len(len).unwrap();
        resize(layout.len);
        let mut versions = Vec::new();
        for save in 0..2 {
            doc.pages[0].objects[0].name = Some(format!("save {save}"));
            layout = append_and_check(&path, layout.len, &Prepared::update(&doc, &layout).unwrap()).unwrap().layout;
            let back = open_checked_from_path(&path).unwrap();
            assert!(back.document == doc && !back.recovered && layout.prev_xref > LAST_PLACE);
            assert_eq!(back.layout.unwrap().next_id, layout.next_id);
            for (key, data) in &back.document.image_data {
                assert_eq!(data.in_memory().unwrap().key(), *key);
            }
            versions.push((doc.clone(), layout.len));
        }
        // The second save cut off: at its very end, and in its middle.
        for cut in [layout.len - 3, (versions[0].1 + layout.len) / 2] {
            resize(cut);
            let back = open_checked_from_path(&path).unwrap();
            assert!(back.recovered && back.layout.is_none() && back.document == versions[0].0);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_save_writes_only_the_pages_that_changed() {
        use crate::edit::Command;
        let mut doc = Document::sample_pages(6);
        let (mut file, layout) = crate::pdf::to_pdf_with_layout(&doc).unwrap();
        let first: Vec<_> = layout.pages.values().map(|v| v.0).collect();
        let page = doc.pages[3].objects[0].id;
        Command::Move { ids: vec![page], dx: crate::units::Length::from_mm(1.0), dy: crate::units::Length::from_mm(0.0) }.apply(&mut doc).unwrap();
        let update = update_bytes(&doc, &layout).unwrap();
        file.extend(&update.bytes);
        assert_eq!(update.layout.pages.values().filter(|v| first.contains(&v.0)).count(), 5, "one of six is new");
        let back = crate::load::from_pdf_bytes_checked(&file).unwrap();
        assert_eq!(back.status, crate::load::ContentStatus::Unchanged);
        // Opened again it knows the drawings, so nothing is written twice.
        let layout = back.layout.unwrap();
        assert_eq!(layout.pages, update.layout.pages);
        let again = update_bytes(&back.document, &layout).unwrap();
        assert_eq!(again.layout.pages, layout.pages);
        assert!(again.layout.dead >= layout.dead);
    }
}
