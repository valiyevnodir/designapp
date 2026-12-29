//! Reading a working file without its pictures: what opening needs is small,
//! the pictures (nearly all of a big file) stay on the disk and only their
//! places are noted.
//!
//! The file's current objects are copied one after another into a small PDF
//! in memory, with its own table; each picture's stream is made empty in it.
//! `Places` keeps where everything really is in the file.

use crate::image::OpenFile;
use std::collections::BTreeMap;
use std::io::{self, Write};

/// Streams shorter than this are simply read.
const SMALL: u64 = 1024;
/// A picture's dictionary fits in this many bytes (a palette takes up to 1.6 KB).
const HEAD: u64 = 8192;

/// Where the parts of a file on disk are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Places {
    /// The file's length.
    pub len: u64,
    /// Where its newest cross-reference table starts.
    pub xref: u64,
    /// Where the table before that starts (0: there is none). What the newest
    /// save wrote lies after it.
    pub before: u64,
    /// Where each object starts (by number).
    pub objects: BTreeMap<u32, u64>,
    /// The streams that were not read (by object number): offset and length.
    pub left_out: BTreeMap<u32, (u64, u64)>,
}

pub(crate) struct LightFile {
    /// The small PDF.
    pub bytes: Vec<u8>,
    pub places: Places,
}

/// None: not in the plain form DesignApp writes, or anything after its end
/// (a save cut off halfway): it must be read whole.
pub(crate) fn read(file: &OpenFile) -> io::Result<Option<LightFile>> {
    read_until(file, file.len()?)
}

/// The ends of versions ("%%EOF") in a file, newest first: where each one
/// ends. Read 1 MB at a time, so also a huge file is no problem.
pub(crate) fn ends(file: &OpenFile) -> io::Result<impl Iterator<Item = u64> + '_> {
    let mut from = file.len()?;
    let mut found: Vec<u64> = Vec::new();
    Ok(std::iter::from_fn(move || loop {
        if let Some(end) = found.pop() {
            return Some(end);
        }
        if from == 0 {
            return None;
        }
        // 4 bytes more: a mark lying across two parts.
        let to = from;
        from = from.saturating_sub(1 << 20);
        let part = file.read_at(from, (to - from + 4).min(file.len().ok()? - from)).ok()?;
        found = part.windows(5).enumerate().filter(|(_, w)| *w == b"%%EOF").map(|(at, _)| from + at as u64 + 5).collect();
    }))
}

/// The table that the classic table at the start of `table` points back to.
pub(crate) fn table_before(table: &[u8]) -> Option<u64> {
    let end = table.windows(9).position(|w| w == b"startxref")?;
    let trailer = table[..end].windows(7).rposition(|w| w == b"trailer")?;
    entry(std::str::from_utf8(&table[trailer..end]).ok()?, "/Prev")?.parse().ok()
}

/// Only white space from `at` to the file's end?
pub(crate) fn nothing_after(file: &OpenFile, at: u64) -> bool {
    let rest = file.len().unwrap_or(0).saturating_sub(at);
    rest <= 1024 && file.read_at(at, rest).is_ok_and(|b| b.iter().all(u8::is_ascii_whitespace))
}

/// Does the file's newest table start like one (perhaps another program's)?
pub(crate) fn has_table(file: &OpenFile) -> bool {
    let start = || {
        let len = file.len().ok()?;
        let from = len.saturating_sub(1024);
        let at = crate::update::startxref(&file.read_at(from, len - from).ok()?).filter(|&at| at < len)?;
        file.read_at(at, 24.min(len - at)).ok()
    };
    start().is_some_and(|b| b.starts_with(b"xref") || b.windows(4).any(|w| w == b" obj"))
}

/// `read` of the file as it was when it was `len` bytes long.
pub(crate) fn read_until(file: &OpenFile, len: u64) -> io::Result<Option<LightFile>> {
    let Some(tables) = Tables::read(file, len)? else { return Ok(None) };
    let mut objects = BTreeMap::new();
    let mut left_out = BTreeMap::new();
    let mut bytes = b"%PDF-1.7\n%\xBB\xAD\xC0\xDE\n".to_vec();
    let mut table = Vec::new();
    for (&id, entry) in &tables.entries {
        let &Some(start) = entry else { continue };
        // An object reaches at most to the next one, or to a table.
        let end = tables.edges.range(start + 1..).next().copied().unwrap_or(len);
        objects.insert(id, start);
        writeln!(table, "{id} 1\n{:010} 00000 n ", bytes.len())?;
        if end - start >= SMALL {
            let head = file.read_at(start, HEAD.min(end - start))?;
            if let Some((length_at, data_at, data_len)) = picture_stream(&head) {
                let after = start + data_at as u64 + data_len;
                // Its bytes really end there (else its length is wrong: read it).
                if after < end && file.read_at(after, 32.min(end - after))?.trim_ascii_start().starts_with(b"endstream") {
                    left_out.insert(id, (start + data_at as u64, data_len));
                    bytes.extend_from_slice(&head[..length_at.start]);
                    bytes.push(b'0');
                    bytes.extend_from_slice(&head[length_at.end..data_at]);
                    bytes.extend_from_slice(b"\nendstream\nendobj\n");
                    continue;
                }
            }
        }
        bytes.extend_from_slice(&file.read_at(start, end - start)?);
        bytes.push(b'\n');
    }
    let xref = bytes.len();
    bytes.extend_from_slice(b"xref\n0 1\n0000000000 65535 f \n");
    bytes.extend_from_slice(&table);
    bytes.extend_from_slice(&tables.trailer);
    write!(bytes, "\nstartxref\n{xref}\n%%EOF\n")?;
    Ok(Some(LightFile { bytes, places: Places { len, xref: tables.newest, before: tables.before, objects, left_out } }))
}

/// The cross-reference tables of a file: the newest and those it points
/// back to.
#[derive(Default)]
struct Tables {
    newest: u64,
    /// The table the newest one points back to (0: none).
    before: u64,
    /// Object number -> where its newest version starts (None: not in use).
    entries: BTreeMap<u32, Option<u64>>,
    /// Where any object or table starts.
    edges: std::collections::BTreeSet<u64>,
    /// The newest trailer, without its /Prev.
    trailer: Vec<u8>,
}

impl Tables {
    fn read(file: &OpenFile, len: u64) -> io::Result<Option<Tables>> {
        let tail_from = len.saturating_sub(1024);
        let tail = file.read_at(tail_from, len - tail_from)?;
        let ended = tail.windows(5).rposition(|w| w == b"%%EOF").is_some_and(|at| tail[at + 5..].iter().all(u8::is_ascii_whitespace));
        let Some(newest) = crate::update::startxref(&tail).filter(|_| ended) else { return Ok(None) };
        let mut all = Tables { newest, ..Tables::default() };
        let mut next = Some(newest);
        while let Some(at) = next {
            if at >= len || !all.edges.insert(at) {
                return Ok(None);
            }
            if !file.read_at(at, 4.min(len - at))?.starts_with(b"xref") {
                let Some((id, dict, data)) = stream_table(file, at, len)? else { return Ok(None) };
                let Some(before) = all.add_stream(id, &dict, &data, len) else { return Ok(None) };
                if at == newest {
                    all.before = before.unwrap_or(0);
                }
                next = before;
                continue;
            }
            // The table's length is not known before: read on until its end.
            let mut size = 64 * 1024;
            let text = loop {
                let part = file.read_at(at, size.min(len - at))?;
                match part.windows(9).position(|w| w == b"startxref") {
                    Some(end) => break part[..end].to_vec(),
                    None if size >= len - at => return Ok(None),
                    None => size *= 4,
                }
            };
            let Some(before) = all.add(&text, len) else { return Ok(None) };
            if at == newest {
                all.before = before.unwrap_or(0);
            }
            next = before;
        }
        Ok((!all.entries.is_empty()).then_some(all))
    }

    /// `add` for a table in the newer form.
    fn add_stream(&mut self, own: u32, dict: &[u8], data: &[u8], len: u64) -> Option<Option<u64>> {
        let dict = std::str::from_utf8(dict).ok()?;
        let numbers = |name: &str| -> Option<Vec<u64>> { entry(dict, name)?.trim_matches(['[', ']']).split_ascii_whitespace().map(|n| n.parse().ok()).collect() };
        let size = *numbers("/Size")?.first()?;
        let widths = numbers("/W")?;
        let [kind, place, generation] = widths[..] else { return None };
        if kind != 1 || place > 8 || generation > 8 {
            return None;
        }
        let mut rows = data.chunks_exact((kind + place + generation) as usize);
        let index = numbers("/Index").unwrap_or_else(|| vec![0, size]);
        // The table itself is not a part of the document.
        self.entries.entry(own).or_insert(None);
        for run in index.as_chunks::<2>().0 {
            for k in 0..run[1] {
                let row = rows.next()?;
                let number = |part: &[u8]| part.iter().fold(0u64, |v, &b| (v << 8) | b as u64);
                let offset = number(&row[1..1 + place as usize]);
                let place = match row[0] {
                    1 if offset < len && number(&row[1 + place as usize..]) == 0 => {
                        self.edges.insert(offset);
                        Some(offset)
                    }
                    0 => None,
                    _ => return None,
                };
                self.entries.entry(u32::try_from(run[0].checked_add(k)?).ok()?).or_insert(place);
            }
        }
        if self.trailer.is_empty() {
            let info = entry(dict, "/Info").map_or(String::new(), |i| format!("/Info {i}"));
            self.trailer = format!("trailer\n<</Size {size}/Root {}{info}>>", entry(dict, "/Root")?).into_bytes();
        }
        Some(match entry(dict, "/Prev") {
            Some(before) => Some(before.parse().ok()?),
            None => None,
        })
    }

    /// Adds one table (newer ones come first and win); gives the table
    /// before it. None: not a plain table.
    fn add(&mut self, text: &[u8], len: u64) -> Option<Option<u64>> {
        let trailer = text.windows(7).position(|w| w == b"trailer")?;
        let rest = &text[trailer..];
        let has = |name: &[u8]| rest.windows(name.len()).any(|w| w == name);
        if has(b"/Encrypt") || has(b"/XRefStm") {
            return None;
        }
        let mut words = std::str::from_utf8(&text[..trailer]).ok()?.split_ascii_whitespace();
        if words.next()? != "xref" {
            return None;
        }
        while let Some(first) = words.next() {
            let first: u32 = first.parse().ok()?;
            let count: u32 = words.next()?.parse().ok()?;
            for k in 0..count {
                let offset: u64 = words.next()?.parse().ok()?;
                let generation = words.next()?;
                let place = match words.next()? {
                    "n" if offset < len && generation.bytes().all(|b| b == b'0') => {
                        self.edges.insert(offset);
                        Some(offset)
                    }
                    "f" => None,
                    _ => return None,
                };
                self.entries.entry(first.checked_add(k)?).or_insert(place);
            }
        }
        let (own, before) = match rest.windows(5).position(|w| w == b"/Prev") {
            Some(at) => {
                let from = at + 5 + rest[at + 5..].iter().position(|b| !b.is_ascii_whitespace())?;
                let to = from + rest[from..].iter().position(|b| !b.is_ascii_digit())?;
                let before = std::str::from_utf8(&rest[from..to]).ok()?.parse().ok()?;
                ([&rest[..at], b" ", &rest[to..]].concat(), Some(before))
            }
            None => (rest.to_vec(), None),
        };
        if self.trailer.is_empty() {
            self.trailer = own;
        }
        Some(before)
    }
}

/// A table in the newer form (files over 10 GB): its object number, its
/// dictionary and its bytes. None: not one, or not as DesignApp writes it.
#[allow(clippy::type_complexity)]
fn stream_table(file: &OpenFile, at: u64, len: u64) -> io::Result<Option<(u32, Vec<u8>, Vec<u8>)>> {
    let mut size = 64 * 1024;
    let (head, data_at) = loop {
        let head = file.read_at(at, size.min(len - at))?;
        match stream_start(&head) {
            Some(data_at) => break (head, data_at),
            None if size >= len - at || size > 64 << 20 => return Ok(None),
            None => size *= 4,
        }
    };
    let parts = || {
        let text = std::str::from_utf8(&head[..data_at]).ok()?;
        let (number, rest) = text.split_once(' ')?;
        let dict = rest.strip_prefix("0 obj")?.trim_start();
        let ours = entry(dict, "/Type")?.starts_with("/XRef") && ["/Filter", "/Encrypt", "/XRefStm"].iter().all(|n| !dict.contains(n));
        let length: u64 = entry(dict, "/Length")?.parse().ok()?;
        (ours && length <= len - at - data_at as u64).then(|| Some((number.parse().ok()?, dict.as_bytes().to_vec(), length)))?
    };
    let Some((id, dict, length)) = parts() else { return Ok(None) };
    Ok(Some((id, dict, file.read_at(at + data_at as u64, length)?)))
}

/// A plain value (number, reference, list of numbers, name) in a dictionary.
fn entry<'a>(dict: &'a str, name: &str) -> Option<&'a str> {
    let at = dict.match_indices(name).map(|(i, _)| i + name.len()).find(|&i| !dict[i..].starts_with(|c: char| c.is_ascii_alphanumeric()))?;
    let value = dict[at..].trim_start();
    let end = value.char_indices().skip(1).find(|(_, c)| matches!(c, '/' | '>')).map_or(value.len(), |(i, _)| i);
    Some(value[..end].trim_end())
}

/// Is this the start of a picture (or a picture's original file, or a pack
/// of the version history) with its
/// length written in it? Where that number is, where the stream's bytes
/// start (both counted from the object's start), and the length.
fn picture_stream(head: &[u8]) -> Option<(std::ops::Range<usize>, usize, u64)> {
    let at = stream_start(head)?;
    let dict = &head[..at];
    let find = |name: &[u8]| {
        dict.windows(name.len() + 1).enumerate().filter(|(_, w)| &w[..name.len()] == name && !w[name.len()].is_ascii_alphanumeric()).map(|(i, _)| i + name.len()).collect::<Vec<_>>()
    };
    let is_picture = find(b"/Subtype").iter().any(|&i| dict[i..].trim_ascii_start().starts_with(b"/Image"));
    let is_pack = find(b"/Type").iter().any(|&i| dict[i..].trim_ascii_start().starts_with(b"/DesignAppVersions"));
    if !is_picture && !is_pack && find(b"/DesignAppOriginal").is_empty() {
        return None;
    }
    // Exactly one length, a plain number (not a reference "12 0 R").
    let [i] = find(b"/Length")[..] else { return None };
    let from = i + dict[i..].iter().position(|b| !b.is_ascii_whitespace())?;
    let n = dict[from..].iter().position(|b| !b.is_ascii_digit())?;
    let next = *dict[from + n..].trim_ascii_start().first()?;
    if n == 0 || (next != b'/' && next != b'>') {
        return None;
    }
    let length = std::str::from_utf8(&dict[from..from + n]).ok()?.parse().ok()?;
    Some((from..from + n, at, length))
}

/// Where a stream's bytes start: after the keyword "stream" and its line
/// end. (The keyword ends a line; "application/octet-stream" in an embedded
/// file's Subtype is not it: Step 15f-2.)
pub(crate) fn stream_start(object: &[u8]) -> Option<usize> {
    let mut at = object.windows(7).position(|w| &w[..6] == b"stream" && matches!(w[6], b'\r' | b'\n'))? + 6;
    if object.get(at) == Some(&b'\r') {
        at += 1;
    }
    if object.get(at) == Some(&b'\n') {
        at += 1;
    }
    Some(at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::{ImageData, Look};
    use crate::model::Document;

    /// A document with two pictures (one see-through) and an original file.
    fn with_pictures() -> Document {
        let mut doc = Document::sample_pages(2);
        for k in 0..2u32 {
            let noise = |n: usize, by: u32| (0..n as u32).map(|i| ((i + by).wrapping_mul(2654435761) >> 24) as u8).collect::<Vec<u8>>();
            let picture = ImageData::Pixels { width: 60, height: 50, look: Look::plain(3), data: noise(9000, k), alpha: (k == 1).then(|| noise(3000, 7)) };
            let image = doc.add_image(picture);
            if k == 0 {
                doc.originals.insert(image.clone(), std::sync::Arc::new(crate::image::Original::new("a (1).webp".into(), std::sync::Arc::new(noise(5000, 9)))));
            }
            let mm = crate::units::Length::from_mm;
            let style = crate::model::Style { image: Some(crate::model::ImageFill { image, mode: crate::model::ImageMode::Fill, crop: None, tile_width: None, clear: None }), fill: None, stroke: None };
            let shape = crate::model::BoxShape { turn: Default::default(), x: mm(1.0), y: mm(1.0), width: mm(9.0), height: mm(9.0), corner: Default::default(), style };
            let id = doc.new_id();
            doc.pages[k as usize].objects.push(crate::model::Object::new(id, crate::model::ObjectKind::Rect(shape)));
        }
        doc
    }

    #[test]
    fn reading_without_pictures_gives_the_same_as_reading_everything() {
        let dir = std::env::temp_dir().join(format!("designapp-light-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.pdf");
        let mut doc = with_pictures();
        let mut layout = crate::file::save_whole_with_layout(&doc, &path).unwrap();
        // Also with later saves added to the end.
        for save in 0..3 {
            let file = OpenFile::open(&path).unwrap();
            let whole = std::fs::read(&path).unwrap();
            let light = read(&file).unwrap().expect("our own form");
            assert_eq!(light.places.left_out.len(), 4, "two pictures, a see-through channel, an original file");
            let left_out: u64 = light.places.left_out.values().map(|s| s.1).sum();
            assert!(light.bytes.len() as u64 + left_out < whole.len() as u64 + 1000, "none of their bytes");
            let a = crate::load::from_light_file(&light, file.clone()).unwrap();
            let b = crate::load::from_file_bytes(&whole, file.clone()).unwrap();
            assert_eq!((&a.document, a.status, &a.layout), (&b.document, b.status, &b.layout), "save {save}");
            assert_eq!(a.status, crate::load::ContentStatus::Unchanged);
            for (key, data) in &a.document.image_data {
                assert_eq!(data, &b.document.image_data[key], "the same place in the file");
                assert_eq!(data.in_memory().expect("readable").key(), *key);
            }
            for (key, original) in &a.document.originals {
                assert_eq!(original.bytes().unwrap(), doc.originals[key].bytes().unwrap());
            }
            doc.pages[1].objects.pop();
            let update = crate::update::update_bytes(&doc, &layout).unwrap();
            crate::file::append_to_path(&path, layout.len, &update.bytes).unwrap();
            layout = update.layout;
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_a_plain_length_is_trusted() {
        let ok = b"5 0 obj\n<</Subtype /Image/Length 1500>>\nstream\nxyz";
        assert_eq!(picture_stream(ok).map(|(r, at, n)| (&ok[r], at, n)), Some((&b"1500"[..], ok.len() - 3, 1500)));
        for bad in [
            &b"5 0 obj\n<</Subtype /Image/Length 15 0 R>>\nstream\n"[..],
            b"5 0 obj\n<</Subtype /Image/Length1 15>>\nstream\n",
            b"5 0 obj\n<</Length 15/Subtype /Image/Length 16>>\nstream\n",
            b"5 0 obj\n<</Subtype /Form/Length 15>>\nstream\n",
        ] {
            assert!(picture_stream(bad).is_none());
        }
    }
}
