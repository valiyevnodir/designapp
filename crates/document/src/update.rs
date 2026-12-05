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
//! up to `TIDY_AFTER` bytes, or when the document is closed, the file is
//! written anew in full ("tidying up").

use crate::model::Document;
use crate::pdf::{build, Result};
use lopdf::{Document as PdfDoc, Object};
/// A PDF object's number and generation.
pub use lopdf::ObjectId;
use std::collections::BTreeMap;
use std::io::Write;

/// Tidy up once the replaced parts add up to this many bytes (owner, 29 Nov 2026).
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
    /// The whole font files in the file (by font key).
    pub fonts: BTreeMap<String, ObjectId>,
    /// The pictures' original files in the file (by picture key, Step 15e-2).
    pub originals: BTreeMap<String, ObjectId>,
    /// About how many bytes the newest small parts take (they become dead
    /// with the next save).
    pub tail: u64,
    /// About how many bytes of replaced parts the file carries.
    pub dead: u64,
}

impl FileLayout {
    /// Time to write the file anew?
    pub fn tidy_due(&self) -> bool {
        self.dead >= TIDY_AFTER
    }
}

/// What a save adds to the end of the file.
pub struct Update {
    /// The bytes to add.
    pub bytes: Vec<u8>,
    /// The file's layout afterwards.
    pub layout: FileLayout,
    /// The editable data written (uncompressed), for checking.
    pub json: Vec<u8>,
    /// Where each stream's bytes land in the file (by object).
    pub streams: BTreeMap<ObjectId, crate::image::Span>,
}

/// The bytes to add to a file with `layout` so that it holds `doc`.
pub fn update_bytes(doc: &Document, layout: &FileLayout) -> Result<Update> {
    let built = build(doc, Some(layout))?;
    let base = layout.len;
    let mut out: Vec<u8> = b"\n".to_vec();
    let mut offsets: Vec<(u32, u64)> = Vec::with_capacity(built.pdf.objects.len());
    let mut streams = BTreeMap::new();
    for (id, object) in &built.pdf.objects {
        offsets.push((id.0, base + out.len() as u64));
        writeln!(out, "{} {} obj", id.0, id.1)?;
        let start = out.len();
        write_object(&mut out, object)?;
        if let Object::Stream(stream) = object {
            // The content is the last thing written for a stream, before "\nendstream".
            let end = out.len() - b"\nendstream".len();
            let len = stream.content.len() as u64;
            debug_assert!(end - start >= stream.content.len());
            let packed = stream.dict.get(b"Filter").ok().and_then(|f| f.as_name().ok()) == Some(b"FlateDecode".as_slice());
            streams.insert(*id, crate::image::Span { offset: base + end as u64 - len, len, packed });
        }
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = base + out.len() as u64;
    out.extend_from_slice(b"xref\n");
    // Subsections of consecutive object numbers; each entry is exactly 20 bytes.
    let mut i = 0;
    while i < offsets.len() {
        let mut j = i + 1;
        while j < offsets.len() && offsets[j].0 == offsets[j - 1].0 + 1 {
            j += 1;
        }
        writeln!(out, "{} {}", offsets[i].0, j - i)?;
        for &(_, offset) in &offsets[i..j] {
            writeln!(out, "{offset:010} 00000 n ")?;
        }
        i = j;
    }
    let next_id = built.pdf.max_id + 1;
    let root = built.pdf.trailer.get(b"Root")?.clone();
    let mut trailer = lopdf::Dictionary::new();
    trailer.set("Size", next_id as i64);
    trailer.set("Root", root);
    trailer.set("Prev", layout.prev_xref as i64);
    out.extend_from_slice(b"trailer\n");
    write_object(&mut out, &Object::Dictionary(trailer))?;
    write!(out, "\nstartxref\n{xref}\n%%EOF\n")?;
    let len = base + out.len() as u64;
    let new_layout = FileLayout {
        len,
        prev_xref: xref,
        next_id,
        images: built.images,
        fonts: built.fonts,
        originals: built.originals,
        tail: (out.len() as u64).saturating_sub(built.blob_bytes),
        dead: layout.dead + layout.tail,
    };
    Ok(Update { bytes: out, layout: new_layout, json: built.json, streams })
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
            write_dictionary(out, &stream.dict, Some(stream.content.len()))?;
            out.extend_from_slice(b"\nstream\n");
            out.extend_from_slice(&stream.content);
            out.extend_from_slice(b"\nendstream");
        }
        Object::Reference(id) => write!(out, "{} {} R", id.0, id.1)?,
    }
    Ok(())
}

/// A dictionary; for a stream, `length` replaces any /Length it holds.
fn write_dictionary(out: &mut Vec<u8>, d: &lopdf::Dictionary, length: Option<usize>) -> std::io::Result<()> {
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
pub(crate) fn layout_of(pdf: &PdfDoc, bytes: &[u8], fonts: BTreeMap<String, ObjectId>) -> Option<FileLayout> {
    let prev_xref = startxref(bytes)?;
    // Only files ending in a classic table (files saved before Step 15d-1
    // used the newer stream form): the first save writes those anew.
    if !bytes.get(prev_xref as usize..).is_some_and(|b| b.starts_with(b"xref")) {
        return None;
    }
    let mut images = BTreeMap::new();
    for (id, object) in &pdf.objects {
        let Ok(stream) = object.as_stream() else { continue };
        let Ok(key) = stream.dict.get(b"DesignAppImage").and_then(|k| k.as_str()) else { continue };
        let mask = stream.dict.get(b"SMask").ok().and_then(|r| r.as_reference().ok());
        images.insert(String::from_utf8_lossy(key).to_string(), (*id, mask));
    }
    let mut originals = BTreeMap::new();
    for (id, object) in &pdf.objects {
        let Ok(stream) = object.as_stream() else { continue };
        let Ok(key) = stream.dict.get(b"DesignAppOriginal").and_then(|k| k.as_str()) else { continue };
        originals.insert(String::from_utf8_lossy(key).to_string(), *id);
    }
    // Each object's size on disk: up to the next object (or the end).
    let mut starts: Vec<(u64, u32)> = pdf
        .reference_table
        .entries
        .iter()
        .filter_map(|(&id, e)| match e {
            lopdf::xref::XrefEntry::Normal { offset, .. } => Some((*offset as u64, id)),
            _ => None,
        })
        .collect();
    starts.sort();
    let mut size = BTreeMap::new();
    for (k, &(offset, id)) in starts.iter().enumerate() {
        let end = starts.get(k + 1).map_or(bytes.len() as u64, |n| n.0);
        size.insert(id, end.saturating_sub(offset));
    }
    let blob_ids = images.values().flat_map(|&(a, b)| [Some(a), b]).flatten().chain(fonts.values().copied()).chain(originals.values().copied());
    let blob_bytes: u64 = blob_ids.map(|id: ObjectId| size.get(&id.0).copied().unwrap_or(0)).sum();
    let max_id = pdf.max_id.max(pdf.trailer.get(b"Size").ok().and_then(|s| s.as_i64().ok()).unwrap_or(0).saturating_sub(1) as u32);
    Some(FileLayout {
        len: bytes.len() as u64,
        prev_xref,
        next_id: max_id + 1,
        images,
        fonts,
        originals,
        tail: (bytes.len() as u64).saturating_sub(blob_bytes),
        dead: 0,
    })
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
        let style = Style { fill: None, stroke: None, image: Some(ImageFill { image: key, mode: ImageMode::Fill, crop: None, tile_width: None }) };
        let kind = ObjectKind::Rect(BoxShape { turn: Default::default(), x: Length::from_mm(10.0), y: Length::from_mm(10.0), width: Length::from_mm(64.0), height: Length::from_mm(32.0), corner: Default::default(), style });
        doc.pages[0].objects.push(DocObject::new(id, kind));
        doc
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

    #[test]
    fn the_end_of_the_file_points_to_the_newest_table() {
        let doc = with_picture();
        let (file, layout) = crate::pdf::to_pdf_with_layout(&doc).unwrap();
        assert_eq!(startxref(&file), Some(layout.prev_xref));
        assert!(file[layout.prev_xref as usize..].starts_with(b"xref"));
    }
}
