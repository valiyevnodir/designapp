//! Text in the PDF pages: the same glyphs at the same places as on screen
//! (`text::layout`), written as real PDF text with the fonts embedded, so
//! any viewer shows it and text can be searched and copied.
//!
//! Each font face at each variable setting becomes one PDF font ("Type 0"
//! with a CID font inside, the way PDF holds modern fonts): the font program
//! is whole when the font's license allows sharing it (`whole_font`), else cut
//! down to the glyphs used, and variable fonts are fixed at the setting used (subsetter, Typst
//! Each line is one piece of text (one `TJ`): the glyphs with small
//! corrections between them, so every glyph lands at its exact position
//! (within 0.0005/1000 of the type size, never adding up) and other programs
//! still see words and lines. A "ToUnicode"
//! table tells viewers which characters each glyph stands for.
//!
//! Fonts whose license forbids embedding ("restricted" in the font) are not
//! embedded: their glyphs are drawn as filled shapes instead.

use crate::fonts::{self, Embedding, FontBytes};
use crate::model::Document;
use crate::text::GlyphRun;
use lopdf::{dictionary, Dictionary, Document as PdfDoc, Object, ObjectId, Stream};
use std::collections::{BTreeMap, HashMap};
use subsetter::{GlyphRemapper, Tag};

/// One face at one variable setting: (font key, face in the file, settings).
type FaceKey = (String, u32, Vec<i16>);

#[derive(Clone)]
struct PdfFont {
    /// The resource name used in the pages (F1, F2, ...).
    name: String,
    bytes: FontBytes,
    index: u32,
    coords: Vec<i16>,
    variations: Vec<([u8; 4], f32)>,
    postscript_name: String,
    /// Old glyph number -> new glyph number (= the CID written in the pages).
    remapper: GlyphRemapper,
    /// New glyph number -> the characters it stands for.
    texts: BTreeMap<u16, String>,
    /// New glyph number -> advance width in 1/1000 of the type size, as
    /// written in the font's width list (W).
    widths: BTreeMap<u16, i64>,
    /// For programs that look for a matching installed font.
    family: String,
    weight: u16,
    italic: bool,
    /// Every glyph under its own number (`whole_font`), not only those used.
    whole: bool,
    /// The whole font made by `face`, until it is written.
    program: Option<std::sync::Arc<Vec<u8>>>,
    /// Names this face at this setting in the file (`FileLayout::fonts`).
    key: String,
}

/// Where the fonts of the pages are written, and what the file has already.
#[derive(Default)]
pub(crate) struct FontPlaces {
    /// Attached font files by font key, and the pages' whole fonts by
    /// `PdfFont::key` (their CID font objects): written once per file.
    pub(crate) in_file: BTreeMap<String, ObjectId>,
    /// The fonts attached to this file (their stream can serve the pages).
    pub(crate) attached: std::collections::HashSet<String>,
    /// About how many bytes were written that later saves refer to.
    pub(crate) bytes: u64,
}

/// How a run of glyphs goes into the PDF.
pub(crate) enum FaceUse {
    /// As text in this font (index into the set).
    Text(usize),
    /// As filled shapes (the font may not be embedded).
    Shapes(FontBytes),
    /// The font file is missing: nothing can be drawn.
    Missing,
}

/// A master side drawn as a group: (master, left side?, page height in
/// length units, master objects the page detached, the page's place when
/// the side holds page numbers).
pub(crate) type MasterKey = (crate::model::Id, bool, i64, Vec<crate::model::Id>, Option<usize>);

/// What is kept from one save to the next (Dec 2026): the fonts with their
/// letters' numbers, and the finished drawing of every flowing text frame
/// (packed). Working them out for a book of 400 pages took 2 seconds at
/// every save. The numbers never change while the file is only added to, so
/// a drawing stays right; a letter no longer used stays in the font until the
/// file is written anew.
#[derive(Default)]
pub(crate) struct Kept {
    fonts: Vec<PdfFont>,
    by_face: HashMap<FaceKey, usize>,
    pub(crate) texts: HashMap<TextKey, Vec<u8>>,
}

/// Packs many pieces on several cores (up to 4), quickly rather than small.
pub(crate) fn packed_at_once(pieces: &[Vec<u8>]) -> Vec<Vec<u8>> {
    use std::io::Write;
    let pack = |bytes: &Vec<u8>| {
        let mut e = flate2::write::DeflateEncoder::new(Vec::with_capacity(bytes.len() / 3), flate2::Compression::fast());
        // (Writing into memory cannot fail.)
        let _ = e.write_all(bytes);
        e.finish().unwrap_or_default()
    };
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 4);
    let part = pieces.len().div_ceil(threads).max(1);
    std::thread::scope(|s| {
        let jobs: Vec<_> = pieces.chunks(part).map(|c| s.spawn(move || c.iter().map(pack).collect::<Vec<_>>())).collect();
        jobs.into_iter().flat_map(|j| j.join().unwrap_or_default()).collect()
    })
}

/// A frame's drawing: `Piece::drawn`, its place and its page's height
/// (length units).
pub(crate) type TextKey = (u64, i64, i64, i64);

/// All fonts used by a document's pages, collected while the pages are
/// written, then added to the PDF once.
#[derive(Default)]
pub(crate) struct FontSet {
    /// The document's pictures in order (`/Im1`, `/Im2` ...), worked out once
    /// per file written: asking again for every page made saving 1,000 pages
    /// with photos take seconds.
    pub(crate) used_images: Option<std::sync::Arc<Vec<String>>>,
    fonts: Vec<PdfFont>,
    by_face: HashMap<FaceKey, usize>,
    /// The groups' drawings, collected the same way (`/Gr1`, `/Gr2` ...).
    pub(crate) groups: Vec<String>,
    /// The opacities used (1/1000), each a graphics state `/GSn` (Step 17a).
    pub(crate) alphas: Vec<u16>,
    /// Photos whose background is see-through (Step 22): how each one's
    /// see-through channel is drawn, each a graphics state `/SMn`.
    pub(crate) soft_masks: Vec<String>,
    /// The channels themselves (`/Man`), once for all pages.
    pub(crate) used_masks: Vec<(String, crate::clear::ClearColor)>,
    /// Pictures reworked for print (Step 20d): the exact place (own space,
    /// points) of each shape's new picture, by the shape.
    pub(crate) exact_pictures: HashMap<crate::model::Id, [f64; 4]>,
    /// How pictures held as pixels are packed, and the JPEG quality (PDF
    /// for print; the working file always packs Fast).
    pub(crate) picture_packing: (crate::model::PicturePacking, u8),
    /// Master sides already written as a group (Step 21): (master, left
    /// side?, height of the page it is drawn on in length units) -> n of `/GrN`.
    pub(crate) masters: HashMap<MasterKey, usize>,
    /// The drawings of the save before, and those of this one.
    before: HashMap<TextKey, Vec<u8>>,
    now: HashMap<TextKey, Vec<u8>>,
    /// New ones, packed all together at the end.
    raw: Vec<(TextKey, Vec<u8>)>,
    /// Keep them (the working file; a PDF for print is made once).
    keeps: bool,
    /// Where they are written; whole fonts the file holds are not made again.
    pub(crate) places: FontPlaces,
}

impl FontSet {
    /// Goes on from the save before.
    pub(crate) fn going_on(kept: Kept) -> FontSet {
        FontSet { fonts: kept.fonts, by_face: kept.by_face, before: kept.texts, keeps: true, ..FontSet::default() }
    }

    /// What the next save goes on from.
    pub(crate) fn to_keep(&mut self) -> Kept {
        let (keys, raw): (Vec<TextKey>, Vec<Vec<u8>>) = std::mem::take(&mut self.raw).into_iter().unzip();
        self.now.extend(keys.into_iter().zip(packed_at_once(&raw)));
        Kept { fonts: self.fonts.iter().map(|f| PdfFont { program: None, ..f.clone() }).collect(), by_face: self.by_face.clone(), texts: std::mem::take(&mut self.now) }
    }

    /// A frame's drawing from the save before (or from earlier in this one).
    pub(crate) fn drawing(&mut self, key: &TextKey) -> Option<String> {
        use std::io::Read;
        let packed = match self.before.remove(key) {
            Some(p) => {
                self.now.insert(*key, p);
                &self.now[key]
            }
            None => self.now.get(key)?,
        };
        let mut out = String::new();
        flate2::read::DeflateDecoder::new(&packed[..]).read_to_string(&mut out).ok()?;
        Some(out)
    }

    pub(crate) fn keep_drawing(&mut self, key: TextKey, drawing: &str) {
        if self.keeps {
            self.raw.push((key, drawing.as_bytes().to_vec()));
        }
    }

    /// The number n of the graphics state `/GSn` with this opacity.
    pub(crate) fn alpha(&mut self, opacity: u16) -> usize {
        match self.alphas.iter().position(|a| *a == opacity) {
            Some(i) => i + 1,
            None => {
                self.alphas.push(opacity);
                self.alphas.len()
            }
        }
    }

    /// The PDF font for a run's face and setting (made on first use).
    pub(crate) fn face(&mut self, doc: &Document, run: &GlyphRun) -> FaceUse {
        let key: FaceKey = (run.font_key.clone(), run.font_index, run.coords.clone());
        if let Some(&i) = self.by_face.get(&key) {
            return FaceUse::Text(i);
        }
        let Some(bytes) = crate::text::font_bytes(doc, &run.font_key) else {
            return FaceUse::Missing;
        };
        let Some(info) = fonts::face_info(&bytes, run.font_index) else {
            return FaceUse::Missing;
        };
        if info.embedding == Embedding::Restricted {
            return FaceUse::Shapes(bytes);
        }
        let postscript_name = face_name(&bytes, run, &info);
        let family = if info.family == crate::text::BUILTIN_FILE_FAMILY { fonts::BUILTIN_FAMILY.to_string() } else { info.family.clone() };
        let weight = run
            .variations
            .iter()
            .find(|(t, _)| t == b"wght")
            .map_or(info.weight.0, |(_, v)| *v)
            .round()
            .clamp(1.0, 1000.0) as u16;
        // The whole font when its license allows that; else only the glyphs
        // used, unless the font says it must not be cut down.
        let file_key = format!("page:{}:{}:{:?}", run.font_key, run.font_index, run.coords);
        let mut whole = false;
        let mut program = None;
        if fonts::sharing(&bytes, run.font_index).allowed() {
            whole = self.places.in_file.contains_key(&file_key) || crate::whole_font::plain_truetype(&bytes, &info);
            if !whole {
                let names = crate::whole_font::Names { family: &family, postscript: &clean_name(&postscript_name), weight };
                program = crate::whole_font::program(&bytes, run.font_index, &run.variations, &info, &names).map(std::sync::Arc::new);
                whole = program.is_some();
            }
        }
        let mut remapper = GlyphRemapper::new();
        if info.no_subsetting && !whole {
            for gid in 0..info.glyph_count {
                remapper.remap(gid);
            }
        }
        let i = self.fonts.len();
        self.fonts.push(PdfFont {
            name: format!("F{}", i + 1),
            bytes,
            index: run.font_index,
            coords: run.coords.clone(),
            variations: run.variations.clone(),
            postscript_name,
            remapper,
            texts: BTreeMap::new(),
            widths: BTreeMap::new(),
            family,
            weight,
            italic: info.italic,
            whole,
            program,
            key: file_key,
        });
        self.by_face.insert(key, i);
        FaceUse::Text(i)
    }

    /// The resource name of a font (F1, ...).
    pub(crate) fn name(&self, font: usize) -> &str {
        &self.fonts[font].name
    }

    /// The number written in the page for a glyph (its number in the
    /// embedded font), remembering what characters it stands for.
    pub(crate) fn cid(&mut self, font: usize, glyph: u32, text: Option<&str>) -> u16 {
        let f = &mut self.fonts[font];
        let glyph_number = u16::try_from(glyph).unwrap_or(0);
        let cid = if f.whole { glyph_number } else { f.remapper.remap(glyph_number) };
        if !f.widths.contains_key(&cid) {
            let width = advance(&f.bytes, f.index, &f.coords, glyph);
            f.widths.insert(cid, width);
        }
        if let Some(text) = text.filter(|t| !t.is_empty()) {
            f.texts.entry(cid).or_insert_with(|| text.to_string());
        }
        cid
    }

    /// A glyph's advance width as written in the font (1/1000 of the size).
    pub(crate) fn width(&self, font: usize, cid: u16) -> i64 {
        self.fonts[font].widths.get(&cid).copied().unwrap_or(0)
    }

    /// Adds every font to the PDF; returns the page resources' font list
    /// (F1 -> font), empty without text.
    pub(crate) fn write(&mut self, pdf: &mut PdfDoc) -> Result<Dictionary, Box<dyn std::error::Error>> {
        let mut list = Dictionary::new();
        for font in std::mem::take(&mut self.fonts) {
            let id = write_font(pdf, &font, &mut self.places)?;
            list.set(font.name.as_bytes().to_vec(), Object::Reference(id));
        }
        Ok(list)
    }
}

/// A glyph's advance width in 1/1000 of the type size (rounded: the PDF
/// width list holds whole numbers; the pages correct for the rounding).
fn advance(bytes: &[u8], index: u32, coords: &[i16], glyph: u32) -> i64 {
    use skrifa::instance::{LocationRef, Size};
    use skrifa::MetadataProvider;
    let Ok(font) = skrifa::FontRef::from_index(bytes, index) else { return 0 };
    let coords: Vec<skrifa::raw::types::F2Dot14> = coords.iter().map(|c| skrifa::raw::types::F2Dot14::from_bits(*c)).collect();
    let location = LocationRef::new(&coords);
    let per_em = font.metrics(Size::unscaled(), location).units_per_em.max(1) as f32;
    let width = font.glyph_metrics(Size::unscaled(), location).advance_width(skrifa::GlyphId::new(glyph)).unwrap_or(0.0);
    (width * 1000.0 / per_em).round() as i64
}

/// Six capital letters naming a cut-down font (PDF's subset tag), the same
/// for the same font and glyphs, so saving twice gives the same file.
fn subset_tag(font: &PdfFont) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    let mut eat = |bytes: &[u8]| {
        for &b in bytes {
            hash ^= b as u64;
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    eat(font.postscript_name.as_bytes());
    for c in &font.coords {
        eat(&c.to_le_bytes());
    }
    for g in font.remapper.remapped_gids() {
        eat(&g.to_le_bytes());
    }
    (0..6)
        .map(|i| (b'A' + ((hash >> (i * 5)) % 26) as u8) as char)
        .collect()
}

/// The font's PostScript name. A variable font's name is that of its default
/// setting ("...-ExtraLight"), so it gets the name of the named setting it
/// is at ("SourceSans3VF-Bold"), or the family part plus the axis values.
fn face_name(bytes: &[u8], run: &GlyphRun, info: &fonts::FaceInfo) -> String {
    use skrifa::MetadataProvider;
    let plain = info.postscript_name.clone().unwrap_or_else(|| format!("{}-{}", info.family, info.style));
    if run.variations.is_empty() {
        return plain;
    }
    let Ok(font) = skrifa::FontRef::from_index(bytes, run.font_index) else { return plain };
    let strings = |id| font.localized_strings(id).english_or_first().map(|s| s.to_string());
    for instance in font.named_instances().iter() {
        let location = instance.location();
        let coords: Vec<i16> = location.coords().iter().map(|c| c.to_bits()).collect();
        let padded = |v: &[i16], n: usize| v.iter().copied().chain(std::iter::repeat(0)).take(n).collect::<Vec<_>>();
        let n = coords.len().max(run.coords.len());
        if padded(&coords, n) == padded(&run.coords, n) {
            if let Some(name) = instance.postscript_name_id().and_then(strings) {
                return name;
            }
            if let Some(style) = strings(instance.subfamily_name_id()) {
                let prefix = plain.split('-').next().unwrap_or(&plain).to_string();
                return format!("{prefix}-{}", style.replace(' ', ""));
            }
        }
    }
    let mut name = plain.split('-').next().unwrap_or(&plain).to_string();
    if info.italic {
        name.push_str("-Italic");
    }
    for (tag, value) in &run.variations {
        name.push_str(&format!("-{}{}", clean_name(&String::from_utf8_lossy(tag)), value.round() as i64));
    }
    name
}

/// A PDF name may hold only plain letters, digits and a few signs.
fn clean_name(name: &str) -> String {
    name.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect()
}

/// One font of the pages. A whole one is written once per file (its glyphs,
/// widths and description never change): later saves only add the small
/// object that names it and the characters used.
fn write_font(pdf: &mut PdfDoc, font: &PdfFont, places: &mut FontPlaces) -> Result<ObjectId, Box<dyn std::error::Error>> {
    let name = if font.whole { clean_name(&font.postscript_name) } else { format!("{}+{}", subset_tag(font), clean_name(&font.postscript_name)) };
    let cid_font = match places.in_file.get(&font.key).filter(|_| font.whole) {
        Some(&id) => id,
        None => {
            let id = write_cid_font(pdf, font, &name, places)?;
            if font.whole {
                places.in_file.insert(font.key.clone(), id);
            }
            id
        }
    };
    let to_unicode = pdf.add_object(Stream::new(dictionary! {}, to_unicode(&font.texts).into_bytes()));
    Ok(pdf.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type0",
        "BaseFont" => Object::Name(name.into_bytes()),
        "Encoding" => "Identity-H",
        "DescendantFonts" => vec![Object::Reference(cid_font)],
        "ToUnicode" => to_unicode,
    }))
}

/// The glyphs, widths and description of a font.
fn write_cid_font(pdf: &mut PdfDoc, font: &PdfFont, name: &str, places: &mut FontPlaces) -> Result<ObjectId, Box<dyn std::error::Error>> {
    use skrifa::instance::{LocationRef, Size};
    use skrifa::MetadataProvider;

    let original = skrifa::FontRef::from_index(&font.bytes, font.index)?;
    let coords: Vec<skrifa::raw::types::F2Dot14> =
        font.coords.iter().map(|c| skrifa::raw::types::F2Dot14::from_bits(*c)).collect();
    let location = LocationRef::new(&coords);

    // The font program: the whole font, or only the glyphs used, fixed at the
    // setting.
    let info = fonts::face_info(&font.bytes, font.index).ok_or("not a font")?;
    let as_it_is = font.whole && crate::whole_font::plain_truetype(&font.bytes, &info);
    let program = if as_it_is {
        Vec::new()
    } else if let Some(made) = &font.program {
        made.to_vec()
    } else if font.whole {
        let names = crate::whole_font::Names { family: &font.family, postscript: name, weight: font.weight };
        crate::whole_font::program(&font.bytes, font.index, &font.variations, &info, &names).ok_or("the font cannot be written")?
    } else if font.variations.is_empty() {
        subsetter::subset(&font.bytes, font.index, &font.remapper)?
    } else {
        let variations: Vec<(Tag, f32)> = font.variations.iter().map(|(t, v)| (Tag::new(t), *v)).collect();
        subsetter::subset_with_variations(&font.bytes, font.index, &variations, &font.remapper)?
    };
    let cff = skrifa::FontRef::new(&program)
        .ok()
        .and_then(|f| f.table_data(skrifa::Tag::new(b"CFF ")))
        .is_some();

    // Sizes in 1/1000 of the type size (PDF's glyph space).
    let metrics = original.metrics(Size::unscaled(), location);
    let per_em = metrics.units_per_em.max(1) as f32;
    let k = |v: f32| (v * 1000.0 / per_em).round() as i64;
    let bbox = metrics.bounds.map_or([0, k(metrics.descent), 1000, k(metrics.ascent)], |b| {
        [k(b.x_min), k(b.y_min), k(b.x_max), k(b.y_max)]
    });
    let italic = metrics.italic_angle;
    let mut flags = 4; // symbolic: glyphs addressed by number, not by a standard encoding
    if italic != 0.0 || font.italic {
        flags |= 1 << 6;
    }
    let file_key = if cff { "FontFile3" } else { "FontFile2" };
    let mut file_dict = dictionary! {};
    if cff {
        file_dict.set("Subtype", "OpenType");
    }
    let attached = font.key.split(':').nth(1).filter(|k| as_it_is && places.attached.contains(*k)).map(str::to_string);
    let file_id = match attached.as_ref().and_then(|k| places.in_file.get(k)) {
        Some(&id) => id,
        None => {
            let file = if as_it_is {
                crate::pdf::compressed_font_stream(&font.key, &font.bytes, attached.is_some())
            } else {
                file_dict.set("Length1", program.len() as i64);
                let mut file = Stream::new(file_dict, program);
                let _ = file.compress();
                file
            };
            if font.whole {
                places.bytes += file.content.len() as u64;
            }
            let id = pdf.add_object(file);
            if let Some(k) = attached {
                places.in_file.insert(k, id);
            }
            id
        }
    };
    let descriptor = pdf.add_object(dictionary! {
        "Type" => "FontDescriptor",
        "FontName" => Object::Name(name.as_bytes().to_vec()),
        "FontFamily" => Object::string_literal(font.family.as_str()),
        "FontWeight" => font.weight as i64,
        "Flags" => flags,
        "FontBBox" => bbox.iter().map(|v| Object::Integer(*v)).collect::<Vec<_>>(),
        "ItalicAngle" => Object::Real(italic),
        "Ascent" => k(metrics.ascent),
        "Descent" => k(metrics.descent),
        "CapHeight" => k(metrics.cap_height.unwrap_or(metrics.ascent)),
        "StemV" => 80,
        file_key => file_id,
    });

    // Glyph widths, so viewers select and copy text in the right places.
    let mut widths = Vec::new();
    if font.whole {
        let all = crate::whole_font::widths(&font.bytes, font.index, &font.coords, info.glyph_count);
        widths = vec![Object::Integer(0), Object::Array(all.into_iter().map(Object::Integer).collect())];
    }
    for (cid, old) in font.remapper.remapped_gids().enumerate().filter(|_| !font.whole) {
        let width = font.widths.get(&(cid as u16)).copied().unwrap_or_else(|| advance(&font.bytes, font.index, &font.coords, old as u32));
        widths.push(Object::Integer(cid as i64));
        widths.push(Object::Array(vec![Object::Integer(width)]));
    }

    let mut cid_font = dictionary! {
        "Type" => "Font",
        "Subtype" => if cff { "CIDFontType0" } else { "CIDFontType2" },
        "BaseFont" => Object::Name(name.as_bytes().to_vec()),
        "CIDSystemInfo" => dictionary! {
            "Registry" => Object::string_literal("Adobe"),
            "Ordering" => Object::string_literal("Identity"),
            "Supplement" => 0,
        },
        "FontDescriptor" => descriptor,
        "W" => widths,
    };
    if !cff {
        cid_font.set("CIDToGIDMap", "Identity");
    }
    if font.whole {
        // (So the next save after opening finds it.)
        cid_font.set(PAGE_FONT, Object::string_literal(font.key.as_str()));
    }
    Ok(pdf.add_object(cid_font))
}

/// Marks the whole fonts of a working file's pages with `PdfFont::key`.
const PAGE_FONT: &str = "DesignAppFont";

/// The whole fonts the pages of a file just read have: key, CID font, and
/// the stream with the glyphs.
pub(crate) fn whole_fonts(pdf: &PdfDoc) -> Vec<(String, ObjectId, Option<ObjectId>)> {
    let found = pdf.objects.iter().filter_map(|(id, o)| {
        let d = o.as_dict().ok()?;
        let key = d.get(PAGE_FONT.as_bytes()).ok()?.as_str().ok()?;
        let about = pdf.get_dictionary(d.get(b"FontDescriptor").ok()?.as_reference().ok()?).ok();
        let file = about.and_then(|a| a.get(b"FontFile2").or_else(|_| a.get(b"FontFile3")).ok()?.as_reference().ok());
        Some((String::from_utf8_lossy(key).to_string(), *id, file))
    });
    found.collect()
}

/// The ToUnicode table: glyph number -> characters (UTF-16, as PDF wants).
fn to_unicode(texts: &BTreeMap<u16, String>) -> String {
    let mut out = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
         1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    let entries: Vec<_> = texts.iter().collect();
    // At most 100 entries per block (the CMap rules).
    for block in entries.chunks(100) {
        out.push_str(&format!("{} beginbfchar\n", block.len()));
        for (cid, text) in block {
            let utf16: String = text.encode_utf16().map(|u| format!("{u:04X}")).collect();
            out.push_str(&format!("<{cid:04X}> <{utf16}>\n"));
        }
        out.push_str("endbfchar\n");
    }
    out.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_unicode_maps_glyphs_to_characters() {
        let mut texts = BTreeMap::new();
        texts.insert(1u16, "A".to_string());
        texts.insert(2u16, "fi".to_string());
        texts.insert(3u16, "ё".to_string());
        let cmap = to_unicode(&texts);
        assert!(cmap.contains("3 beginbfchar"));
        assert!(cmap.contains("<0001> <0041>"));
        assert!(cmap.contains("<0002> <00660069>"));
        assert!(cmap.contains("<0003> <0451>"));
    }

    #[test]
    fn names_are_clean_and_tags_are_six_capitals() {
        assert_eq!(clean_name("Source Sans 3 (VF)"), "SourceSans3VF");
        let font = PdfFont {
            name: "F1".into(),
            bytes: std::sync::Arc::new(Vec::new()),
            index: 0,
            coords: Vec::new(),
            variations: Vec::new(),
            postscript_name: "X".into(),
            remapper: GlyphRemapper::new(),
            texts: BTreeMap::new(),
            widths: BTreeMap::new(),
            family: "X".into(),
            weight: 400,
            italic: false,
            whole: false,
            program: None,
            key: String::new(),
        };
        let tag = subset_tag(&font);
        assert_eq!(tag.len(), 6);
        assert!(tag.chars().all(|c| c.is_ascii_uppercase()));
    }
}
