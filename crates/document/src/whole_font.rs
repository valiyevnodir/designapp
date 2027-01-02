//! Whole fonts inside the PDF pages (owner, 2 Jan 2027): when a font's
//! license allows sharing it, the pages' own font holds every glyph and the
//! tables other programs need to type with it (which character is which
//! glyph, ligatures, kerning, names), not only the letters used. A variable
//! font is fixed at the setting used, under a name of its own.

use crate::fonts::FaceInfo;
use skrifa::raw::TableProvider;
use skrifa::string::StringId;
use skrifa::{FontRef, MetadataProvider, Tag};
use subsetter::GlyphRemapper;

/// What a font fixed at one setting is called inside.
pub(crate) struct Names<'a> {
    pub family: &'a str,
    pub postscript: &'a str,
    pub weight: u16,
}

/// The tables `subsetter` leaves out because showing a page does not need
/// them, but typing does. The glyph numbers stay the same, so they fit.
const TYPING: [&[u8; 4]; 8] = [b"cmap", b"OS/2", b"GDEF", b"GSUB", b"GPOS", b"BASE", b"kern", b"gasp"];
/// Vertical writing (not for a variable font: these would be the default's).
const VERTICAL: [&[u8; 4]; 3] = [b"vhea", b"vmtx", b"VORG"];

/// A font file holding this one face, with all its glyphs under their own
/// numbers, fixed at `variations` (named `names` then).
/// None when it cannot be made; then only the letters used are embedded.
pub(crate) fn program(bytes: &[u8], index: u32, variations: &[([u8; 4], f32)], info: &FaceInfo, names: &Names) -> Option<Vec<u8>> {
    let original = FontRef::from_index(bytes, index).ok()?;
    let mut all = GlyphRemapper::new();
    for glyph in 0..info.glyph_count {
        all.remap(glyph);
    }
    let bare = if variations.is_empty() {
        subsetter::subset(bytes, index, &all).ok()?
    } else {
        let at: Vec<(subsetter::Tag, f32)> = variations.iter().map(|(t, v)| (subsetter::Tag::new(t), *v)).collect();
        subsetter::subset_with_variations(bytes, index, &at, &all).ok()?
    };
    let bare = FontRef::new(&bare).ok()?;
    if bare.maxp().ok()?.num_glyphs() != info.glyph_count {
        return None;
    }
    let mut tables: Vec<(Tag, Vec<u8>)> = Vec::new();
    for record in bare.table_directory().table_records() {
        tables.push((record.tag(), bare.table_data(record.tag())?.as_bytes().to_vec()));
    }
    let vertical = if info.variable { &[][..] } else { &VERTICAL[..] };
    for tag in TYPING.iter().chain(vertical) {
        let tag = Tag::new(tag);
        if let Some(data) = original.table_data(tag).filter(|_| tables.iter().all(|(t, _)| *t != tag)) {
            tables.push((tag, data.as_bytes().to_vec()));
        }
    }
    if info.variable {
        for (tag, data) in &mut tables {
            if *tag == Tag::new(b"name") {
                *data = name_table(&original, names, info.italic);
            } else if *tag == Tag::new(b"OS/2") && data.len() > 6 {
                data[4..6].copy_from_slice(&names.weight.to_be_bytes());
            }
        }
    }
    Some(font_file(tables))
}

/// Is the file itself usable in the pages as it is (one fixed TrueType
/// font)? Then the copy attached to the document serves both.
pub(crate) fn plain_truetype(bytes: &[u8], info: &FaceInfo) -> bool {
    !info.variable && matches!(bytes.get(..4), Some([0, 1, 0, 0] | b"true"))
}

/// The names of a variable font at one setting: its own, the copyright and
/// license lines kept.
fn name_table(original: &FontRef, names: &Names, italic: bool) -> Vec<u8> {
    let style = names.postscript.split_once('-').map_or("Regular", |(_, s)| s);
    let mut list: Vec<(u16, String)> = [0u16, 5, 7, 8, 9, 11, 12, 13, 14]
        .iter()
        .filter_map(|&id| Some((id, original.localized_strings(StringId::new(id)).english_or_first()?.to_string())))
        .collect();
    list.push((1, format!("{} {style}", names.family)));
    list.push((2, if italic { "Italic" } else { "Regular" }.into()));
    list.push((3, names.postscript.into()));
    list.push((4, format!("{} {style}", names.family)));
    list.push((6, names.postscript.into()));
    list.push((16, names.family.into()));
    list.push((17, style.into()));
    list.sort();
    let (mut records, mut text) = (Vec::new(), Vec::new());
    let mut count = 0u16;
    for (id, s) in &list {
        let utf16: Vec<u8> = s.encode_utf16().flat_map(u16::to_be_bytes).collect();
        // (The table counts in 16 bits; a very long license goes last.)
        let (Ok(len), Ok(at)) = (u16::try_from(utf16.len()), u16::try_from(text.len())) else { continue };
        // Windows, Unicode, English.
        for v in [3, 1, 0x409, *id, len, at] {
            records.extend_from_slice(&v.to_be_bytes());
        }
        text.extend(utf16);
        count += 1;
    }
    let mut out = Vec::new();
    for v in [0, count, 6 + 12 * count] {
        out.extend_from_slice(&v.to_be_bytes());
    }
    out.extend(records);
    out.extend(text);
    out
}

fn checksum(data: &[u8]) -> u32 {
    data.chunks(4).fold(0u32, |sum, c| {
        let mut four = [0; 4];
        four[..c.len()].copy_from_slice(c);
        sum.wrapping_add(u32::from_be_bytes(four))
    })
}

/// A font file of these tables (the OpenType "table directory").
fn font_file(mut tables: Vec<(Tag, Vec<u8>)>) -> Vec<u8> {
    tables.sort_by_key(|(tag, _)| *tag);
    let count = tables.len() as u16;
    let log = count.max(1).ilog2() as u16;
    let range = 16u16 << log;
    let cff = tables.iter().any(|(t, _)| *t == Tag::new(b"CFF "));
    let mut out = Vec::new();
    out.extend_from_slice(if cff { b"OTTO" } else { &[0, 1, 0, 0] });
    for v in [count, range, log, count * 16 - range] {
        out.extend_from_slice(&v.to_be_bytes());
    }
    let mut at = 12 + 16 * tables.len();
    let mut head = None;
    for (tag, data) in &mut tables {
        if *tag == Tag::new(b"head") && data.len() >= 12 {
            data[8..12].fill(0);
            head = Some(at + 8);
        }
        out.extend_from_slice(&tag.to_be_bytes());
        for v in [checksum(data), at as u32, data.len() as u32] {
            out.extend_from_slice(&v.to_be_bytes());
        }
        at += data.len().next_multiple_of(4);
    }
    for (_, data) in &tables {
        out.extend_from_slice(data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    if let Some(at) = head {
        let whole = 0xB1B0_AFBA_u32.wrapping_sub(checksum(&out));
        out[at..at + 4].copy_from_slice(&whole.to_be_bytes());
    }
    out
}

/// Every glyph's advance width (1/1000 of the type size), in order.
pub(crate) fn widths(bytes: &[u8], index: u32, coords: &[i16], count: u16) -> Vec<i64> {
    use skrifa::instance::{LocationRef, Size};
    let Ok(font) = FontRef::from_index(bytes, index) else { return Vec::new() };
    let coords: Vec<skrifa::raw::types::F2Dot14> = coords.iter().map(|c| skrifa::raw::types::F2Dot14::from_bits(*c)).collect();
    let location = LocationRef::new(&coords);
    let per_em = font.metrics(Size::unscaled(), location).units_per_em.max(1) as f32;
    let metrics = font.glyph_metrics(Size::unscaled(), location);
    (0..count)
        .map(|g| (metrics.advance_width(skrifa::GlyphId::new(g as u32)).unwrap_or(0.0) * 1000.0 / per_em).round() as i64)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fonts;

    fn bold() -> (Vec<u8>, FaceInfo) {
        let (_, bytes) = fonts::builtin_fonts()[0];
        let info = fonts::face_info(bytes, 0).unwrap();
        let names = Names { family: "Source Sans 3", postscript: "SourceSans3VF-Bold", weight: 700 };
        (program(bytes, 0, &[(*b"wght", 700.0)], &info, &names).unwrap(), info)
    }

    #[test]
    fn a_whole_font_can_be_typed_with() {
        let (made, of) = bold();
        let (_, bytes) = fonts::builtin_fonts()[0];
        let info = fonts::face_info(&made, 0).unwrap();
        assert_eq!(info.glyph_count, of.glyph_count, "every glyph");
        assert!(!info.variable);
        assert_eq!((info.family.as_str(), info.style.as_str()), ("Source Sans 3", "Bold"));
        assert_eq!(info.postscript_name.as_deref(), Some("SourceSans3VF-Bold"));
        assert_eq!(info.weight.0, 700.0);
        for c in "AzЖёẞ€ʻ".chars() {
            assert_eq!(fonts::glyph_for(&made, 0, c), fonts::glyph_for(bytes, 0, c), "{c}");
        }
        assert_eq!(fonts::feature_list(&made, 0).len(), fonts::feature_list(bytes, 0).len());
        // Its license goes with it.
        assert!(fonts::sharing(&made, 0).allowed());
        assert_eq!(checksum(&made), 0xB1B0_AFBA, "the file's own check sum");
    }

    #[test]
    fn its_widths_are_those_of_the_setting() {
        let (made, info) = bold();
        let (_, bytes) = fonts::builtin_fonts()[0];
        let font = FontRef::from_index(bytes, 0).unwrap();
        let bold = font.axes().location([("wght", 700.0)]);
        let coords: Vec<i16> = bold.coords().iter().map(|c| c.to_bits()).collect();
        let (a, b) = (widths(bytes, 0, &coords, info.glyph_count), widths(&made, 0, &[], info.glyph_count));
        assert!(a.iter().zip(&b).all(|(a, b)| (a - b).abs() <= 1));
        assert_ne!(a, widths(bytes, 0, &[], info.glyph_count));
    }

    /// A font whose license does not say that it may be shared: only the
    /// letters used go into the pages, marked as a cut-down font.
    #[test]
    fn without_an_open_license_only_the_letters_used_are_embedded() {
        let (_, bytes) = fonts::builtin_fonts()[0];
        let font = FontRef::from_index(bytes, 0).unwrap();
        let info = fonts::face_info(bytes, 0).unwrap();
        for open in [true, false] {
            let tables = font.table_directory().table_records().iter().map(|r| {
                let tag = r.tag();
                let data = font.table_data(tag).unwrap().as_bytes().to_vec();
                let names = Names { family: "Closed", postscript: "Closed-Regular", weight: 400 };
                let mut names = name_table(&font, &names, false);
                if !open {
                    // The license lines (13 and 14) become names nobody reads.
                    for k in (6..6 + 12 * u16::from_be_bytes([names[2], names[3]]) as usize).step_by(12) {
                        if matches!(names[k + 7], 13 | 14) {
                            names[k + 6] = 1;
                        }
                    }
                }
                (tag, if tag == Tag::new(b"name") { names } else { data })
            });
            let file = font_file(tables.collect());
            assert_eq!(fonts::sharing(&file, 0).allowed(), open);
            let mut doc = crate::model::Document::new();
            doc.add_page(crate::units::Length::from_mm(100.0), crate::units::Length::from_mm(100.0));
            let key = doc.add_font("closed.ttf", file).unwrap();
            let run = crate::text::GlyphRun { font_key: key, ..some_run() };
            let mut set = crate::pdf_text::FontSet::default();
            let crate::pdf_text::FaceUse::Text(n) = set.face(&doc, &run) else { panic!("embedded") };
            let glyph = fonts::glyph_for(bytes, 0, 'Ж');
            let number = set.cid(n, glyph, Some("Ж"));
            assert_eq!(number as u32, if open { glyph } else { 1 });
            let mut pdf = lopdf::Document::with_version("1.7");
            set.write(&mut pdf, &mut Default::default()).unwrap();
            let name = pdf.objects.values().find_map(|o| o.as_dict().ok()?.get(b"BaseFont").ok()?.as_name().ok()).unwrap();
            assert_eq!(name.contains(&b'+'), !open);
            let program = pdf.objects.values().find_map(|o| o.as_stream().ok().filter(|s| s.dict.has(b"Length1"))).unwrap().decompressed_content().unwrap();
            let count = FontRef::new(&program).unwrap().maxp().unwrap().num_glyphs();
            assert_eq!(count == info.glyph_count, open, "{count}");
        }
    }

    /// The first run of the sample text.
    fn some_run() -> crate::text::GlyphRun {
        let doc = crate::text::sample_document();
        let crate::model::ObjectKind::Text(t) = &doc.pages[0].objects[1].kind else { panic!("text") };
        crate::text::layout(&doc, t).runs[0].clone()
    }
}
