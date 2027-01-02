//! Saving a Document as a valid PDF. The editable data is embedded as a standard
//! PDF "Associated File" (relationship: Source), so the PDF carries its own source.

use crate::bounds::{bounds, Bounds};
use crate::geometry::{ellipse_segments, rect_segments};
use crate::pages;
use crate::model::{Color, Document, Join, Object as DocObject, ObjectKind, Page, PicturePacking, Point, Segment, Style};
use crate::units::Length;
use crate::pdf_text::{FaceUse, FontSet};
use crate::text::TextFrame;
use lopdf::{dictionary, Document as PdfDoc, Object, Stream};
use std::collections::HashMap;

/// Name of the embedded file that holds our editable data.
pub const EMBEDDED_NAME: &str = "designapp-document.json";


/// TrueType (glyf) or OpenType with CFF outlines, for the file's name and type.
fn font_extension(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"OTTO") { "otf" } else if bytes.starts_with(b"ttcf") { "ttc" } else { "ttf" }
}

fn font_mime(bytes: &[u8]) -> &'static str {
    match font_extension(bytes) {
        "otf" => "font/otf",
        "ttc" => "font/collection",
        _ => "font/ttf",
    }
}

/// A type size in points (up to 4 decimals, trailing zeros dropped).
fn fmt_size(size: f32) -> String {
    let s = format!("{:.4}", size);
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Rounded to 3 decimals (a TJ correction in 1/1000 of the type size).
fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

/// A TJ correction with up to 3 decimals, trailing zeros dropped.
fn fmt_adjust(v: f64) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".to_string() } else { s.to_string() }
}

/// A stored font file as a compressed embedded-file stream. Compressing a
/// font takes long (about 0.1 s per MB) and auto-save writes the file often,
/// so each font is compressed once and the result reused.
/// `attached`: it is (also) an attachment; the same stream can then serve the
/// pages as their font, so the font is in the file only once.
pub(crate) fn compressed_font_stream(key: &str, bytes: &[u8], attached: bool) -> Stream {
    use std::sync::{Mutex, OnceLock};
    static DONE: OnceLock<Mutex<HashMap<String, Stream>>> = OnceLock::new();
    let done = DONE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(stream) = done.lock().ok().and_then(|d| d.get(key).cloned()) {
        return stream;
    }
    let mut stream = Stream::new(
        match attached {
            true => dictionary! { "Type" => "EmbeddedFile", "Subtype" => font_mime(bytes), "Length1" => bytes.len() as i64 },
            false => dictionary! { "Length1" => bytes.len() as i64 },
        },
        bytes.to_vec(),
    );
    let _ = stream.compress();
    if let Ok(mut d) = done.lock() {
        if d.len() > 64 {
            d.clear();
        }
        d.insert(key.to_string(), stream.clone());
    }
    stream
}

/// A picture's PDF objects before they get their colour space: the picture
/// itself, its see-through channel, and its look (colours, bits, profile),
/// from which `color_space` and `icc_stream` make the rest.
/// `later`: their bytes when they are not in the streams yet.
struct PictureStreams {
    main: Stream,
    main_later: Option<Later>,
    mask: Option<Stream>,
    mask_later: Option<Later>,
    look: crate::image::Look,
}

impl PictureStreams {
    fn new(main: Stream, mask: Option<Stream>, look: crate::image::Look) -> PictureStreams {
        PictureStreams { main, main_later: None, mask, mask_later: None, look }
    }

    /// Big ones wait on the disk until they are written.
    fn on_disk(mut self, spill: &crate::spill::Spill) -> PictureStreams {
        let put = |stream: &mut Stream| {
            if stream.content.len() < 64 * 1024 {
                return None;
            }
            let span = spill.add(&stream.content, false).ok()?;
            stream.content = Vec::new();
            Some(Later::File(spill.file(), span))
        };
        if self.main_later.is_none() {
            self.main_later = put(&mut self.main);
        }
        if self.mask_later.is_none() {
            self.mask_later = self.mask.as_mut().and_then(put);
        }
        self
    }
}

/// A stream's bytes that are copied only while the file is written, so the
/// pictures of a big document are never all in memory.
pub(crate) enum Later {
    /// Packed bytes in the working file.
    File(std::sync::Arc<crate::image::OpenFile>, crate::image::Span),
    /// A JPEG, or data kept packed, not saved yet.
    Picture(std::sync::Arc<crate::image::ImageData>),
}

/// By stream object (whose own content is empty).
pub(crate) type LaterStreams = std::collections::BTreeMap<lopdf::ObjectId, Later>;

impl Later {
    fn held(data: &crate::image::ImageData) -> &[u8] {
        use crate::image::ImageData;
        match data {
            ImageData::Jpeg { bytes, .. } | ImageData::Packed { bytes, .. } => bytes,
            _ => &[],
        }
    }

    pub(crate) fn len(&self) -> u64 {
        match self {
            Later::File(_, span) => span.len,
            Later::Picture(data) => Later::held(data).len() as u64,
        }
    }

    pub(crate) fn write(&self, out: &mut dyn std::io::Write) -> std::io::Result<()> {
        match self {
            Later::File(file, span) => {
                let mut part = vec![0u8; span.len.min(1 << 20) as usize];
                let mut done = 0;
                while done < span.len {
                    let n = (span.len - done).min(part.len() as u64) as usize;
                    file.read_into(span.offset + done, &mut part[..n])
                        .map_err(|e| std::io::Error::new(e.kind(), format!("a picture could not be read from the working file (is its drive still there?): {e}")))?;
                    out.write_all(&part[..n])?;
                    done += n as u64;
                }
                Ok(())
            }
            Later::Picture(data) => out.write_all(Later::held(data)),
        }
    }
}

/// A picture as PDF image objects: a JPEG kept byte for byte, a PNG's own
/// packed data, fax data, or lossless compressed pixels, and its see-through
/// channel. The picture carries its key (`DesignAppImage`), so opening finds
/// it again. A picture is compressed only when it first goes into a file
/// (later saves add to the end and reuse it; a picture already in the file
/// is copied packed).
/// `image_streams` of several pictures, packed on several cores at once
/// (Step 15f-2: a layered file brings dozens of big pictures).
fn picture_streams_at_once(todo: &[(&String, &std::sync::Arc<crate::image::ImageData>)], packing: (PicturePacking, u8), spill: Option<&crate::spill::Spill>) -> HashMap<String, Option<PictureStreams>> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 4).min(todo.len().max(1));
    let next = AtomicUsize::new(0);
    let out = std::sync::Mutex::new(HashMap::new());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some((key, data)) = todo.get(i) else { break };
                let made = match packing.0 {
                    PicturePacking::Fast => image_streams(key, data),
                    _ => print_streams(key, data, packing),
                };
                let made = match spill {
                    Some(spill) => made.map(|m| m.on_disk(spill)),
                    None => made,
                };
                if let Ok(mut out) = out.lock() {
                    out.insert((*key).clone(), made);
                }
            });
        }
    });
    out.into_inner().unwrap_or_default()
}

/// Packs a picture's pixels with Flate at the FAST level (Step 15f-2: about
/// 3x quicker than the usual level for photos, a little bigger); kept
/// unpacked when packing does not make it smaller.
fn pack_pixels(stream: &mut Stream) {
    use std::io::Write;
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::with_capacity(stream.content.len() / 2), flate2::Compression::fast());
    if encoder.write_all(&stream.content).is_err() {
        return;
    }
    if let Ok(packed) = encoder.finish() {
        if packed.len() < stream.content.len() {
            stream.set_content(packed);
            stream.dict.set("Filter", "FlateDecode");
        }
    }
}

/// `pack_pixels` for plain bytes: the bytes to store, and whether they are packed.
pub(crate) fn packed_pixels(bytes: &[u8]) -> (Vec<u8>, bool) {
    let mut stream = Stream::new(lopdf::Dictionary::new(), bytes.to_vec());
    pack_pixels(&mut stream);
    let packed = stream.dict.has(b"Filter");
    (stream.content, packed)
}

/// Packs a picture's pixels with Flate at its normal level after PNG row
/// predictors, each row with the filter that suits it best (as PNG files
/// do): lossless, about a quarter smaller than `pack_pixels` for photos and
/// several times slower (PDF for print, `PicturePacking::Smaller`).
fn pack_pixels_smaller(stream: &mut Stream, width: u32, height: u32, values: u8, bits: u8) {
    use std::io::Write;
    let row = (width as usize * values as usize * bits as usize).div_ceil(8);
    let step = (values as usize * bits as usize).div_ceil(8).max(1);
    if row == 0 || stream.content.len() < row * height as usize {
        return;
    }
    let mut filtered = Vec::with_capacity((row + 1) * height as usize);
    let zero = vec![0u8; row];
    let mut best = vec![0u8; row];
    let mut trial = vec![0u8; row];
    for y in 0..height as usize {
        let cur = &stream.content[y * row..(y + 1) * row];
        let up = if y == 0 { &zero[..] } else { &stream.content[(y - 1) * row..y * row] };
        let mut best_kind = 0u8;
        let mut best_cost = u64::MAX;
        for kind in 0u8..5 {
            for i in 0..row {
                let a = if i >= step { cur[i - step] } else { 0 };
                let b = up[i];
                let c = if i >= step { up[i - step] } else { 0 };
                let guess = match kind {
                    0 => 0,
                    1 => a,
                    2 => b,
                    3 => ((a as u16 + b as u16) / 2) as u8,
                    _ => paeth(a, b, c),
                };
                trial[i] = cur[i].wrapping_sub(guess);
            }
            // The usual rule of thumb: the smallest sum of the differences
            // read as signed numbers.
            let cost: u64 = trial.iter().map(|&v| (v as i8).unsigned_abs() as u64).sum();
            if cost < best_cost {
                best_cost = cost;
                best_kind = kind;
                best.copy_from_slice(&trial);
            }
        }
        filtered.push(best_kind);
        filtered.extend_from_slice(&best);
    }
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::with_capacity(filtered.len() / 3), flate2::Compression::default());
    if encoder.write_all(&filtered).is_err() {
        return;
    }
    if let Ok(packed) = encoder.finish() {
        if packed.len() < stream.content.len() {
            stream.set_content(packed);
            stream.dict.set("Filter", "FlateDecode");
            stream.dict.set(
                "DecodeParms",
                dictionary! {
                    "Predictor" => 15,
                    "Colors" => values as i64,
                    "BitsPerComponent" => bits as i64,
                    "Columns" => width as i64,
                },
            );
        }
    }
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = a as i16 + b as i16 - c as i16;
    let (pa, pb, pc) = ((p - a as i16).abs(), (p - b as i16).abs(), (p - c as i16).abs());
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// A picture for a PDF for print packed the chosen way (`PicturePacking`
/// Smaller or Jpeg). JPEG files stay byte for byte, fax data as it is, a
/// PNG's own packed data as it is (Smaller); everything else is unpacked
/// and packed again.
fn print_streams(key: &str, data: &std::sync::Arc<crate::image::ImageData>, packing: (PicturePacking, u8)) -> Option<PictureStreams> {
    use crate::image::{Colors, ImageData, Look, Packing};
    let owned;
    let data = match data.as_ref() {
        ImageData::InFile(f) => {
            if matches!(f.form, crate::image::InFileForm::Jpeg { .. } | crate::image::InFileForm::Packed { packing: Packing::Fax { .. }, .. }) {
                return in_file_streams(f);
            }
            owned = std::sync::Arc::new(f.read()?);
            &owned
        }
        _ => data,
    };
    let (width, height) = (data.raw_size().0, data.raw_size().1);
    let jpeg_wanted = packing.0 == PicturePacking::Jpeg;
    match data.as_ref() {
        ImageData::Jpeg { .. } | ImageData::InFile(_) | ImageData::Packed { packing: Packing::Fax { .. }, .. } => image_streams(key, data),
        ImageData::Packed { look, .. } if !jpeg_wanted || look.colors == Colors::Cmyk => image_streams(key, data),
        ImageData::Pixels { look, data: pixels, alpha, .. } if !jpeg_wanted || look.colors == Colors::Cmyk => {
            let mut main = Stream::new(picture_dict(key, width, height, look.bits), pixels.clone());
            pack_pixels_smaller(&mut main, width, height, look.colors.channels(), look.bits);
            let mask = alpha.as_ref().map(|a| {
                let mut m = Stream::new(mask_dict(width, height, look.alpha_bits()), a.clone());
                pack_pixels_smaller(&mut m, width, height, 1, look.alpha_bits());
                m
            });
            Some(PictureStreams::new(main, mask, look.clone()))
        }
        _ => {
            // Lossy: 8-bit gray or RGB as a JPEG (palettes looked up, 16
            // bits brought to 8); see-through packed losslessly beside it.
            let icc = match data.as_ref() {
                ImageData::Pixels { look, .. } | ImageData::Packed { look, .. } => look.icc.clone(),
                _ => None,
            };
            let (channels, pixels, alpha) = data.pixels()?;
            let mut out = Vec::new();
            let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, packing.1.clamp(1, 100));
            let kind = if channels == 1 { image::ExtendedColorType::L8 } else { image::ExtendedColorType::Rgb8 };
            image::ImageEncoder::write_image(encoder, &pixels, width, height, kind).ok()?;
            let mut dict = picture_dict(key, width, height, 8);
            dict.set("Filter", "DCTDecode");
            let mut main = Stream::new(dict, out);
            main.allows_compression = false;
            let mask = alpha.map(|a| {
                let mut m = Stream::new(mask_dict(width, height, 8), a.into_owned());
                pack_pixels_smaller(&mut m, width, height, 1, 8);
                m
            });
            Some(PictureStreams::new(main, mask, Look { colors: if channels == 1 { Colors::Gray } else { Colors::Rgb }, bits: 8, icc }))
        }
    }
}

fn image_streams(key: &str, data: &std::sync::Arc<crate::image::ImageData>) -> Option<PictureStreams> {
    use crate::image::ImageData;
    let later = || Some(Later::Picture(data.clone()));
    Some(match data.as_ref() {
        // A picture already in the working file: its stored (packed) bytes
        // are copied as they are.
        ImageData::InFile(f) => in_file_streams(f)?,
        ImageData::Jpeg { bytes, width, height, .. } => {
            PictureStreams { main_later: later(), ..jpeg_streams(key, *width, *height, crate::image::jpeg_info(bytes)?) }
        }
        ImageData::Pixels { width, height, look, data, alpha } => {
            let mut main = Stream::new(picture_dict(key, *width, *height, look.bits), data.clone());
            pack_pixels(&mut main);
            let mask = alpha.as_ref().map(|a| {
                let mut m = Stream::new(mask_dict(*width, *height, look.alpha_bits()), a.clone());
                pack_pixels(&mut m);
                m
            });
            PictureStreams::new(main, mask, look.clone())
        }
        ImageData::Packed { width, height, look, packing, .. } => {
            PictureStreams { main_later: later(), ..packed_streams(key, *width, *height, look, *packing) }
        }
    })
}

/// The dictionary every stored picture starts with (its colour space and
/// packing are added after).
fn picture_dict(key: &str, width: u32, height: u32, bits: u8) -> lopdf::Dictionary {
    dictionary! {
        "Type" => "XObject",
        "Subtype" => "Image",
        "Width" => width as i64,
        "Height" => height as i64,
        "BitsPerComponent" => bits as i64,
        "DesignAppImage" => Object::string_literal(key),
    }
}

/// A see-through channel's dictionary.
fn mask_dict(width: u32, height: u32, bits: u8) -> lopdf::Dictionary {
    dictionary! {
        "Type" => "XObject",
        "Subtype" => "Image",
        "Width" => width as i64,
        "Height" => height as i64,
        "ColorSpace" => "DeviceGray",
        "BitsPerComponent" => bits as i64,
    }
}

/// A JPEG byte for byte: gray, color or CMYK (Adobe's CMYK is stored the
/// other way round: a Decode array turns it back), its profile from inside it.
fn jpeg_streams(key: &str, width: u32, height: u32, info: crate::image::JpegInfo) -> PictureStreams {
    use crate::image::{Colors, Look};
    let colors = match info.components {
        1 => Colors::Gray,
        4 => Colors::Cmyk,
        _ => Colors::Rgb,
    };
    let mut dict = picture_dict(key, width, height, 8);
    dict.set("Filter", "DCTDecode");
    if info.components == 4 && info.adobe {
        dict.set("Decode", (0..4).flat_map(|_| [Object::Integer(1), Object::Integer(0)]).collect::<Vec<_>>());
    }
    let mut main = Stream::new(dict, Vec::new());
    main.allows_compression = false;
    PictureStreams::new(main, None, Look { colors, bits: 8, icc: info.icc.map(std::sync::Arc::new) })
}

/// A picture kept packed as the file brought it: a PNG's own data (read
/// with its PNG predictor) or fax data.
fn packed_streams(key: &str, width: u32, height: u32, look: &crate::image::Look, packing: crate::image::Packing) -> PictureStreams {
    use crate::image::Packing;
    let mut dict = picture_dict(key, width, height, look.bits);
    match packing {
        Packing::Png => {
            dict.set("Filter", "FlateDecode");
            dict.set(
                "DecodeParms",
                dictionary! {
                    "Predictor" => 15,
                    "Colors" => look.colors.channels() as i64,
                    "BitsPerComponent" => look.bits as i64,
                    "Columns" => width as i64,
                },
            );
        }
        Packing::Fax { black_is_1 } => {
            dict.set("Filter", "CCITTFaxDecode");
            dict.set(
                "DecodeParms",
                dictionary! {
                    "K" => -1,
                    "Columns" => width as i64,
                    "Rows" => height as i64,
                    "BlackIs1" => black_is_1,
                },
            );
        }
    }
    let mut main = Stream::new(dict, Vec::new());
    main.allows_compression = false;
    PictureStreams::new(main, None, look.clone())
}

/// A look's PDF colour space: the device space, or the picture's own
/// profile (`icc`, its stream); a palette names its colours.
fn color_space(look: &crate::image::Look, icc: Option<lopdf::ObjectId>) -> Object {
    use crate::image::Colors;
    let device = match look.colors {
        Colors::Gray => "DeviceGray",
        Colors::Rgb | Colors::Indexed(_) => "DeviceRGB",
        Colors::Cmyk => "DeviceCMYK",
    };
    let base = match icc {
        Some(id) => Object::Array(vec![Object::Name(b"ICCBased".to_vec()), Object::Reference(id)]),
        None => Object::Name(device.as_bytes().to_vec()),
    };
    match &look.colors {
        Colors::Indexed(palette) => Object::Array(vec![
            Object::Name(b"Indexed".to_vec()),
            base,
            Object::Integer((palette.len() / 3).saturating_sub(1) as i64),
            Object::String(palette.clone(), lopdf::StringFormat::Hexadecimal),
        ]),
        _ => base,
    }
}

/// The stream of a look's colour profile (None when it has none).
fn icc_stream(look: &crate::image::Look) -> Option<Stream> {
    use crate::image::Colors;
    let icc = look.icc.as_ref()?;
    let (n, alternate) = match look.colors {
        Colors::Gray => (1, "DeviceGray"),
        Colors::Cmyk => (4, "DeviceCMYK"),
        _ => (3, "DeviceRGB"),
    };
    let mut stream = Stream::new(dictionary! { "N" => n, "Alternate" => alternate }, icc.to_vec());
    let _ = stream.compress();
    Some(stream)
}

/// The streams of a picture kept in the working file (the same dictionaries
/// `image_streams` writes); its packed bytes there are copied later.
fn in_file_streams(f: &crate::image::InFile) -> Option<PictureStreams> {
    use crate::image::InFileForm;
    let mut streams = match &f.form {
        InFileForm::Jpeg { .. } => jpeg_streams(&f.key, f.width, f.height, crate::image::jpeg_info_in_file(&f.file, f.main)?),
        InFileForm::Packed { look, packing } => packed_streams(&f.key, f.width, f.height, look, *packing),
        InFileForm::Pixels { look } => {
            let stream = |mut dict: lopdf::Dictionary, span: crate::image::Span| {
                if span.packed {
                    dict.set("Filter", "FlateDecode");
                }
                let mut s = Stream::new(dict, Vec::new());
                s.allows_compression = false;
                s
            };
            let main = stream(picture_dict(&f.key, f.width, f.height, look.bits), f.main);
            let mask = f.mask.map(|span| stream(mask_dict(f.width, f.height, look.alpha_bits()), span));
            PictureStreams::new(main, mask, look.clone())
        }
    };
    streams.main_later = Some(Later::File(f.file.clone(), f.main));
    streams.mask_later = streams.mask.as_ref().and(f.mask).map(|span| Later::File(f.file.clone(), span));
    Some(streams)
}

/// The file name a stored font is attached under: its original name
/// (without folders), with the right ending.
fn font_file_name(font: &crate::model::DocFont, bytes: &[u8]) -> String {
    let base = font.file_name.rsplit(['/', '\\']).next().unwrap_or("").trim();
    let ending = font_extension(bytes);
    if base.is_empty() {
        format!("{}.{ending}", font.family)
    } else if base.contains('.') {
        base.to_string()
    } else {
        format!("{base}.{ending}")
    }
}

/// A name not used by another attached file ("name (2).ttf", ...).
fn unique_name(files: &[(String, lopdf::ObjectId)], name: &str) -> String {
    let taken = |n: &str| files.iter().any(|(f, _)| f == n);
    if !taken(name) {
        return name.to_string();
    }
    let (stem, ending) = name.rsplit_once('.').map_or((name, ""), |(s, e)| (s, e));
    (2..)
        .map(|i| if ending.is_empty() { format!("{stem} ({i})") } else { format!("{stem} ({i}).{ending}") })
        .find(|n| !taken(n))
        .unwrap_or_default()
}

/// What a stored font is, for the attachment list: "Source Sans 3 —
/// variable font, upright, weight 200–900 — SIL Open Font License".
fn describe_font(font: &crate::model::DocFont, bytes: &[u8]) -> String {
    let info = crate::fonts::face_info(bytes, 0);
    let family = if font.family == crate::text::BUILTIN_FILE_FAMILY { crate::fonts::BUILTIN_FAMILY } else { font.family.as_str() };
    let kind = match &info {
        Some(i) if i.variable => {
            let (low, high) = (i.weight.0.round() as i64, i.weight.1.round() as i64);
            let slant = if i.italic { "italic" } else { "upright" };
            if low == high {
                format!("variable font, {slant}")
            } else {
                format!("variable font, {slant}, weight {low}–{high}")
            }
        }
        _ => font.style.clone(),
    };
    let license = match &font.sharing {
        crate::fonts::Sharing::Open(license) => license.as_str(),
        _ => "stored at the user's request",
    };
    format!("{family} — {kind} — {license}")
}

/// Plain ASCII for the old-style file name field (other characters → _).
fn ascii_only(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii() && !c.is_ascii_control() { c } else { '_' }).collect()
}

/// A PDF text string: plain when ASCII, otherwise UTF-16 with a byte order
/// mark (the PDF way for any language).
fn text_string(s: &str) -> Object {
    if s.is_ascii() {
        return Object::string_literal(s);
    }
    let mut bytes = vec![0xFE, 0xFF];
    for unit in s.encode_utf16() {
        bytes.extend_from_slice(&unit.to_be_bytes());
    }
    Object::String(bytes, lopdf::StringFormat::Hexadecimal)
}

/// Simple error type for now: any underlying error, boxed.
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Model segments as a kurbo path in points (y down, like the model).
fn pt_path(segments: &[Segment]) -> kurbo::BezPath {
    let pt = |p: Point| kurbo::Point::new(p.x.to_pt(), p.y.to_pt());
    let mut path = kurbo::BezPath::new();
    for segment in segments {
        match *segment {
            Segment::Move { to } => path.move_to(pt(to)),
            Segment::Line { to } => path.line_to(pt(to)),
            Segment::Curve { c1, c2, to } => path.curve_to(pt(c1), pt(c2), pt(to)),
            Segment::Close => path.close_path(),
        }
    }
    path
}

/// The one place where we turn a number into a PDF real number.
fn real(pt: f64) -> Object {
    Object::Real(pt as f32)
}

/// Format a length as PDF points with up to 5 decimals (trailing zeros dropped).
/// A point is 127,000 units, so most values have endless decimals: this is the one
/// place where they are cut, at most 0.000005 pt (0.0000018 mm) from the exact value.
/// Whole-number arithmetic, so the same length always gives the same text.
fn fmt_pt(l: Length) -> String {
    // Hundred-thousandths of a point, rounded half away from zero.
    let scaled = l.units().abs() as i128 * 100_000;
    let per = Length::UNITS_PER_POINT as i128;
    let rounded = (scaled * 2 + per) / (per * 2);
    let sign = if l.units() < 0 && rounded != 0 { "-" } else { "" };
    let whole = rounded / 100_000;
    let fraction = rounded % 100_000;
    if fraction == 0 {
        return format!("{sign}{whole}");
    }
    let digits = format!("{fraction:05}");
    format!("{sign}{whole}.{}", digits.trim_end_matches('0'))
}

/// A plain number with up to 5 decimals (picture matrices).
fn fmt_num(v: f64) -> String {
    let s = format!("{v:.5}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" || s.is_empty() { "0".to_string() } else { s.to_string() }
}

/// A turn matrix's number: 9 decimals, so even on the largest page (14,400
/// pt) a turned point is off by less than 0.00002 pt.
fn fmt_coef(v: f64) -> String {
    let s = format!("{v:.9}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" || s.is_empty() { "0".to_string() } else { s.to_string() }
}

/// Tile mode: the tiles covering the box `b`, starting at `first` (at most
/// 10,000, so a tiny tile cannot make a huge file).
pub(crate) fn tile_rects(first: [f64; 4], b: [f64; 4]) -> Vec<[f64; 4]> {
    let (w, h) = (first[2] - first[0], first[3] - first[1]);
    let mut out = Vec::new();
    if w <= 0.0 || h <= 0.0 {
        return out;
    }
    let mut y = first[1];
    while y < b[3] && out.len() < 10_000 {
        let mut x = first[0];
        while x < b[2] && out.len() < 10_000 {
            out.push([x, y, x + w, y + h]);
            x += w;
        }
        y += h;
    }
    out
}

/// Writes one page's drawing instructions. The model measures y from the top;
/// PDF measures from the bottom. The flip happens here, in one place (`y`).
struct PageWriter<'a> {
    doc: &'a Document,
    page: &'a Page,
    fonts: &'a mut FontSet,
    out: String,
    /// Inside a text block: where the last line started (PDF x, y), so the
    /// next line is a step from it (`Td`), as importers expect for one text.
    line_start: Option<(Length, Length)>,
    /// The pictures the document uses, in order: picture n is `/Im<n+1>`.
    images: std::sync::Arc<Vec<String>>,
    /// The object being drawn (its picture may have an exact place).
    drawing: Option<crate::model::Id>,
}

impl PageWriter<'_> {
    /// A model y (from the top) as a PDF y (from the bottom).
    fn y(&self, y: Length) -> Length {
        Length::from_units(self.page.height.units() - y.units())
    }

    fn point(&mut self, p: Point, op: &str) {
        let y = self.y(p.y);
        self.out.push_str(&format!("{} {} {op}\n", fmt_pt(p.x), fmt_pt(y)));
    }

    fn color(&mut self, c: Color, op: &str) {
        self.out.push_str(&format!(
            "{:.4} {:.4} {:.4} {op}\n",
            c.r as f64 / 255.0,
            c.g as f64 / 255.0,
            c.b as f64 / 255.0,
        ));
    }

    /// A shape: its color fill, then its picture (clipped to the shape),
    /// then its outline on top. `kind` gives the box the picture sits in.
    fn painted(&mut self, style: &Style, kind: &ObjectKind, segments: &[Segment], shape: impl Fn(&mut Self)) {
        // Outlines on chosen sides (rectangles and frames) are drawn after
        // the fill and picture, on their own.
        let sides = style.stroke.filter(|k| k.sides.is_some()).zip(crate::model::box_corner(kind));
        let stripped;
        let style = if sides.is_some() {
            stripped = Style { stroke: None, ..style.clone() };
            &stripped
        } else {
            style
        };
        match &style.image {
            None => self.painted_plain(style, segments, &shape),
            Some(fill) => {
                self.painted_plain(&Style { fill: style.fill, stroke: None, image: None }, segments, &shape);
                self.image(fill, kind, &shape);
                self.painted_plain(&Style { fill: None, stroke: style.stroke, image: None }, segments, &shape);
            }
        }
        if let Some((stroke, corner)) = sides {
            self.sides(&stroke, corner, segments, &shape);
        }
    }

    /// Outlines on chosen sides of a rectangle or frame (Step 17b), as on
    /// screen: square corners = one filled band per side (dashed: dashes
    /// along each band's middle); rounded or cut corners = the outline at
    /// each side's width, cut to that side's wedge.
    fn sides(&mut self, stroke: &crate::model::Stroke, corner: crate::model::Corner, segments: &[Segment], shape: &dyn Fn(&mut Self)) {
        use crate::geometry::{dash_pieces, side_bands, side_lines, side_wedge};
        use crate::model::{Stroke, StrokePlace};
        let b = kurbo::Shape::bounding_box(&pt_path(segments));
        let widths = stroke.side_widths().map(|w| w.map(|w| w.to_pt()));
        let place = stroke.place_on(segments);
        if corner.is_square() {
            if stroke.dash_pattern().is_empty() {
                let bands = side_bands(b, widths, place);
                if bands.elements().is_empty() {
                    return;
                }
                self.out.push_str("q\n");
                self.color(stroke.color, "rg");
                self.bez_path(&bands, Length::ZERO, Length::ZERO);
                self.out.push_str("f\nQ\n");
            } else {
                for (line, w) in side_lines(b, widths, place) {
                    let one = Stroke { width: Length::from_pt(w), place: StrokePlace::Centre, sides: None, ..*stroke };
                    let pieces = dash_pieces(&one, &line, 1.0).unwrap_or(line);
                    self.out.push_str("q\n");
                    self.stroke_settings(&one, one.width);
                    self.bez_path(&pieces, Length::ZERO, Length::ZERO);
                    self.out.push_str("S\nQ\n");
                }
            }
            return;
        }
        for (i, w) in stroke.side_widths().into_iter().enumerate() {
            let Some(w) = w else { continue };
            let one = Stroke { width: w, sides: None, ..*stroke };
            if let Some(pieces) = crate::geometry::side_dash_pieces(&one, &pt_path(segments), place, 1.0, b, i) {
                let centred = Stroke { place: StrokePlace::Centre, ..one };
                self.out.push_str("q\n");
                self.stroke_settings(&centred, w);
                self.bez_path(&pieces, Length::ZERO, Length::ZERO);
                self.out.push_str("S\nQ\n");
                continue;
            }
            self.out.push_str("q\n");
            self.bez_path(&side_wedge(b, i), Length::ZERO, Length::ZERO);
            self.out.push_str("W n\n");
            let one = Stroke { width: w, sides: None, ..*stroke };
            self.painted_plain(&Style { fill: None, stroke: Some(one), image: None }, segments, shape);
            self.out.push_str("Q\n");
        }
    }

    /// The graphics state `/SMn` that lets a photo's background show what is
    /// below (Step 22): the photo's see-through channel, drawn exactly where
    /// the photo is. (In the PDF for print it is part of the picture.)
    fn soft_mask(&mut self, fill: &crate::model::ImageFill, b: [f64; 4]) -> Option<usize> {
        let clear = fill.clear?;
        let from = fill.image.clone();
        let data = self.doc.image_data.get(&from)?;
        let used = &mut self.fonts.used_masks;
        let index = used.iter().position(|u| u.0 == from && u.1 == clear).unwrap_or_else(|| {
            used.push((from, clear));
            used.len() - 1
        });
        let rect = crate::image::placement(&crate::model::ImageFill { image: String::new(), ..fill.clone() }, data.shown_size(), b);
        let tiles = if fill.mode == crate::model::ImageMode::Tile { tile_rects(rect, b) } else { vec![rect] };
        let h = self.page.height.to_pt();
        let mut drawn = String::new();
        for r in tiles {
            let m = crate::image::raw_matrix(data.orientation(), r);
            let cm = [m[0], -m[1], -m[2], m[3], m[2] + m[4], h - m[3] - m[5]];
            let n: Vec<String> = cm.iter().map(|v| fmt_num(*v)).collect();
            drawn.push_str(&format!("q\n{} cm\n/Ma{} Do\nQ\n", n.join(" "), index + 1));
        }
        self.fonts.soft_masks.push(drawn);
        Some(self.fonts.soft_masks.len())
    }

    /// A picture inside the shape's outline (the outline is the clip).
    fn image(&mut self, fill: &crate::model::ImageFill, kind: &ObjectKind, shape: &impl Fn(&mut Self)) {
        let Some(index) = self.images.iter().position(|k| *k == fill.image) else { return };
        let Some(data) = self.doc.image_data.get(&fill.image) else { return };
        let Some(b) = crate::turn::own_box(kind) else { return };
        let b = [b.left.to_pt(), b.top.to_pt(), b.right.to_pt(), b.bottom.to_pt()];
        let exact = self.drawing.and_then(|id| self.fonts.exact_pictures.get(&id)).copied();
        let rect = exact.unwrap_or_else(|| crate::image::placement(fill, data.shown_size(), b));
        self.out.push_str("q\n");
        shape(self);
        self.out.push_str("W n\n");
        let h = self.page.height.to_pt();
        let mut tiles = vec![rect];
        if fill.mode == crate::model::ImageMode::Tile {
            tiles = tile_rects(rect, b);
        }
        let mut drawn = String::new();
        for r in &tiles {
            let r = *r;
            // Our matrix maps the stored picture's unit square (u right, v
            // down) onto the page (y down); a PDF picture's unit square has
            // its first row at the top (u = a, v = 1 - b) and y goes up.
            let m = crate::image::raw_matrix(data.orientation(), r);
            let cm = [m[0], -m[1], -m[2], m[3], m[2] + m[4], h - m[3] - m[5]];
            let n: Vec<String> = cm.iter().map(|v| fmt_num(*v)).collect();
            drawn.push_str(&format!("q\n{} cm\n/Im{} Do\nQ\n", n.join(" "), index + 1));
        }
        match self.soft_mask(fill, b) {
            // As one group: a picture's own see-through channel would
            // replace the graphics state's.
            Some(k) => {
                self.out.push_str(&format!("/SM{k} gs\n"));
                self.as_group(|w| w.out.push_str(&drawn));
            }
            None => self.out.push_str(&drawn),
        }
        self.out.push_str("Q\n");
    }

    /// Set the colors, let `shape` write the outline, then fill and/or stroke it.
    /// An outline lying inside or outside (Step 17b) is stroked twice as wide
    /// on its own, cut by the shape's edge (inside: the shape; outside: a
    /// huge box with the shape cut out, even-odd).
    fn painted_plain(&mut self, style: &Style, segments: &[Segment], shape: &dyn Fn(&mut Self)) {
        use crate::model::StrokePlace;
        let place = style.stroke.map_or(StrokePlace::Centre, |k| k.place_on(segments));
        if let (Some(stroke), true) = (style.stroke, place != StrokePlace::Centre) {
            if style.fill.is_some() {
                self.painted_plain(&Style { fill: style.fill, stroke: None, image: None }, segments, shape);
            }
            // Dashes (and their ends): a line of the normal width along the
            // edge moved inward or outward by half the width, so dots stay
            // round and dashes are measured along the line itself.
            if !stroke.dash_pattern().is_empty() {
                let half = stroke.width.to_pt() / 2.0;
                let outward = if place == StrokePlace::Outside { half } else { -half };
                let moved = crate::geometry::offset_closed(&pt_path(segments), outward, stroke.join);
                let moved = crate::geometry::dash_pieces(&stroke, &moved, 1.0).unwrap_or(moved);
                self.out.push_str("q\n");
                self.stroke_settings(&stroke, stroke.width);
                self.bez_path(&moved, Length::ZERO, Length::ZERO);
                self.out.push_str("S\nQ\n");
                return;
            }
            self.out.push_str("q\n");
            if place == StrokePlace::Outside {
                let r = fmt_num(GROUP_REACH);
                let d = fmt_num(2.0 * GROUP_REACH);
                self.out.push_str(&format!("-{r} -{r} {d} {d} re\n"));
            }
            shape(self);
            self.out.push_str(if place == StrokePlace::Outside { "W* n\n" } else { "W n\n" });
            self.stroke_settings(&stroke, Length::from_units(stroke.width.units() * 2));
            shape(self);
            self.out.push_str("S\nQ\n");
            return;
        }
        // Arrowheads (Step 17c): the line, stopping under the heads, then
        // each head filled in the line's color.
        if let Some(arrows) = style.stroke.and_then(|k| crate::geometry::arrows(&k, &pt_path(segments), 1.0)) {
            let stroke = style.stroke.expect("arrows come from the stroke");
            if style.fill.is_some() {
                self.painted_plain(&Style { fill: style.fill, stroke: None, image: None }, segments, shape);
            }
            self.out.push_str("q\n");
            if !arrows.line.elements().is_empty() {
                let line = crate::geometry::dash_pieces(&stroke, &arrows.line, 1.0).unwrap_or(arrows.line);
                self.stroke_settings(&stroke, stroke.width);
                self.bez_path(&line, Length::ZERO, Length::ZERO);
                self.out.push_str("S\n");
            }
            self.color(stroke.color, "rg");
            for head in &arrows.heads {
                self.bez_path(head, Length::ZERO, Length::ZERO);
                self.out.push_str("f\n");
            }
            self.out.push_str("Q\n");
            return;
        }
        // Dashed outlines are written from the shape's own points, so the
        // dashes run the same way round as on screen (a rectangle's "re"
        // would start at another corner); fitted to the corners they are
        // separate pieces (each side has its own lengths, which PDF's one
        // dash pattern cannot say).
        let dashed = style.stroke.filter(|k| !k.dash_pattern().is_empty());
        if let Some(pieces) = dashed.map(|k| crate::geometry::dash_pieces(&k, &pt_path(segments), 1.0).unwrap_or_else(|| pt_path(segments))) {
            if style.fill.is_some() {
                self.painted_plain(&Style { fill: style.fill, stroke: None, image: None }, segments, shape);
            }
            if let Some(stroke) = style.stroke {
                self.out.push_str("q\n");
                self.stroke_settings(&stroke, stroke.width);
                self.bez_path(&pieces, Length::ZERO, Length::ZERO);
                self.out.push_str("S\nQ\n");
            }
            return;
        }
        let op = match (style.fill.is_some(), style.stroke.is_some()) {
            (true, true) => "B",
            (true, false) => "f",
            (false, true) => "S",
            (false, false) => return, // invisible: write nothing
        };
        self.out.push_str("q\n");
        if let Some(fill) = style.fill {
            self.color(fill, "rg");
        }
        if let Some(stroke) = style.stroke {
            self.stroke_settings(&stroke, stroke.width);
        }
        shape(self);
        self.out.push_str(op);
        self.out.push_str("\nQ\n");
    }

    /// An outline's color, width, corners, ends and dashes. PDF's defaults
    /// (sharp corners, flat ends, solid) need no instruction.
    fn stroke_settings(&mut self, stroke: &crate::model::Stroke, width: Length) {
        use crate::model::Cap;
        self.color(stroke.color, "RG");
        self.out.push_str(&format!("{} w\n", fmt_pt(width)));
        match stroke.join {
            Join::Sharp => {}
            Join::Round => self.out.push_str("1 j\n"),
            Join::Cut => self.out.push_str("2 j\n"),
        }
        match stroke.drawn_cap() {
            Cap::Flat => {}
            Cap::Round => self.out.push_str("1 J\n"),
            Cap::Square => self.out.push_str("2 J\n"),
        }
        let pattern = stroke.dash_pattern();
        if !pattern.is_empty() && !stroke.fits_dashes() {
            let n: Vec<String> = pattern.iter().map(|v| fmt_num(*v)).collect();
            self.out.push_str(&format!("[{}] 0 d\n", n.join(" ")));
        }
    }

    fn objects(&mut self, objects: &[DocObject]) {
        for object in objects.iter().filter(|o| !o.hidden) {
            // A see-through object (Step 17a): its opacity as a graphics
            // state, and the object as one transparency group, so it fades
            // as one piece (an outline does not show the fill through it).
            let faded = object.faded();
            if faded {
                let n = self.fonts.alpha(object.opacity);
                self.out.push_str(&format!("q\n/GS{n} gs\n"));
            }
            // A turned or mirrored shape: drawn upright inside a matrix that
            // turns it (text and pictures turn with it, exactly).
            let turned = crate::turn::matrix_pt(&object.kind);
            if let Some(m) = turned {
                // Our matrix works with y down; the PDF's y goes up from the
                // page's bottom: flip, turn, flip back.
                let h = self.page.height.to_pt();
                let flip = kurbo::Affine::new([1.0, 0.0, 0.0, -1.0, 0.0, h]);
                let c = (flip * m * flip).as_coeffs();
                let n: Vec<String> = c.iter().enumerate().map(|(i, v)| if i < 4 { fmt_coef(*v) } else { fmt_num(*v) }).collect();
                self.out.push_str(&format!("q\n{} cm\n", n.join(" ")));
            }
            let own_group = matches!(object.kind, ObjectKind::Group(_) | ObjectKind::Frame(_));
            if faded && !own_group {
                self.as_group(|w| w.object(object));
            } else {
                self.object(object);
            }
            if turned.is_some() {
                self.out.push_str("Q\n");
            }
            if faded {
                self.out.push_str("Q\n");
            }
        }
    }

    fn object(&mut self, object: &DocObject) {
        self.drawing = Some(object.id);
        {
            match &object.kind {
                // A group: its contents as one transparency group (Step
                // 16d), so importers such as Scribus keep them together.
                ObjectKind::Group(g) => self.as_group(|w| w.objects(&g.children)),
                // A frame: its box first, then its contents on top, together
                // as one transparency group. The box like a rectangle
                // (turned with the frame); the contents carry their own turns.
                ObjectKind::Frame(f) => self.as_group(|w| {
                    w.objects(&[DocObject::new(object.id, ObjectKind::Rect(f.as_box()))]);
                    w.objects(&f.children);
                }),
                ObjectKind::Rect(r) if !r.corner.is_sharp() => {
                    self.painted(&r.style, &object.kind, &rect_segments(r), |w| w.segments(&rect_segments(r)))
                }
                ObjectKind::Rect(r) => self.painted(&r.style, &object.kind, &rect_segments(r), |w| {
                    let bottom = w.y(Length::from_units(r.y.units() + r.height.units()));
                    w.out.push_str(&format!(
                        "{} {} {} {} re\n",
                        fmt_pt(r.x),
                        fmt_pt(bottom),
                        fmt_pt(r.width),
                        fmt_pt(r.height),
                    ));
                }),
                ObjectKind::Ellipse(e) => {
                    self.painted(&e.style, &object.kind, &ellipse_segments(e), |w| w.segments(&ellipse_segments(e)))
                }
                ObjectKind::Path(p) => self.painted(&p.style, &object.kind, &p.segments, |w| w.segments(&p.segments)),
                ObjectKind::Text(t) => self.text(t),
            }
        }
    }

    /// Write what `draw` draws as one transparency group: a form XObject
    /// (`/GrN`, same coordinates as the page) whose Group is a plain
    /// (non-isolated, non-knockout) transparency group, so it looks exactly
    /// as if drawn straight onto the page. Importers that build objects from
    /// a PDF (Scribus) make a group of it. Nothing drawn: nothing written.
    fn as_group(&mut self, draw: impl FnOnce(&mut Self)) {
        let outer = std::mem::take(&mut self.out);
        let line_start = self.line_start.take();
        draw(self);
        let inner = std::mem::replace(&mut self.out, outer);
        self.line_start = line_start;
        if inner.trim().is_empty() {
            return;
        }
        self.fonts.groups.push(inner);
        self.out.push_str(&format!("/Gr{} Do\n", self.fonts.groups.len()));
    }

    /// A text frame: every glyph at its exact place, as text in an embedded
    /// font (or as filled shapes when the font may not be embedded).
    fn text(&mut self, frame: &TextFrame) {
        // A frame of a long text that looks as it did at the last save.
        let key = frame.flow.placed().filter(|p| !p.master).map(|p| (p.drawn, frame.x.units(), frame.y.units(), self.page.height.units()));
        if let Some(drawing) = key.and_then(|k| self.fonts.drawing(&k)) {
            self.out.push_str(&drawing);
            self.line_start = None;
            return;
        }
        let from = self.out.len();
        if self.text_drawn(frame) {
            if let Some(key) = key {
                self.fonts.keep_drawing(key, &self.out[from..]);
            }
        }
        self.line_start = None;
    }

    /// Draws the text; false when a font file is missing.
    fn text_drawn(&mut self, frame: &TextFrame) -> bool {
        let mut complete = true;
        let layout = crate::text::layout(self.doc, frame);
        // The whole frame is one PDF text block (BT ... ET), with the font,
        // size and color switched inside it, so importers see one piece of
        // text. Shapes (fonts that may not be embedded) close it for a moment.
        let mut open = false;
        let mut current: Option<(usize, u32, Color)> = None; // font, size bits, color
        for run in &layout.runs {
            if run.glyphs.is_empty() {
                continue;
            }
            let texts: HashMap<u32, &str> = run.texts.iter().collect();
            let at = |gx: f32, gy: f32| {
                (frame.x + Length::from_pt(gx as f64), frame.y + Length::from_pt(gy as f64))
            };
            match self.fonts.face(self.doc, run) {
                FaceUse::Missing => complete = false,
                FaceUse::Text(font) => {
                    if !open {
                        self.out.push_str("q\nBT\n");
                        open = true;
                        current = None;
                        self.line_start = None;
                    }
                    let (old_font, old_size, old_color) = match current {
                        Some((f, s, c)) => (Some(f), Some(s), Some(c)),
                        None => (None, None, None),
                    };
                    if old_color != Some(run.color) {
                        self.color(run.color, "rg");
                    }
                    if old_font != Some(font) || old_size != Some(run.size.to_bits()) {
                        self.out.push_str(&format!("/{} {} Tf\n", self.fonts.name(font), fmt_size(run.size)));
                    }
                    current = Some((font, run.size.to_bits(), run.color));
                    self.glyph_lines(run, font, &texts, &at);
                }
                FaceUse::Shapes(bytes) => {
                    if open {
                        self.out.push_str("ET\nQ\n");
                        open = false;
                    }
                    self.out.push_str("q\n");
                    self.color(run.color, "rg");
                    for &(glyph, gx, gy) in &run.glyphs {
                        let Some(outline) = crate::text::glyph_outline(&bytes, run, glyph) else { continue };
                        let (x, y) = at(gx, gy);
                        self.bez_path(&outline, x, y);
                    }
                    self.out.push_str("f\nQ\n");
                }
            }
        }
        if open {
            self.out.push_str("ET\nQ\n");
        }
        // Underlines and strike-through lines: filled boxes.
        for (r, c) in &layout.lines {
            let left = frame.x + Length::from_pt(r[0] as f64);
            let bottom = self.y(frame.y + Length::from_pt(r[3] as f64));
            let (w, h) = (Length::from_pt((r[2] - r[0]) as f64), Length::from_pt((r[3] - r[1]) as f64));
            self.out.push_str("q\n");
            self.color(*c, "rg");
            self.out.push_str(&format!("{} {} {} {} re f\nQ\n", fmt_pt(left), fmt_pt(bottom), fmt_pt(w), fmt_pt(h)));
        }
        complete
    }

    /// One run's glyphs: one TJ per line (a new one where a glyph sits higher
    /// or lower, e.g. an accent placed by the font). `pen` is where the viewer
    /// will put the next glyph: the last glyph plus its listed width plus our
    /// correction, so rounding never adds up.
    fn glyph_lines(
        &mut self,
        run: &crate::text::GlyphRun,
        font: usize,
        texts: &HashMap<u32, &str>,
        at: &dyn Fn(f32, f32) -> (Length, Length),
    ) {
        let size = run.size as f64;
        let mut line: Option<(f32, f64)> = None; // (baseline, pen x in pt)
        for &(glyph, gx, gy) in &run.glyphs {
            let cid = self.fonts.cid(font, glyph, texts.get(&glyph).copied());
            let (x, y) = at(gx, gy);
            let x_pt = x.to_pt();
            let width = self.fonts.width(font, cid) as f64 * size / 1000.0;
            match line {
                Some((baseline, pen)) if baseline == gy => {
                    // A TJ number moves LEFT by 1/1000 of the size.
                    let adjust = round3((pen - x_pt) * 1000.0 / size);
                    if adjust != 0.0 {
                        self.out.push_str(&format!(" {}", fmt_adjust(adjust)));
                    }
                    let placed = pen - adjust * size / 1000.0;
                    self.out.push_str(&format!(" <{cid:04X}>"));
                    line = Some((gy, placed + width));
                }
                _ => {
                    if line.is_some() {
                        self.out.push_str("] TJ\n");
                    }
                    let y = self.y(y);
                    match self.line_start {
                        // A step from the last line's start (exact: whole units).
                        Some((lx, ly)) => self.out.push_str(&format!("{} {} Td [<{cid:04X}>", fmt_pt(x - lx), fmt_pt(y - ly))),
                        None => self.out.push_str(&format!("1 0 0 1 {} {} Tm [<{cid:04X}>", fmt_pt(x), fmt_pt(y))),
                    }
                    self.line_start = Some((x, y));
                    line = Some((gy, x_pt + width));
                }
            }
        }
        if line.is_some() {
            self.out.push_str("] TJ\n");
        }
    }

    /// A glyph outline (points, y down, from its origin) placed at (x, y).
    fn bez_path(&mut self, path: &kurbo::BezPath, x: Length, y: Length) {
        use kurbo::PathEl;
        let p = |q: kurbo::Point| Point { x: x + Length::from_pt(q.x), y: y + Length::from_pt(q.y) };
        let mut last = kurbo::Point::ZERO;
        for el in path.elements() {
            match *el {
                PathEl::MoveTo(a) => {
                    self.point(p(a), "m");
                    last = a;
                }
                PathEl::LineTo(a) => {
                    self.point(p(a), "l");
                    last = a;
                }
                PathEl::QuadTo(c, a) => {
                    let cubic = kurbo::QuadBez::new(last, c, a).raise();
                    self.curve(p(cubic.p1), p(cubic.p2), p(a));
                    last = a;
                }
                PathEl::CurveTo(c1, c2, a) => {
                    self.curve(p(c1), p(c2), p(a));
                    last = a;
                }
                PathEl::ClosePath => self.out.push_str("h\n"),
            }
        }
    }

    fn segments(&mut self, segments: &[Segment]) {
        for segment in segments {
            match *segment {
                Segment::Move { to } => self.point(to, "m"),
                Segment::Line { to } => self.point(to, "l"),
                Segment::Curve { c1, c2, to } => self.curve(c1, c2, to),
                Segment::Close => self.out.push_str("h\n"),
            }
        }
    }

    fn curve(&mut self, c1: Point, c2: Point, to: Point) {
        let (y1, y2, y3) = (self.y(c1.y), self.y(c2.y), self.y(to.y));
        self.out.push_str(&format!(
            "{} {} {} {} {} {} c\n",
            fmt_pt(c1.x),
            fmt_pt(y1),
            fmt_pt(c2.x),
            fmt_pt(y2),
            fmt_pt(to.x),
            fmt_pt(y3),
        ));
    }
}

/// The drawing instructions of one page's own objects.
/// Objects are written back to front; groups are written as their children.
fn objects_content(doc: &Document, page: &Page, fonts: &mut FontSet) -> String {
    let images = fonts.used_images.get_or_insert_with(|| std::sync::Arc::new(crate::image::used_images(doc))).clone();
    let mut writer = PageWriter {
        doc,
        page,
        fonts,
        out: String::new(),
        line_start: None,
        images,
        drawing: None,
    };
    writer.objects(&page.objects);
    writer.out
}

/// Everything an object paints, also contents sticking out of a frame.
pub(crate) fn painted_extent(object: &DocObject) -> Option<Bounds> {
    let own = bounds(object);
    let inner = object
        .children()
        .iter()
        .filter_map(painted_extent)
        .reduce(Bounds::union);
    match (own, inner) {
        (Some(a), Some(b)) => Some(a.union(b)),
        (a, b) => a.or(b),
    }
}

/// Overlap with some area (only touching at an edge does not count).
pub(crate) fn overlaps(a: &Bounds, b: &Bounds) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

/// The drawing instructions of the page at `index` (what any PDF viewer
/// shows). With facing pages, the objects of the other page of the spread
/// that reach onto this page are printed too (moved by the page offset;
/// the page edge cuts them off). The left page's objects lie below the right
/// page's, as on screen.
pub(crate) fn page_content(doc: &Document, index: usize, fonts: &mut FontSet) -> String {
    page_content_with(doc, index, fonts, crate::aids::Sides::default())
}

/// `page_content`, taking the partner's objects that reach into the page
/// grown by `grow` (Export for print: into its bleed).
fn page_content_with(doc: &Document, index: usize, fonts: &mut FontSet, grow: crate::aids::Sides) -> String {
    let masters = masters_content(doc, index, fonts);
    masters + &own_content_with(doc, index, fonts, grow)
}

/// The master objects a page shows (Step 21): each master side is drawn
/// ONCE as a group (`/GrN`) that every page using it draws; in a spread the
/// other page's master too (moved by the page offset; the page edge cuts
/// it), the left page's below the right page's.
fn masters_content(doc: &Document, index: usize, fonts: &mut FontSet) -> String {
    let page = &doc.pages[index];
    let form = |of: usize, fonts: &mut FontSet| -> Option<usize> {
        let master = doc.pages[of].master.and_then(|id| doc.master(id))?;
        let side = pages::side(doc, of);
        // Pages that detached some master objects (Step 21b-2) get their
        // own drawing of the rest; all others share one.
        let objects = doc.master_objects(of);
        if objects.is_empty() {
            return None;
        }
        let gone: Vec<crate::model::Id> = master.side(side).iter().map(|o| o.id).filter(|id| doc.pages[of].detached.contains(id)).collect();
        // A master holding page numbers (Step 21c) is drawn for each page.
        // So is one whose automatic page numbers change sides.
        let numbered = (crate::text::any_fields(&objects) || crate::numbers::any_mirrored(&objects)).then_some(of);
        let key = (master.id, master.side_page(side).id == master.left.id, page.height.units(), gone, numbered);
        if let Some(&n) = fonts.masters.get(&key) {
            return Some(n);
        }
        // Written with this page's height, so the y flip matches.
        let on = Page { objects: objects.to_vec(), ..page.clone() };
        let inner = crate::text::on_page_at(doc, of, || objects_content(doc, &on, fonts));
        if inner.trim().is_empty() {
            return None;
        }
        fonts.groups.push(inner);
        let n = fonts.groups.len();
        fonts.masters.insert(key, n);
        Some(n)
    };
    let own = form(index, fonts).map(|n| format!("/Gr{n} Do\n")).unwrap_or_default();
    let Some((other, dx)) = pages::partner(doc, index) else {
        return own;
    };
    let shifted = form(other, fonts).map(|n| format!("q\n1 0 0 1 {} 0 cm\n/Gr{n} Do\nQ\n", fmt_pt(dx))).unwrap_or_default();
    if pages::side(doc, index) == pages::Side::Left {
        own + &shifted
    } else {
        shifted + &own
    }
}

/// The page's own objects (and its spread partner's reaching onto it).
fn own_content_with(doc: &Document, index: usize, fonts: &mut FontSet, grow: crate::aids::Sides) -> String {
    let page = &doc.pages[index];
    let own = crate::text::on_page_at(doc, index, || objects_content(doc, page, fonts));
    let Some((other, dx)) = pages::partner(doc, index) else {
        return own;
    };
    let other_page = &doc.pages[other];
    let this_box = Bounds {
        left: -dx - grow.left,
        top: -grow.top,
        right: page.width - dx + grow.right,
        bottom: page.height + grow.bottom,
    };
    let reaching: Vec<DocObject> = other_page
        .objects
        .iter()
        .filter(|o| painted_extent(o).is_some_and(|b| overlaps(&b, &this_box)))
        .cloned()
        .collect();
    if reaching.is_empty() {
        return own;
    }
    // Written with this page's height, so the y flip matches (tops line up).
    let borrowed = Page {
        objects: reaching,
        ..page.clone()
    };
    let shifted = format!("q\n1 0 0 1 {} 0 cm\n{}Q\n", fmt_pt(dx), crate::text::on_page_at(doc, other, || objects_content(doc, &borrowed, fonts)));
    if pages::side(doc, index) == pages::Side::Left {
        own + &shifted
    } else {
        shifted + &own
    }
}

/// A copy of the document where every page holds its master objects as its
/// own (at the back, with new IDs) and there are no masters (PDF for print).
pub(crate) fn flatten_masters(doc: &Document) -> Document {
    let mut flat = doc.clone();
    if flat.masters.is_empty() {
        return flat;
    }
    for i in 0..flat.pages.len() {
        let mut copies = flat.master_objects(i).to_vec();
        for o in &mut copies {
            flat.renumber(o);
        }
        let page = &mut flat.pages[i];
        copies.append(&mut page.objects);
        page.objects = copies;
        page.master = None;
    }
    flat.masters.clear();
    flat
}

/// How far a group's box reaches from the page's corner (points): more than
/// the largest page PDF allows, so nothing drawn is ever cut off.
const GROUP_REACH: f64 = 30_000.0;

/// What the fingerprint covers: the pages' drawings, then the groups'.
pub(crate) fn with_groups(contents: &[Vec<u8>], groups: &[String]) -> Vec<Vec<u8>> {
    contents.iter().cloned().chain(groups.iter().map(|g| g.clone().into_bytes())).collect()
}

fn fnv1a(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Collapse every run of whitespace to one space and trim both ends, so that
/// harmless reformatting by another program does not count as a change.
fn normalize(content: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(content.len());
    let mut pending_space = false;
    for &b in content {
        if b.is_ascii_whitespace() || b == 0 {
            pending_space = true;
        } else {
            if pending_space && !out.is_empty() {
                out.push(b' ');
            }
            pending_space = false;
            out.push(b);
        }
    }
    out
}

/// A short fingerprint of the drawing instructions of all pages.
/// Not a security feature: it only detects that another program changed the pages.
/// The prefix names the algorithm, so it can be replaced later.
pub(crate) fn fingerprint(page_contents: &[Vec<u8>]) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    hash = fnv1a(hash, &(page_contents.len() as u64).to_le_bytes());
    for content in page_contents {
        let normalized = normalize(content);
        hash = fnv1a(hash, &(normalized.len() as u64).to_le_bytes());
        hash = fnv1a(hash, &normalized);
    }
    format!("fnv1a64:{hash:016x}")
}

/// Build the PDF file for a document and return its bytes.
pub fn to_pdf_bytes(doc: &Document) -> Result<Vec<u8>> {
    to_pdf_with_layout(doc).map(|(bytes, _)| bytes)
}

/// The whole file (as `to_pdf_bytes`) and where its big parts are, so later
/// saves can add only the changes (`crate::update`).
pub fn to_pdf_with_layout(doc: &Document) -> Result<(Vec<u8>, crate::update::FileLayout)> {
    let mut out = Vec::new();
    let written = crate::update::Prepared::whole(doc)?.write(&mut out)?;
    Ok((out, written.layout))
}

/// The pages' drawings packed, on several cores (None: `skip`ped ones).
fn packed_pages(contents: &[Vec<u8>], skip: impl Fn(usize) -> bool + Sync) -> Vec<Option<Stream>> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 4);
    let part = contents.len().div_ceil(threads).max(1);
    let skip = &skip;
    std::thread::scope(|s| {
        let work = |(k, pages): (usize, &[Vec<u8>])| {
            let one = |(i, content): (usize, &Vec<u8>)| {
                (!skip(k * part + i)).then(|| {
                    let mut stream = Stream::new(dictionary! {}, content.clone());
                    pack_pixels(&mut stream);
                    stream
                })
            };
            pages.iter().enumerate().map(one).collect::<Vec<_>>()
        };
        let jobs: Vec<_> = contents.chunks(part).enumerate().map(|c| (c.1.len(), s.spawn(move || work(c)))).collect();
        jobs.into_iter().flat_map(|(n, j)| j.join().unwrap_or_else(|_| vec![None; n])).collect()
    })
}

/// Every item's pages, one after the other (`crate::items`): their sizes and
/// drawing instructions. Loose objects are drawn on the page closest to each,
/// outside its edges, so that programs opening the file get them too
/// (viewers do not show them).
fn all_contents(doc: &Document, fonts: &mut FontSet) -> (Vec<crate::model::Size>, Vec<Vec<u8>>) {
    if doc.waiting.is_empty() {
        let contents = (0..doc.pages.len()).map(|index| page_content(doc, index, fonts).into_bytes()).collect();
        return (doc.pages.iter().map(Page::size).collect(), contents);
    }
    let mut all = doc.clone();
    let (mut sizes, mut contents) = (Vec::new(), Vec::new());
    for item in 0..all.item_count() {
        all.activate(item);
        // (Items can have their own version of a master.)
        fonts.masters.clear();
        if !all.item.loose {
            sizes.extend(all.pages.iter().map(Page::size));
            contents.extend((0..all.pages.len()).map(|index| page_content(&all, index, fonts).into_bytes()));
            continue;
        }
        let areas = crate::items::page_areas(&all);
        for o in &all.pages[0].objects {
            let Some(b) = painted_extent(o) else { continue };
            let Some((found, area)) = crate::items::nearest_page(&all, &b) else { continue };
            let Some(place) = areas.iter().position(|(f, _)| *f == found) else { continue };
            let mut there = o.clone();
            crate::edit::translate(&mut there, -area.left, -area.top);
            let on = Page { width: area.width(), height: area.height(), objects: vec![there], ..all.pages[0].clone() };
            contents[place].extend(format!("q\n1 0 0 1 0 0 cm\n{}Q\n", objects_content(&all, &on, fonts)).into_bytes());
        }
    }
    (sizes, contents)
}

/// A document's PDF objects, before they are written out.
pub(crate) struct Built {
    pub pdf: PdfDoc,
    /// The editable data as stored (before compression).
    pub json: Vec<u8>,
    /// Every picture and whole font file the file holds afterwards: those
    /// written now and those reused from `reuse`.
    pub images: std::collections::BTreeMap<String, (lopdf::ObjectId, Option<lopdf::ObjectId>)>,
    pub fonts: std::collections::BTreeMap<String, lopdf::ObjectId>,
    /// The pictures' original files (by picture key): embedded-file streams.
    pub originals: std::collections::BTreeMap<String, lopdf::ObjectId>,
    /// About how many bytes the pictures and font files written NOW take.
    pub blob_bytes: u64,
    /// The streams whose bytes are copied while writing.
    pub later: LaterStreams,
    /// The pages' drawings in the file afterwards, and about how many bytes
    /// of earlier ones are not used any more.
    pub pages: crate::update::PageStreams,
    pub dropped: u64,
    pub kept: crate::update::KeptDrawings,
    /// The history's packs written now (oldest first), and its state in the
    /// file afterwards.
    pub packs: Vec<lopdf::ObjectId>,
    pub history: Option<crate::update::HistoryIn>,
}

/// The editable data as it is stored.
#[derive(serde::Serialize)]
struct Envelope<'a> {
    generator: &'static str,
    fingerprint: String,
    document: &'a Document,
}

/// Builds the PDF objects. With `reuse` (a file already on disk), pictures
/// and whole font files that the file already holds are referred to, not
/// written again, and new objects get numbers after the file's own.
///
/// `carry`: what is written of the version history. Without it, a file
/// added to keeps the history it has, and a whole one gets none.
pub(crate) fn build(doc: &Document, reuse: Option<&crate::update::FileLayout>, carry: Option<&crate::versions::Carry>) -> Result<Built> {
    let mut pdf = PdfDoc::with_version("1.7");
    if let Some(r) = reuse {
        pdf.max_id = r.next_id.saturating_sub(1);
    }
    let mut images = reuse.map(|r| r.images.clone()).unwrap_or_default();
    let font_files = reuse.map(|r| r.fonts.clone()).unwrap_or_default();
    let mut blob_bytes = 0u64;
    let pages_id = pdf.new_object_id();

    // The pages' drawing instructions first: they collect the fonts used.
    let kept = reuse.map(|r| r.kept.clone()).unwrap_or_default();
    let mut fonts = FontSet::going_on(kept.take());
    fonts.in_file = font_files.keys().cloned().collect();
    let (sizes, contents) = all_contents(doc, &mut fonts);
    kept.put(fonts.to_keep());
    let groups = fonts.groups.clone();
    let mut later = LaterStreams::new();
    let had_images: std::collections::HashSet<String> = images.keys().cloned().collect();
    let older = carry.map_or(&[][..], |c| &c.pictures);
    let attached = doc.fonts.iter().filter(|f| f.stored()).map(|f| f.key.clone()).collect();
    let mut places = crate::pdf_text::FontPlaces { in_file: font_files, attached, bytes: 0 };
    let (resources_id, more) = shared_resources(doc, older, &mut pdf, fonts, &mut places, &mut images, &mut later, None)?;
    let mut font_files = places.in_file;
    blob_bytes += places.bytes;
    blob_bytes += more;

    // One PDF page per document page, all sharing one resource list.
    // A page that looks as it did is not written again.
    let mut kids: Vec<Object> = Vec::new();
    let mut page_streams = crate::update::PageStreams::new();
    let keys: Vec<_> = contents.iter().map(|c| crate::update::page_key(c)).collect();
    let mut packed = packed_pages(&contents, |i| reuse.is_some_and(|r| r.pages.contains_key(&keys[i])));
    for (i, size) in sizes.iter().enumerate() {
        let key = keys[i];
        let had = page_streams.get(&key).or_else(|| reuse.and_then(|r| r.pages.get(&key))).copied();
        let (content_id, bytes) = had.unwrap_or_else(|| {
            let stream = packed[i].take().unwrap_or_else(|| Stream::new(dictionary! {}, contents[i].clone()));
            let bytes = stream.content.len() as u64;
            blob_bytes += bytes;
            (pdf.add_object(stream), bytes)
        });
        page_streams.insert(key, (content_id, bytes));
        let page_id = pdf.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![
                Object::Integer(0),
                Object::Integer(0),
                real(size.width.to_pt()),
                real(size.height.to_pt()),
            ],
            "Contents" => content_id,
            "Resources" => resources_id,
        });
        kids.push(Object::Reference(page_id));
    }

    let count = kids.len() as i64;
    pdf.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kids,
            "Count" => count,
        }),
    );

    // The editable data, wrapped with the fingerprint of the pages as saved.
    let envelope = Envelope { generator: "DesignApp", fingerprint: fingerprint(&with_groups(&contents, &groups)), document: doc };
    let json = serde_json::to_vec(&envelope)?;
    let dropped = reuse.map_or(0, |r| r.pages.iter().filter(|(k, _)| !page_streams.contains_key(*k)).map(|(_, (_, n))| n).sum());

    let mut data = Stream::new(
        dictionary! {
            "Type" => "EmbeddedFile",
            "Subtype" => "application/json",
        },
        json.clone(),
    );
    let _ = data.compress();
    let data_id = pdf.add_object(data);

    // Declared as the Source of this PDF (PDF 2.0 / PDF/A-3 Associated Files).
    let filespec_id = pdf.add_object(dictionary! {
        "Type" => "Filespec",
        "F" => Object::string_literal(EMBEDDED_NAME),
        "UF" => Object::string_literal(EMBEDDED_NAME),
        "Desc" => Object::string_literal("DesignApp editable source data"),
        "AFRelationship" => "Source",
        "EF" => dictionary! { "F" => data_id, "UF" => data_id },
    });

    // The whole font files whose license allows sharing: each its own
    // embedded file under its original file name, a Supplement to the source
    // data (any PDF reader can list and save them; the bytes are the original
    // file, so it installs exactly as downloaded). Other fonts are only
    // described in the data. Opening finds them by their bytes, not by name.
    let mut files: Vec<(String, lopdf::ObjectId)> = vec![(EMBEDDED_NAME.to_string(), filespec_id)];
    for font in doc.fonts.iter().filter(|f| f.stored()) {
        let Some(bytes) = crate::text::font_bytes(doc, &font.key) else { continue };
        let stream_id = match font_files.get(&font.key) {
            Some(&id) => id,
            None => {
                let stream = compressed_font_stream(&font.key, &bytes, true);
                blob_bytes += stream.content.len() as u64;
                let id = pdf.add_object(stream);
                font_files.insert(font.key.clone(), id);
                id
            }
        };
        let name = unique_name(&files, &font_file_name(font, &bytes));
        let spec = pdf.add_object(dictionary! {
            "Type" => "Filespec",
            "F" => Object::string_literal(ascii_only(&name)),
            "UF" => text_string(&name),
            "Desc" => text_string(&describe_font(font, &bytes)),
            "AFRelationship" => "Supplement",
            "EF" => dictionary! { "F" => stream_id, "UF" => stream_id },
        });
        files.push((name, spec));
    }
    // The original files of pictures the PDF does not hold completely (Step
    // 15e-2), each an embedded file under its own name, marked with its
    // picture's key (`/DesignAppOriginal`) and its name (`/DesignAppName`,
    // UTF-8) so opening finds them. Already saved ones are referred to.
    let mut original_files = reuse.map(|r| r.originals.clone()).unwrap_or_default();
    original_files.retain(|key, _| doc.originals.contains_key(key));
    let mut with_original = crate::image::used_images(doc);
    let shown: std::collections::HashSet<String> = with_original.iter().cloned().collect();
    with_original.extend(older.iter().filter(|k| !shown.contains(*k)).cloned());
    let mut older_files: Vec<Object> = Vec::new();
    for key in with_original {
        let Some(original) = doc.originals.get(&key) else { continue };
        let stream_id = match original_files.get(&key) {
            Some(&id) => id,
            None => {
                let (stream, copied) = original_stream(&key, original);
                blob_bytes += stream.content.len() as u64;
                let id = pdf.add_object(stream);
                if let Some(l) = copied {
                    blob_bytes += l.len();
                    later.insert(id, l);
                }
                original_files.insert(key.clone(), id);
                id
            }
        };
        if !shown.contains(&key) {
            older_files.push(stream_id.into());
            continue;
        }
        let name = unique_name(&files, &original.name);
        let spec = pdf.add_object(dictionary! {
            "Type" => "Filespec",
            "F" => Object::string_literal(ascii_only(&name)),
            "UF" => text_string(&name),
            "Desc" => text_string(&format!("The original file of a picture ({})", original.name)),
            "AFRelationship" => "Supplement",
            "EF" => dictionary! { "F" => stream_id, "UF" => stream_id },
        });
        files.push((name, spec));
    }
    // A name tree's names must be in order.
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let names: Vec<Object> = files
        .iter()
        .flat_map(|(n, id)| [Object::string_literal(n.as_str()), Object::Reference(*id)])
        .collect();
    let af: Vec<Object> = files.iter().map(|(_, id)| Object::Reference(*id)).collect();

    // The version history (`versions.rs`): a chain of packs, the newest named
    // in the catalog. Each names the pictures and font files that came with
    // it, so that programs writing the file anew keep them.
    let mut history = reuse.and_then(|r| r.history);
    let mut packs = Vec::new();
    if let Some(carry) = carry {
        let mut older_fonts = Vec::new();
        for font in carry.fonts.iter().filter(|f| f.stored() && !doc.fonts.iter().any(|d| d.key == f.key)) {
            let id = match font_files.get(&font.key) {
                Some(&id) => id,
                None => {
                    let Some(bytes) = crate::text::font_bytes(doc, &font.key) else { continue };
                    let stream = compressed_font_stream(&font.key, &bytes, true);
                    blob_bytes += stream.content.len() as u64;
                    let id = pdf.add_object(stream);
                    font_files.insert(font.key.clone(), id);
                    id
                }
            };
            older_fonts.push(Object::Reference(id));
        }
        let mut with: Vec<Object> = images.iter().filter(|(k, _)| !had_images.contains(*k)).map(|(_, (id, _))| Object::Reference(*id)).collect();
        with.append(&mut older_files);
        let mut newest = history.map(|h: crate::update::HistoryIn| h.newest);
        for (i, bytes) in carry.packs.iter().enumerate() {
            let mut dict = dictionary! { "Type" => "DesignAppVersions", "Filter" => "FlateDecode" };
            if let Some(before) = newest {
                dict.set("Before", before);
            }
            if i + 1 == carry.packs.len() {
                for (name, list) in [("Pictures", &mut with), ("Fonts", &mut older_fonts)] {
                    if !list.is_empty() {
                        dict.set(name, std::mem::take(list));
                    }
                }
            }
            blob_bytes += bytes.len() as u64;
            let id = pdf.add_object(Stream::new(dict, bytes.clone()));
            packs.push(id);
            newest = Some(id);
        }
        history = newest.map(|newest| crate::update::HistoryIn { newest, paused: carry.paused, keep_all: carry.keep_all });
    }

    let mut catalog = dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
        "AF" => af,
        "Names" => dictionary! {
            "EmbeddedFiles" => dictionary! {
                "Names" => names,
            },
        },
    };
    if let Some(h) = history {
        let mut dict = dictionary! { "Newest" => h.newest, "Paused" => h.paused };
        if h.keep_all {
            dict.set("KeepAll", true);
        }
        catalog.set("DesignAppHistory", dict);
    }
    let catalog_id = pdf.add_object(catalog);
    pdf.trailer.set("Root", catalog_id);
    Ok(Built { pdf, json, images, fonts: font_files, originals: original_files, blob_bytes, later, pages: page_streams, dropped, kept, packs, history })
}

/// The resources every page shares (fonts, opacities, pictures, the groups'
/// drawings), written into `pdf`; `images` = pictures already in the file
/// (reused), and gets the ones written now. Returns the resources' object
/// and about how many bytes the new pictures take; `later` gets the
/// pictures whose bytes are still to be copied. `older`: pictures only
/// earlier versions show (written, but no page's).
fn shared_resources(
    doc: &Document,
    older: &[String],
    pdf: &mut PdfDoc,
    mut fonts: FontSet,
    places: &mut crate::pdf_text::FontPlaces,
    images: &mut std::collections::BTreeMap<String, (lopdf::ObjectId, Option<lopdf::ObjectId>)>,
    later: &mut LaterStreams,
    spill: Option<&crate::spill::Spill>,
) -> Result<(lopdf::ObjectId, u64)> {
    let mut blob_bytes = 0u64;
    let groups = std::mem::take(&mut fonts.groups);
    let alphas = std::mem::take(&mut fonts.alphas);
    let soft_masks = std::mem::take(&mut fonts.soft_masks);
    let masks = std::mem::take(&mut fonts.used_masks);
    let packing = fonts.picture_packing;
    let font_list = fonts.write(pdf, places)?;
    let mut resources = if font_list.is_empty() {
        dictionary! {}
    } else {
        dictionary! { "Font" => font_list }
    };
    // Opacities (Step 17a): /GS1, /GS2 ... set the fill and outline alpha.
    let mut states = lopdf::Dictionary::new();
    {
        for (i, a) in alphas.iter().enumerate() {
            let v = real(*a as f64 / crate::model::FULL_OPACITY as f64);
            states.set(format!("GS{}", i + 1), dictionary! { "Type" => "ExtGState", "ca" => v.clone(), "CA" => v });
        }
    }
    // The pictures: /Im1, /Im2 ... in the order `used_images` gives.
    let mut pictures = lopdf::Dictionary::new();
    let mut used = crate::image::used_images(doc);
    let shown = used.len();
    used.extend(older.iter().filter(|k| !images.contains_key(*k)).cloned());
    let mut known = std::collections::HashSet::new();
    used.retain(|k| known.insert(k.clone()));
    let todo: Vec<(&String, &std::sync::Arc<crate::image::ImageData>)> =
        used.iter().filter(|k| !images.contains_key(*k)).filter_map(|k| doc.image_data.get(k).map(|d| (k, d))).collect();
    let mut made = picture_streams_at_once(&todo, packing, spill);
    for (i, key) in used.iter().enumerate() {
        if let Some(&(id, _)) = images.get(key) {
            pictures.set(format!("Im{}", i + 1), id);
            continue;
        }
        let Some(made) = made.remove(key) else { continue };
        let PictureStreams { main, main_later, mask: smask, mask_later, look } = made.ok_or("a picture could not be read from the working file (is its drive still there?)")?;
        let mut main = main;
        // Its colour space, with its own colour profile when it has one.
        let icc_id = icc_stream(&look).map(|icc| {
            blob_bytes += icc.content.len() as u64;
            pdf.add_object(icc)
        });
        main.dict.set("ColorSpace", color_space(&look, icc_id));
        if let Some(kind) = doc.picture_kinds.get(key) {
            main.dict.set("DesignAppKind", Object::string_literal(kind.as_str()));
        }
        let mut mask_id = None;
        if let Some(mask) = smask {
            blob_bytes += mask.content.len() as u64;
            let id = pdf.add_object(mask);
            if let Some(l) = mask_later {
                blob_bytes += l.len();
                later.insert(id, l);
            }
            main.dict.set("SMask", id);
            mask_id = Some(id);
        }
        blob_bytes += main.content.len() as u64;
        let id = pdf.add_object(main);
        if let Some(l) = main_later {
            blob_bytes += l.len();
            later.insert(id, l);
        }
        images.insert(key.clone(), (id, mask_id));
        if i < shown {
            pictures.set(format!("Im{}", i + 1), id);
        }
    }
    let resources_id = pdf.new_object_id();
    // Photos' see-through channels (`/Ma1` ...), written once like pictures,
    // and the graphics states using them.
    for (i, (key, clear)) in masks.iter().enumerate() {
        let name = clear.key(key);
        let id = match images.get(&name) {
            Some(&(id, _)) => id,
            None => {
                let mask = doc.image_data.get(key).and_then(|d| crate::clear::mask(key, d, clear)).ok_or("a picture could not be read from the working file (is its drive still there?)")?;
                let mut dict = mask_dict(mask.width, mask.height, 8);
                dict.set("DesignAppClear", Object::string_literal(name.as_str()));
                let mut stream = Stream::new(dict, mask.solid.clone());
                pack_pixels(&mut stream);
                blob_bytes += stream.content.len() as u64;
                let id = pdf.add_object(stream);
                images.insert(name, (id, None));
                id
            }
        };
        pictures.set(format!("Ma{}", i + 1), id);
    }
    for (i, drawing) in soft_masks.iter().enumerate() {
        let form = Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Form",
                "BBox" => vec![real(-GROUP_REACH), real(-GROUP_REACH), real(GROUP_REACH), real(GROUP_REACH)],
                "Group" => dictionary! { "Type" => "Group", "S" => "Transparency", "CS" => "DeviceGray" },
                "Resources" => resources_id,
            },
            drawing.clone().into_bytes(),
        );
        let form = pdf.add_object(form);
        states.set(format!("SM{}", i + 1), dictionary! { "Type" => "ExtGState", "SMask" => dictionary! { "Type" => "Mask", "S" => "Luminosity", "G" => form } });
    }
    if !states.is_empty() {
        resources.set("ExtGState", states);
    }
    // The groups' drawings (`/Gr1`, `/Gr2` ...): form XObjects sharing the
    // pages' resources, each a plain transparency group.
    for (i, drawing) in groups.iter().enumerate() {
        let form = Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Form",
                "BBox" => vec![real(-GROUP_REACH), real(-GROUP_REACH), real(GROUP_REACH), real(GROUP_REACH)],
                "Group" => dictionary! { "Type" => "Group", "S" => "Transparency" },
                "Resources" => resources_id,
            },
            drawing.clone().into_bytes(),
        );
        pictures.set(format!("Gr{}", i + 1), pdf.add_object(form));
    }
    if !pictures.is_empty() {
        resources.set("XObject", pictures);
    }
    pdf.objects.insert(resources_id, Object::Dictionary(resources));
    Ok((resources_id, blob_bytes))
}

/// A picture's original file as an embedded-file stream: packed when that
/// makes it smaller; one already in the working file is copied as it lies
/// there (never unpacked and packed again).
fn original_stream(key: &str, original: &crate::image::Original) -> (Stream, Option<Later>) {
    use crate::image::OriginalData;
    let name = original.name.as_str();
    let mime = match name.rsplit('.').next().map(str::to_ascii_lowercase).as_deref() {
        Some("tif" | "tiff") => "image/tiff",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("psd") => "image/vnd.adobe.photoshop",
        _ => "application/octet-stream",
    };
    let mut dict = dictionary! {
        "Type" => "EmbeddedFile",
        "Subtype" => mime,
        "DesignAppOriginal" => Object::string_literal(key),
        "DesignAppName" => Object::String(name.as_bytes().to_vec(), lopdf::StringFormat::Hexadecimal),
        "DesignAppBytes" => Object::string_literal(original.key()),
    };
    match &original.data {
        OriginalData::Memory(bytes) => {
            dict.set("Params", dictionary! { "Size" => bytes.len() as i64 });
            let mut stream = Stream::new(dict, bytes.to_vec());
            let plain = stream.content.len();
            let _ = stream.compress();
            if stream.content.len() >= plain {
                stream = Stream::new(stream.dict.clone(), bytes.to_vec());
                stream.dict.remove(b"Filter");
            }
            (stream, None)
        }
        OriginalData::InFile { span, file, .. } => {
            if span.packed {
                dict.set("Filter", "FlateDecode");
            }
            (Stream::new(dict, Vec::new()).with_compression(false), Some(Later::File(file.clone(), *span)))
        }
    }
}

/// Export for print (Step 18b): how the pages are written.
#[derive(Debug, Clone, Default)]
pub struct PrintOptions {
    /// Crop marks outside the bleed.
    pub crop_marks: bool,
    /// One line of page information per page written (same order as the
    /// pages), printed below the bottom bleed. None = no line.
    pub info: Option<Vec<String>>,
    /// The file's title (its details), e.g. the document's name.
    pub title: String,
    /// Only the page itself: no bleed (printing on an office printer,
    /// Step 18c). With no marks or information, the sheet = the page.
    pub page_only: bool,
    /// Printing onto a chosen paper (the print window's paper size and
    /// margins): each sheet is scaled to fit inside the margins, keeping its
    /// proportions, and centred there. None = the sheet is the paper.
    pub paper: Option<Paper>,
    /// Pictures sharper than this (pixels per inch) are brought down to it
    /// (Step 20d); None = their own pixels. Cropped pictures keep only the
    /// part shown either way.
    pub picture_ppi: Option<f64>,
    /// How pictures are compressed, and the JPEG quality (1-100).
    pub picture_packing: (PicturePacking, u8),
    /// Cropped JPEGs cut without loss on their own grid (else whole, the
    /// rest hidden).
    pub cut_pictures: bool,
}

/// A paper to print on (points): size and margins (left, top, right, bottom).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Paper {
    pub width: f64,
    pub height: f64,
    pub margins: [f64; 4],
}

impl Paper {
    /// Where a sheet of this size lands: (scale, x, y of its bottom-left
    /// corner in PDF coordinates). Fitted into the margins, centred.
    pub fn place(&self, w: f64, h: f64) -> (f64, f64, f64) {
        let [ml, mt, mr, mb] = self.margins;
        let (aw, ah) = ((self.width - ml - mr).max(1.0), (self.height - mt - mb).max(1.0));
        let scale = (aw / w).min(ah / h);
        let (x, y) = (ml + (aw - w * scale) / 2.0, mb + (ah - h * scale) / 2.0);
        (scale, x, y)
    }

    /// Is a sheet of this size turned onto this paper? When one is upright
    /// and the other sideways (printers do the same): turned a quarter
    /// counter-clockwise, its top to the left.
    pub fn turns(&self, w: f64, h: f64) -> bool {
        (w > h) != (self.width > self.height) && w != h && self.width != self.height
    }

    /// The transformation (a b c d e f) putting a w x h sheet on the paper.
    pub fn matrix(&self, w: f64, h: f64) -> [f64; 6] {
        if self.turns(w, h) {
            let (k, x, y) = self.place(h, w);
            [0.0, k, -k, 0.0, x + k * h, y]
        } else {
            let (k, x, y) = self.place(w, h);
            [k, 0.0, 0.0, k, x, y]
        }
    }
}


/// Crop marks: 0.25 pt lines, 5 mm long, starting where the bleed ends (at
/// least 3 mm from the page edge, so they never touch the page).
pub const CROP_MARK_WIDTH_PT: f64 = 0.25;
pub const CROP_MARK_LENGTH_MM: f64 = 5.0;
pub const CROP_MARK_MIN_OFFSET_MM: f64 = 3.0;
/// Room past the marks.
const MARK_ROOM_MM: f64 = 1.0;
/// The page information line's type size (points).
const INFO_SIZE_PT: f64 = 8.0;

/// A plain PDF for printing (Step 18b): each page written on its own (also
/// with facing pages), drawn out into its bleed and cut there, the paper
/// grown by room for crop marks and the information line; TrimBox = the
/// page, BleedBox = page + bleed. Fonts embedded (whole when the license
/// allows it, else only the letters used),
/// pictures at their full resolution, no editable data and nothing attached.
pub fn print_pdf(doc: &Document, pages: &[usize], options: &PrintOptions) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    write_print_pdf(doc, pages, options, &mut out, None)?;
    Ok(out)
}

/// `print_pdf` written straight into `out`: pictures are copied from the
/// working file piece by piece; ones made anew (cropped, made smaller,
/// packed again) wait in `spill`, not in memory.
pub fn write_print_pdf(doc: &Document, pages: &[usize], options: &PrintOptions, out: &mut dyn std::io::Write, spill: Option<&crate::spill::Spill>) -> Result<()> {
    // Cropped pictures cut to the part shown, sharper ones brought down to
    // the chosen resolution (Step 20d), on a copy.
    // Master objects become each page's own objects first (Step 21), so
    // their pictures are cut and brought down like any other.
    let flat = flatten_masters(doc);
    let prepared = crate::print_pictures::prepare(&flat, pages, options.picture_ppi, options.cut_pictures, options.page_only, spill.map(|s| (s, options.picture_packing.0 == PicturePacking::Fast)));
    let doc = &prepared.doc;
    let mut pdf = PdfDoc::with_version("1.7");
    let pages_id = pdf.new_object_id();
    let mut fonts = FontSet::default();
    fonts.exact_pictures = prepared.exact;
    fonts.picture_packing = options.picture_packing;
    let mm = |v: f64| Length::from_mm(v);
    let marks_wanted = options.crop_marks || options.info.is_some();
    struct Sheet {
        content: String,
        media: [f64; 2],
        trim: [f64; 4],
        bleed: [f64; 4],
    }
    let mut sheets = Vec::new();
    for (n, &index) in pages.iter().enumerate() {
        let Some(page) = doc.pages.get(index) else { continue };
        let bleed = if options.page_only { crate::aids::Sides::default() } else { crate::aids::print_bleed(doc, index) };
        // How far the marks start from each page edge, and how much paper
        // lies outside the page on each side.
        let offset = |b: Length| if b > mm(CROP_MARK_MIN_OFFSET_MM) { b } else { mm(CROP_MARK_MIN_OFFSET_MM) };
        let off = [offset(bleed.left), offset(bleed.top), offset(bleed.right), offset(bleed.bottom)];
        let outer = |b: Length, o: Length| {
            if marks_wanted { o + mm(CROP_MARK_LENGTH_MM + MARK_ROOM_MM) } else { b }
        };
        let ext = [outer(bleed.left, off[0]), outer(bleed.top, off[1]), outer(bleed.right, off[2]), outer(bleed.bottom, off[3])];
        let (w, h) = (page.width.to_pt(), page.height.to_pt());
        let (l, t, r, b) = (ext[0].to_pt(), ext[1].to_pt(), ext[2].to_pt(), ext[3].to_pt());
        let media = [l + w + r, b + h + t];
        let trim = [l, b, l + w, b + h];
        let bleed_box = [l - bleed.left.to_pt(), b - bleed.bottom.to_pt(), l + w + bleed.right.to_pt(), b + h + bleed.top.to_pt()];

        let mut content = String::new();
        // The page, moved onto the sheet and cut at its bleed.
        content.push_str(&format!(
            "q\n1 0 0 1 {} {} cm\n{} {} {} {} re W n\n",
            fmt_pt(ext[0]),
            fmt_pt(ext[3]),
            fmt_pt(-bleed.left),
            fmt_pt(-bleed.bottom),
            fmt_pt(page.width + bleed.left + bleed.right),
            fmt_pt(page.height + bleed.top + bleed.bottom),
        ));
        content.push_str(&page_content_with(doc, index, &mut fonts, bleed));
        content.push_str("Q\n");
        if options.crop_marks {
            // Each corner: one line along each page edge, out from the corner.
            let len = mm(CROP_MARK_LENGTH_MM).to_pt();
            let [ol, ot, or, ob] = off.map(|o| o.to_pt());
            let mut lines = String::new();
            let mut line = |x1: f64, y1: f64, x2: f64, y2: f64| {
                lines.push_str(&format!("{} {} m {} {} l\n", fmt_num(x1), fmt_num(y1), fmt_num(x2), fmt_num(y2)));
            };
            let (x0, y0, x1, y1) = (trim[0], trim[1], trim[2], trim[3]);
            // Horizontal marks (at the top and bottom edges' heights).
            line(x0 - ol - len, y1, x0 - ol, y1);
            line(x0 - ol - len, y0, x0 - ol, y0);
            line(x1 + or, y1, x1 + or + len, y1);
            line(x1 + or, y0, x1 + or + len, y0);
            // Vertical marks (at the left and right edges).
            line(x0, y1 + ot, x0, y1 + ot + len);
            line(x1, y1 + ot, x1, y1 + ot + len);
            line(x0, y0 - ob - len, x0, y0 - ob);
            line(x1, y0 - ob - len, x1, y0 - ob);
            content.push_str(&format!("q\n0 0 0 RG\n{} w\n0 J\n{}S\nQ\n", fmt_num(CROP_MARK_WIDTH_PT), lines));
        }
        if let Some(text) = options.info.as_ref().and_then(|i| i.get(n)) {
            // In page positions (y down from the page's top), below the
            // bottom marks' start, just right of the left crop mark.
            let mut style = crate::text::CharStyle::standard();
            style.size = Length::from_pt(INFO_SIZE_PT);
            let frame = crate::text::TextFrame {
                flow: Default::default(), x: mm(3.0),
                y: page.height + off[3] + mm(1.0),
                width: page.width,
                height: Length::from_pt(INFO_SIZE_PT * 1.5),
                sizing: crate::text::TextSizing::Fixed,
                valign: Default::default(),
                trim: Default::default(),
                story: crate::text::Story::plain(text, style, crate::text::ParagraphStyle::standard()),
                turn: Default::default(),
            };
            let line_page = Page {
                objects: vec![DocObject::new(page.id, crate::model::ObjectKind::Text(frame))],
                ..page.clone()
            };
            content.push_str(&format!("q\n1 0 0 1 {} {} cm\n", fmt_pt(ext[0]), fmt_pt(ext[3])));
            content.push_str(&objects_content(doc, &line_page, &mut fonts));
            content.push_str("Q\n");
        }
        match options.paper {
            Some(paper) => {
                // The whole sheet, scaled into the paper's margins and cut there.
                let m = paper.matrix(media[0], media[1]);
                let at = |b: [f64; 4]| {
                    let p = |x: f64, y: f64| (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]);
                    let (a, c) = (p(b[0], b[1]), p(b[2], b[3]));
                    [a.0.min(c.0), a.1.min(c.1), a.0.max(c.0), a.1.max(c.1)]
                };
                let content = format!(
                    "q\n{} cm\n0 0 {} {} re W n\n{content}Q\n",
                    m.map(fmt_num).join(" "),
                    fmt_num(media[0]),
                    fmt_num(media[1]),
                );
                sheets.push(Sheet { content, media: [paper.width, paper.height], trim: at(trim), bleed: at(bleed_box) });
            }
            None => sheets.push(Sheet { content, media, trim, bleed: bleed_box }),
        }
    }
    let mut images = Default::default();
    let mut later = LaterStreams::new();
    let (resources_id, _) = shared_resources(doc, &[], &mut pdf, fonts, &mut Default::default(), &mut images, &mut later, spill)?;
    let boxed = |v: &[f64]| -> Vec<Object> { v.iter().map(|&x| real(x)).collect() };
    let mut kids: Vec<Object> = Vec::new();
    for sheet in sheets {
        let mut stream = Stream::new(dictionary! {}, sheet.content.into_bytes());
        let _ = stream.compress();
        let content_id = pdf.add_object(stream);
        let page_id = pdf.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => boxed(&[0.0, 0.0, sheet.media[0], sheet.media[1]]),
            "BleedBox" => boxed(&sheet.bleed),
            "TrimBox" => boxed(&sheet.trim),
            "Contents" => content_id,
            "Resources" => resources_id,
        });
        kids.push(Object::Reference(page_id));
    }
    let count = kids.len() as i64;
    pdf.objects.insert(pages_id, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => count }));
    let catalog_id = pdf.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    pdf.trailer.set("Root", catalog_id);
    let info_id = pdf.add_object(dictionary! {
        "Title" => text_string(&options.title),
        "Creator" => Object::string_literal("DesignApp"),
        "Producer" => Object::string_literal("DesignApp"),
    });
    pdf.trailer.set("Info", info_id);
    crate::update::write_objects(&pdf, &later, None, out, crate::update::LAST_PLACE)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page's drawing instructions (no text, so no fonts needed).
    fn page_text(page: &Page) -> String {
        objects_content(&Document::new(), page, &mut FontSet::default())
    }

    fn content(doc: &Document, index: usize) -> String {
        page_content(doc, index, &mut FontSet::default())
    }

    #[test]
    fn output_is_a_pdf_with_one_page() {
        let bytes = to_pdf_bytes(&Document::sample()).unwrap();
        assert!(bytes.starts_with(b"%PDF-"));
        let reread = PdfDoc::load_mem(&bytes).unwrap();
        assert_eq!(reread.get_pages().len(), 1);
    }

    #[test]
    fn data_is_an_associated_source_file() {
        let bytes = to_pdf_bytes(&Document::sample()).unwrap();
        let pdf = PdfDoc::load_mem(&bytes).unwrap();
        let catalog = pdf.catalog().unwrap();
        let af = catalog.get(b"AF").unwrap().as_array().unwrap();
        assert_eq!(af.len(), 1);
        let (_, spec) = pdf.dereference(&af[0]).unwrap();
        let spec = spec.as_dict().unwrap();
        assert!(matches!(
            spec.get(b"AFRelationship").unwrap(),
            Object::Name(n) if n.as_slice() == &b"Source"[..]
        ));
        assert!(catalog.get(b"PieceInfo").is_err());
    }

    #[test]
    fn fingerprint_ignores_whitespace_differences() {
        let a = fingerprint(&[b"q\n1 0 0 rg\n  0 0 5 5 re\nf\nQ\n".to_vec()]);
        let b = fingerprint(&[b"q 1 0 0 rg 0 0 5 5 re f Q".to_vec()]);
        let c = fingerprint(&[b"q 1 0 0 rg 0 0 6 5 re f Q".to_vec()]);
        assert_eq!(a, b);
        assert_ne!(a, c);
    }

    use crate::model::{BoxShape, Group, Join, ObjectKind, PathShape, Stroke};

    fn page_with(doc: &mut Document, kinds: Vec<ObjectKind>) -> Page {
        let mut page = Page {
            id: doc.new_id(),
            width: Length::from_pt(100.0),
            height: Length::from_pt(200.0),
            own_size: true,
            margins: None,
            grid: None,
            guides: Vec::new(),
            guide_grid: None,
            export: None,
            master: None,
            detached: Vec::new(),
            added_for: None,
            section: None,
            objects: Vec::new(),
        };
        for kind in kinds {
            page.objects.push(DocObject::new(doc.new_id(), kind));
        }
        page
    }

    fn rect(x: f64, color: Color) -> ObjectKind {
        ObjectKind::Rect(BoxShape { turn: Default::default(),
            x: Length::from_pt(x),
            y: Length::from_pt(0.0),
            width: Length::from_pt(10.0),
            height: Length::from_pt(10.0),
            corner: crate::model::Corner::default(),
            style: Style::fill(color),
        })
    }

    const RED: Color = Color { r: 255, g: 0, b: 0 };
    const BLUE: Color = Color { r: 0, g: 0, b: 255 };

    #[test]
    fn a_turned_shape_is_drawn_upright_inside_a_turn_matrix() {
        let mut doc = Document::new();
        let mut turned = rect(0.0, RED);
        if let ObjectKind::Rect(b) = &mut turned {
            b.turn = crate::turn::Turn { angle: 90 * crate::turn::DEGREE, ..Default::default() };
        }
        let page = page_with(&mut doc, vec![turned]);
        let text = page_text(&page);
        // Turned a quarter counter-clockwise round its middle (5, 195 in
        // the PDF's upward y).
        assert!(text.contains("q\n0 1 -1 0 200 190 cm\n"), "page content was: {text}");
        assert!(text.contains("\n0 190 10 10 re"), "page content was: {text}");
    }

    #[test]
    fn the_list_of_pictures_is_worked_out_once_for_all_pages() {
        let mut doc = Document::sample_pages(3);
        for k in 0..3u8 {
            let data = crate::image::ImageData::Pixels { width: 1, height: 1, look: crate::image::Look::plain(3), data: vec![k; 3], alpha: None };
            let image = doc.add_image(data);
            let style = Style { image: Some(crate::model::ImageFill { image, mode: crate::model::ImageMode::Fill, crop: None, tile_width: None, clear: None }), fill: None, stroke: None };
            let mm = Length::from_mm;
            let shape = BoxShape { turn: Default::default(), x: mm(1.0), y: mm(1.0), width: mm(9.0), height: mm(9.0), corner: Default::default(), style };
            let id = doc.new_id();
            doc.pages[k as usize].objects = vec![DocObject::new(id, ObjectKind::Rect(shape))];
        }
        let mut fonts = FontSet::default();
        assert!(page_content(&doc, 0, &mut fonts).contains("/Im1 Do"));
        let first = fonts.used_images.clone().unwrap();
        assert_eq!(*first, crate::image::used_images(&doc));
        assert!(page_content(&doc, 1, &mut fonts).contains("/Im2 Do"));
        assert!(page_content(&doc, 2, &mut fonts).contains("/Im3 Do"));
        assert!(std::sync::Arc::ptr_eq(&first, fonts.used_images.as_ref().unwrap()), "the same list");
    }

    #[test]
    fn groups_are_written_as_their_children_back_to_front() {
        let mut doc = Document::new();
        let inner = vec![
            DocObject::new(doc.new_id(), rect(1.0, RED)),
            DocObject::new(doc.new_id(), rect(2.0, BLUE)),
        ];
        let page = page_with(
            &mut doc,
            vec![
                ObjectKind::Group(Group { children: inner, angle: 0, flip_x: false, flip_y: false }),
                rect(3.0, RED),
            ],
        );
        let mut fonts = FontSet::default();
        let text = objects_content(&Document::new(), &page, &mut fonts);
        // The group is one transparency group (Step 16d), drawn before the
        // rectangle in front of it; inside it, its children back to front.
        let g = text.find("/Gr1 Do").unwrap();
        let c = text.find("\n3 190 10 10 re").unwrap();
        assert!(g < c, "page content was: {text}");
        let inner = &fonts.groups[0];
        let a = inner.find("\n1 190 10 10 re").unwrap();
        let b = inner.find("\n2 190 10 10 re").unwrap();
        assert!(a < b, "group content was: {inner}");
    }

    #[test]
    fn groups_are_transparency_groups_and_changes_inside_them_are_noticed() {
        // The sample has a group: written as a form XObject with a
        // transparency Group; the file opens unchanged.
        let doc = Document::sample();
        let bytes = to_pdf_bytes(&doc).unwrap();
        let pdf = PdfDoc::load_mem(&bytes).unwrap();
        let page_id = *pdf.get_pages().values().next().unwrap();
        let resources = pdf.get_dictionary(page_id).unwrap().get(b"Resources").unwrap().as_reference().unwrap();
        let xobjects = pdf.get_dictionary(resources).unwrap().get(b"XObject").unwrap().as_dict().unwrap();
        let form = pdf.get_object(xobjects.get(b"Gr1").unwrap().as_reference().unwrap()).unwrap().as_stream().unwrap();
        let group = form.dict.get(b"Group").unwrap().as_dict().unwrap();
        assert_eq!(group.get(b"S").unwrap().as_name().unwrap(), b"Transparency");
        let loaded = crate::load::from_pdf_bytes(&bytes).unwrap();
        assert_eq!(loaded.pages[0].objects.len(), doc.pages[0].objects.len());
    }

    #[test]
    fn a_master_is_written_once_and_shown_on_every_page_using_it() {
        let mut doc = Document::new();
        let size = doc.page_size;
        for _ in 0..3 {
            doc.add_page(size.width, size.height);
        }
        let id = doc.new_id();
        let shape = doc.new_id();
        let (left, right) = (doc.new_id(), doc.new_id());
        doc.masters.push(crate::model::Master {
            id,
            name: "A-Master".into(),
            left: Page::blank(left, size, Vec::new()),
            right: Page::blank(right, size, vec![DocObject::new(shape, rect(0.0, RED))]),
            one_page: false,
            shows_left: false,
        });
        doc.pages[0].master = Some(id);
        doc.pages[2].master = Some(id);
        let bytes = to_pdf_bytes(&doc).unwrap();
        let pdf = PdfDoc::load_mem(&bytes).unwrap();
        let contents: Vec<String> = pdf.get_pages().values().map(|&p| String::from_utf8(pdf.get_page_content(p)).unwrap()).collect();
        assert_eq!(contents[0].trim(), "/Gr1 Do");
        assert_eq!(contents[1].trim(), "");
        assert_eq!(contents[2].trim(), "/Gr1 Do");
        // The file opens unchanged, master and all.
        let loaded = crate::load::from_pdf_bytes(&bytes).unwrap();
        assert_eq!(loaded.masters, doc.masters);
        assert_eq!(loaded.pages[2].master, Some(id));
        // For print the master's objects are the pages' own.
        let flat = flatten_masters(&doc);
        assert!(flat.masters.is_empty());
        assert_eq!(flat.pages.iter().map(|p| p.objects.len()).collect::<Vec<_>>(), vec![1, 0, 1]);
        assert_ne!(flat.pages[0].objects[0].id, flat.pages[2].objects[0].id);
    }

    #[test]
    fn a_master_with_a_page_number_is_drawn_for_each_page_with_its_number() {
        use crate::text::{CharStyle, ParagraphStyle, Story, TextFrame, TextSizing};
        let mut doc = Document::new();
        let size = doc.page_size;
        for _ in 0..3 {
            doc.add_page(size.width, size.height);
        }
        let id = doc.new_id();
        let text = doc.new_id();
        let (left, right) = (doc.new_id(), doc.new_id());
        let frame = TextFrame {
            flow: Default::default(), turn: Default::default(),
            x: Length::from_mm(10.0),
            y: Length::from_mm(10.0),
            width: Length::from_mm(50.0),
            height: Length::from_mm(10.0),
            sizing: TextSizing::AutoWidth,
            valign: Default::default(),
            trim: Default::default(),
            story: Story::plain(&format!("Page {} of {}", crate::text::PAGE_NUMBER, crate::text::PAGE_COUNT), CharStyle::standard(), ParagraphStyle::standard()),
        };
        doc.masters.push(crate::model::Master {
            id,
            name: "A-Master".into(),
            left: Page::blank(left, size, Vec::new()),
            right: Page::blank(right, size, vec![DocObject::new(text, ObjectKind::Text(frame))]),
            one_page: true,
            shows_left: false,
        });
        for p in &mut doc.pages {
            p.master = Some(id);
        }
        crate::layout::relayout(&mut doc);
        let bytes = to_pdf_bytes(&doc).unwrap();
        let pdf = PdfDoc::load_mem(&bytes).unwrap();
        let contents: Vec<String> = pdf.get_pages().values().map(|&p| String::from_utf8(pdf.get_page_content(p)).unwrap()).collect();
        // One drawing per page (each has its own number).
        assert_eq!(contents.iter().map(|c| c.trim().to_string()).collect::<Vec<_>>(), vec!["/Gr1 Do", "/Gr2 Do", "/Gr3 Do"]);
        let path = std::env::temp_dir().join(format!("designapp-page-numbers-{}.pdf", std::process::id()));
        std::fs::write(&path, &bytes).unwrap();
        if let Ok(out) = std::process::Command::new("pdftotext").arg(&path).arg("-").output() {
            let text = String::from_utf8_lossy(&out.stdout);
            for n in 1..=3 {
                assert!(text.contains(&format!("Page {n} of 3")), "{text}");
            }
        }
        let _ = std::fs::remove_file(&path);
        // Opens unchanged.
        let loaded = crate::load::from_pdf_bytes(&bytes).unwrap();
        assert_eq!(loaded.masters, doc.masters);
    }

    #[test]
    fn dashes_ends_and_outlines_inside_or_outside() {
        use crate::model::{Cap, Dash, Stroke, StrokePlace};
        let with = |place, dash, cap| {
            let mut kind = rect(0.0, RED);
            if let ObjectKind::Rect(b) = &mut kind {
                let mut stroke = Stroke { color: BLUE, width: Length::from_pt(1.0), dash, cap, place, dash_exact: true, ..Default::default() };
                // Exact lengths are for own lengths: the pattern as its own.
                if let [on, off] = stroke.dash_pattern()[..] {
                    stroke.dash = Dash::Own { dash: Length::from_pt(on), gap: Length::from_pt(off) };
                }
                b.style.stroke = Some(stroke);
            }
            kind
        };
        let mut doc = Document::new();
        // Centre, dashed, round ends: the fill, then the outline from the
        // shape's own points (starting top-left, like the screen).
        let page = page_with(&mut doc, vec![with(StrokePlace::Centre, Dash::Dashed, Cap::Round)]);
        let text = page_text(&page);
        assert!(text.contains("0 190 10 10 re\nf\n"), "page content was: {text}");
        assert!(text.contains("1 w\n1 J\n[3 3] 0 d\n0 200 m\n"), "page content was: {text}");
        // Fitted to the corners (the default): the fill, then the dashes as
        // separate pieces with no PDF dash pattern (a 10 pt side holds one
        // pattern of 3 + 3 stretched: half dashes bend round each corner).
        let mut fitted = with(StrokePlace::Centre, Dash::Dashed, Cap::Flat);
        if let ObjectKind::Rect(b) = &mut fitted {
            b.style.stroke.as_mut().unwrap().dash_exact = false;
        }
        let page = page_with(&mut doc, vec![fitted]);
        let text = page_text(&page);
        assert!(text.contains("0 190 10 10 re\nf\n"), "page content was: {text}");
        assert!(!text.contains(" d\n"), "page content was: {text}");
        assert_eq!(text.matches(" m\n").count(), 8, "page content was: {text}");
        // Outside: filled first, then stroked twice as wide, cut to the
        // area around the shape (even-odd).
        let page = page_with(&mut doc, vec![with(StrokePlace::Outside, Dash::Solid, Cap::Flat)]);
        let text = page_text(&page);
        assert!(text.contains("0 190 10 10 re\nf\n"), "page content was: {text}");
        assert!(text.contains("-30000 -30000 60000 60000 re\n0 190 10 10 re\nW* n\n"), "page content was: {text}");
        assert!(text.contains("2 w\n0 190 10 10 re\nS\n"), "page content was: {text}");
        // Inside, solid: cut to the shape.
        let page = page_with(&mut doc, vec![with(StrokePlace::Inside, Dash::Solid, Cap::Flat)]);
        let text = page_text(&page);
        assert!(text.contains("0 190 10 10 re\nW n\n"), "page content was: {text}");
        // Inside, dotted (flat ends give round dots): the normal width along
        // the edge moved half a width inward (a 9 pt square).
        let page = page_with(&mut doc, vec![with(StrokePlace::Inside, Dash::Dotted, Cap::Flat)]);
        let text = page_text(&page);
        assert!(text.contains("1 w\n1 J\n[0 2] 0 d\n"), "page content was: {text}");
        assert!(!text.contains("W n"), "page content was: {text}");
        for corner in ["0.5 199.5", "9.5 199.5", "9.5 190.5", "0.5 190.5"] {
            assert!(text.contains(corner), "missing {corner}; page content was: {text}");
        }
    }

    #[test]
    fn the_outline_place_decides_the_measured_size() {
        use crate::model::{Stroke, StrokePlace};
        let size = |place| {
            let mut kind = rect(0.0, RED);
            if let ObjectKind::Rect(b) = &mut kind {
                b.style.stroke = Some(Stroke { color: BLUE, width: Length::from_pt(1.0), place, ..Default::default() });
            }
            crate::bounds::kind_bounds(&kind).unwrap().width()
        };
        // A 10 pt square with a 1 pt outline: centred = half on each side,
        // inside = nothing added, outside = the whole width on each side.
        assert_eq!(size(StrokePlace::Centre), Length::from_pt(11.0));
        assert_eq!(size(StrokePlace::Inside), Length::from_pt(10.0));
        assert_eq!(size(StrokePlace::Outside), Length::from_pt(12.0));
    }

    #[test]
    fn outlines_on_chosen_sides_are_bands_and_count_in_the_size() {
        use crate::model::{Sides, Stroke};
        // A 10 pt square: a 2 pt line along the bottom only (centred), and
        // a 1 pt one on the left; the bottom runs to the left line's outer
        // edge, not past the right edge (that side is off).
        let mut kind = rect(0.0, RED);
        if let ObjectKind::Rect(b) = &mut kind {
            let mut stroke = Stroke { color: BLUE, width: Length::from_pt(1.0), ..Default::default() };
            stroke.set_sides([None, None, Some(Length::from_pt(2.0)), Some(Length::from_pt(1.0))]);
            assert_eq!(stroke.sides, Some(Sides { bottom: Some(Length::from_pt(2.0)), left: Some(Length::from_pt(1.0)), ..Default::default() }));
            assert_eq!(stroke.width, Length::from_pt(2.0));
            b.style.stroke = Some(stroke);
        }
        let b = crate::bounds::kind_bounds(&kind).unwrap();
        assert_eq!((b.left, b.top, b.right, b.bottom), (Length::from_pt(-0.5), Length::ZERO, Length::from_pt(10.0), Length::from_pt(11.0)));
        let mut doc = Document::new();
        let page = page_with(&mut doc, vec![kind]);
        let text = page_text(&page);
        // The fill as it is, then one filled area for the two bands.
        assert!(text.contains("0 190 10 10 re\nf\n"), "page content was: {text}");
        assert!(text.contains("0.0000 0.0000 1.0000 rg\n-0.5 191 m\n"), "page content was: {text}");
        assert!(!text.contains("\nS\n"), "page content was: {text}");
        // Four equal sides are the plain outline again.
        let mut stroke = Stroke { width: Length::from_pt(1.0), ..Default::default() };
        stroke.set_sides([Some(Length::from_pt(3.0)); 4]);
        assert_eq!((stroke.sides, stroke.width), (None, Length::from_pt(3.0)));
    }

    #[test]
    fn arrowheads_are_filled_and_the_line_stops_under_them() {
        use crate::model::{Arrowhead, Head, PathShape, Stroke, Style};
        // Step 17c: a 2 pt line from (0, 10) to (100, 10) pt with a triangle
        // at its end (8 pt long, 7.2 pt wide at 100%).
        let pt = |x: f64, y: f64| Point { x: Length::from_pt(x), y: Length::from_pt(y) };
        let stroke = Stroke { color: BLUE, width: Length::from_pt(2.0), end_arrow: Some(Arrowhead::new(Head::Triangle)), ..Default::default() };
        let kind = ObjectKind::Path(PathShape {
            segments: vec![Segment::Move { to: pt(0.0, 10.0) }, Segment::Line { to: pt(100.0, 10.0) }],
            style: Style { fill: None, stroke: Some(stroke), image: None },
            turn: Default::default(),
        });
        // The head counts in the size: 3.6 pt either side of the line.
        let b = crate::bounds::kind_bounds(&kind).unwrap();
        assert_eq!((b.left, b.right, b.top, b.bottom), (Length::ZERO, Length::from_pt(100.0), Length::from_pt(6.4), Length::from_pt(13.6)));
        let mut doc = Document::new();
        let page = page_with(&mut doc, vec![kind]);
        let text = page_text(&page);
        // The tip at the end point, the head filled in the line's color, and
        // the line stopping 2.22 pt short of the tip.
        assert!(text.contains("0.0000 0.0000 1.0000 rg\n100 "), "page content was: {text}");
        assert!(text.contains(" l\nS\n"), "page content was: {text}");
        assert!(text.contains("97.77778 "), "page content was: {text}");
        assert!(text.contains("\nf\n"), "page content was: {text}");
    }

    #[test]
    fn a_see_through_object_fades_as_one_group() {
        // Step 17a: a half see-through rectangle is one transparency group
        // painted with alpha 0.5; the opacity survives saving.
        let mut doc = Document::sample();
        doc.pages[0].objects[0].opacity = 500;
        doc.pages[0].objects[0].locked = true;
        let mut fonts = FontSet::default();
        let page = doc.pages[0].clone();
        let text = objects_content(&doc, &page, &mut fonts);
        assert!(text.starts_with("q\n/GS1 gs\n/Gr1 Do\nQ\n"), "page content was: {text}");
        assert_eq!(fonts.alphas, vec![500]);
        let bytes = to_pdf_bytes(&doc).unwrap();
        let pdf = PdfDoc::load_mem(&bytes).unwrap();
        let page_id = *pdf.get_pages().values().next().unwrap();
        let resources = pdf.get_dictionary(page_id).unwrap().get(b"Resources").unwrap().as_reference().unwrap();
        let states = pdf.get_dictionary(resources).unwrap().get(b"ExtGState").unwrap().as_dict().unwrap();
        let gs = states.get(b"GS1").unwrap().as_dict().unwrap();
        assert_eq!(gs.get(b"ca").unwrap().as_float().unwrap(), 0.5);
        assert_eq!(gs.get(b"CA").unwrap().as_float().unwrap(), 0.5);
        let loaded = crate::load::from_pdf_bytes(&bytes).unwrap();
        assert_eq!(loaded.pages[0].objects[0].opacity, 500);
        assert!(loaded.pages[0].objects[0].locked);
        assert_eq!(loaded.pages[0].objects[1].opacity, crate::model::FULL_OPACITY, "solid objects stay solid");
    }

    #[test]
    fn ellipse_is_four_curves_touching_its_box() {
        let mut doc = Document::new();
        let page = page_with(
            &mut doc,
            vec![ObjectKind::Ellipse(BoxShape { turn: Default::default(),
                x: Length::from_pt(10.0),
                y: Length::from_pt(20.0),
                width: Length::from_pt(40.0),
                height: Length::from_pt(20.0),
                corner: crate::model::Corner::default(),
                style: Style::fill(RED),
            })],
        );
        let text = page_text(&page);
        // Box: x 10..50, model y 20..40, so PDF y 160..180; centre (30, 170).
        assert!(text.contains("50 170 m\n"), "page content was: {text}");
        assert_eq!(text.matches(" c\n").count(), 4, "page content was: {text}");
        // Radii 20 and 10 pt, times kappa: 11.04569 and 5.52285 pt. The model's
        // bottom edge (y 40) is the lowest PDF y (160).
        assert!(text.contains("50 164.47715 41.04569 160 30 160 c"), "page content was: {text}");
        assert!(text.contains("h\nf\n"), "page content was: {text}");
    }

    #[test]
    fn path_with_fill_and_stroke() {
        let mut doc = Document::new();
        let p = |x: f64, y: f64| Point { x: Length::from_pt(x), y: Length::from_pt(y) };
        let page = page_with(
            &mut doc,
            vec![ObjectKind::Path(PathShape { turn: Default::default(),
                segments: vec![
                    Segment::Move { to: p(0.0, 0.0) },
                    Segment::Line { to: p(10.0, 0.0) },
                    Segment::Curve { c1: p(10.0, 5.0), c2: p(5.0, 10.0), to: p(0.0, 10.0) },
                    Segment::Close,
                ],
                style: Style {
                    fill: Some(RED),
                    stroke: Some(Stroke { color: BLUE, width: Length::from_pt(0.5), join: Join::Sharp, ..Default::default() }),
                    image: None,
                },
            })],
        );
        let text = page_text(&page);
        let expected = "q\n1.0000 0.0000 0.0000 rg\n0.0000 0.0000 1.0000 RG\n0.5 w\n\
            0 200 m\n10 200 l\n\
            10 195 5 190 0 190 c\nh\nB\nQ\n";
        assert_eq!(text, expected);
    }

    #[test]
    fn shapes_without_fill_or_stroke_write_nothing() {
        let mut doc = Document::new();
        let page = page_with(
            &mut doc,
            vec![ObjectKind::Rect(BoxShape { turn: Default::default(),
                x: Length::from_pt(0.0),
                y: Length::from_pt(0.0),
                width: Length::from_pt(10.0),
                height: Length::from_pt(10.0),
                corner: crate::model::Corner::default(),
                style: Style { fill: None, stroke: None, image: None },
            })],
        );
        assert_eq!(page_text(&page), "");
    }

    #[test]
    fn points_are_written_with_up_to_five_decimals() {
        assert_eq!(fmt_pt(Length::from_pt(12.0)), "12");
        assert_eq!(fmt_pt(Length::from_pt(-0.5)), "-0.5");
        assert_eq!(fmt_pt(Length::from_mm(210.0)), "595.27559");
        assert_eq!(fmt_pt(Length::from_mm(297.0)), "841.88976");
        assert_eq!(fmt_pt(Length::from_mm(1.0)), "2.83465");
        assert_eq!(fmt_pt(Length::from_units(1)), "0.00001");
        assert_eq!(fmt_pt(Length::from_units(-1)), "-0.00001");
        assert_eq!(fmt_pt(Length::from_units(0)), "0");
    }

    #[test]
    fn corner_styles_are_written_only_when_not_sharp() {
        let mut doc = Document::new();
        let stroke = |join| Style {
            fill: None,
            stroke: Some(Stroke { color: BLUE, width: Length::from_pt(1.0), join, ..Default::default() }),
            image: None,
        };
        let rect = |style| ObjectKind::Rect(BoxShape { turn: Default::default(),
            corner: crate::model::Corner::default(),
            x: Length::from_pt(0.0),
            y: Length::from_pt(0.0),
            width: Length::from_pt(10.0),
            height: Length::from_pt(10.0),
            style,
        });
        let page = page_with(&mut doc, vec![rect(stroke(Join::Sharp)), rect(stroke(Join::Round)), rect(stroke(Join::Cut))]);
        let text = page_text(&page);
        assert_eq!(text.matches(" j\n").count(), 2, "page content was: {text}");
        assert!(text.contains("1 j\n") && text.contains("2 j\n"));
    }

    /// Three A4 pages (page 2 left of page 3 with facing pages), and a
    /// 20 mm wide rectangle on page 2 at x.
    fn spread_doc(x_mm: f64) -> Document {
        let mut doc = Document::new();
        for _ in 0..3 {
            doc.add_page(Length::from_mm(210.0), Length::from_mm(297.0));
        }
        let id = doc.new_id();
        doc.pages[1].objects.push(DocObject::new(
            id,
            ObjectKind::Rect(BoxShape { turn: Default::default(),
                x: Length::from_mm(x_mm),
                y: Length::from_mm(10.0),
                width: Length::from_mm(20.0),
                height: Length::from_mm(10.0),
                corner: crate::model::Corner::default(),
                style: Style::fill(Color { r: 255, g: 0, b: 0 }),
            }),
        ));
        doc.facing_pages = true;
        doc
    }

    #[test]
    fn an_object_across_the_spine_prints_on_both_pages() {
        let doc = spread_doc(200.0); // 10 mm on page 2, 10 mm on page 3
        assert!(content(&doc, 1).contains(" re\n"));
        let right = content(&doc, 2);
        // Moved left by page 2's width (210 mm = 595.27559 pt).
        assert!(right.starts_with("q\n1 0 0 1 -595.27559 0 cm\n"), "{right}");
        assert!(right.contains(" re\n"));
        assert_eq!(content(&doc, 0), "");
    }

    #[test]
    fn objects_inside_their_page_print_only_there() {
        let doc = spread_doc(190.0); // ends exactly at the spine
        assert_eq!(content(&doc, 2), "");
    }

    #[test]
    fn without_facing_pages_nothing_prints_on_the_neighbour() {
        let mut doc = spread_doc(200.0);
        doc.facing_pages = false;
        assert_eq!(content(&doc, 2), "");
    }

    #[test]
    fn the_right_pages_objects_lie_above_the_left_pages() {
        let mut doc = spread_doc(200.0);
        let id = doc.new_id();
        doc.pages[2].objects.push(DocObject::new(id, rect(-5.0, Color { r: 0, g: 0, b: 255 }))); // crosses the spine
        // On page 2 (left) the borrowed blue rectangle comes after its own red one.
        let left = content(&doc, 1);
        assert!(left.find("1.0000 0.0000 0.0000 rg").unwrap() < left.find("0.0000 0.0000 1.0000 rg").unwrap());
        // On page 3 (right) the borrowed red one comes first.
        let right = content(&doc, 2);
        assert!(right.find("1.0000 0.0000 0.0000 rg").unwrap() < right.find("0.0000 0.0000 1.0000 rg").unwrap());
    }

    #[test]
    fn text_is_written_as_real_text_with_embedded_fonts() {
        let doc = crate::text::sample_document();
        let bytes = to_pdf_bytes(&doc).unwrap();
        // Opens again unchanged (the fingerprint of the pages matches).
        let loaded = crate::load::from_pdf_bytes_checked(&bytes).unwrap();
        assert_eq!(loaded.status, crate::load::ContentStatus::Unchanged);
        assert_eq!(loaded.document.pages[0].objects.len(), doc.pages[0].objects.len());
        let pdf = PdfDoc::load_mem(&bytes).unwrap();
        let page_id = *pdf.get_pages().values().next().unwrap();
        let content = String::from_utf8(pdf.get_page_content(page_id)).unwrap();
        assert!(content.contains("BT\n0.0000 0.0000 0.0000 rg\n/F1 48 Tf\n"));
        assert!(content.contains(" Tm [<"));
        assert!(content.contains("] TJ\n"));
        // Five faces (bold, light italic, regular, italic, semibold), each a
        // Type 0 font with its program embedded and a ToUnicode table.
        let page = pdf.get_dictionary(page_id).unwrap();
        let resources = pdf.dereference(page.get(b"Resources").unwrap()).unwrap().1.as_dict().unwrap();
        let fonts = resources.get(b"Font").unwrap().as_dict().unwrap();
        assert_eq!(fonts.len(), 5);
        for (_, font) in fonts.iter() {
            let font = pdf.dereference(font).unwrap().1.as_dict().unwrap();
            assert_eq!(font.get(b"Subtype").unwrap().as_name().unwrap(), b"Type0");
            assert!(font.get(b"ToUnicode").is_ok());
            let name = font.get(b"BaseFont").unwrap().as_name().unwrap();
            assert!(!name.contains(&b'+'), "the license allows the whole font: no subset tag");
            let descendants = font.get(b"DescendantFonts").unwrap().as_array().unwrap();
            let cid = pdf.dereference(&descendants[0]).unwrap().1.as_dict().unwrap();
            let descriptor = pdf.dereference(cid.get(b"FontDescriptor").unwrap()).unwrap().1.as_dict().unwrap();
            let file = pdf.dereference(descriptor.get(b"FontFile2").unwrap()).unwrap().1.as_stream().unwrap().decompressed_content().unwrap();
            assert!(crate::fonts::glyph_for(&file, 0, 'Ж') != 0, "also letters the text does not use");
        }
        // Saving twice gives the same file.
        assert_eq!(bytes, to_pdf_bytes(&doc).unwrap());
    }

    #[test]
    fn glyphs_are_placed_exactly() {
        // 1 pt type, a glyph at x = 0 of a frame at 10 mm: Tm x = 28.34646 pt.
        assert_eq!(fmt_pt(Length::from_mm(10.0)), "28.34646");
        assert_eq!(fmt_size(12.0), "12");
        assert_eq!(fmt_size(10.5), "10.5");
    }

    #[test]
    fn every_glyph_lands_where_the_layout_puts_it() {
        // Replay the page the way a PDF viewer does (Tm sets the start, each
        // glyph moves on by its listed width, TJ numbers move back) and check
        // every glyph's x against the layout.
        let doc = crate::text::sample_document();
        let mut fonts = FontSet::default();
        let content = page_content(&doc, 0, &mut fonts);
        let mut placed: Vec<f64> = Vec::new();
        let (mut font, mut size, mut pen, mut line_x) = (0usize, 0.0f64, 0.0f64, 0.0f64);
        let tokens: Vec<&str> = content
            .split(|c: char| c.is_whitespace() || c == '[' || c == ']')
            .filter(|t| !t.is_empty())
            .collect();
        for (i, t) in tokens.iter().enumerate() {
            if *t == "Tf" {
                font = tokens[i - 2][2..].parse::<usize>().unwrap() - 1;
                size = tokens[i - 1].parse().unwrap();
            } else if *t == "Tm" {
                pen = tokens[i - 2].parse().unwrap();
                line_x = pen;
            } else if *t == "Td" {
                line_x += tokens[i - 2].parse::<f64>().unwrap();
                pen = line_x;
            } else if t.starts_with('<') && t.ends_with('>') {
                let cid = u16::from_str_radix(&t[1..t.len() - 1], 16).unwrap();
                placed.push(pen);
                pen += fonts.width(font, cid) as f64 * size / 1000.0;
            } else if let Ok(n) = t.parse::<f64>() {
                if tokens.get(i + 1).is_some_and(|n| n.starts_with('<')) && i > 0 && tokens[i - 1] != "Tf" && !tokens.get(i + 1).is_some_and(|n| *n == "Td") {
                    pen -= n * size / 1000.0;
                }
            }
        }
        let mut expected: Vec<f64> = Vec::new();
        for o in &doc.pages[0].objects {
            if let ObjectKind::Text(t) = &o.kind {
                for run in &crate::text::layout(&doc, t).runs {
                    for &(_, gx, _) in &run.glyphs {
                        expected.push((t.x + Length::from_pt(gx as f64)).to_pt());
                    }
                }
            }
        }
        assert_eq!(placed.len(), expected.len());
        let worst = placed.iter().zip(&expected).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
        // Under 0.0002 pt (0.00007 mm), far below the 0.01 mm rule.
        assert!(worst < 0.0002, "worst {worst} pt");
    }

    #[test]
    fn saving_again_is_quick() {
        let doc = crate::text::sample_document();
        let first = to_pdf_bytes(&doc).unwrap();
        let start = std::time::Instant::now();
        let second = to_pdf_bytes(&doc).unwrap();
        assert_eq!(first, second);
        println!("second save: {:?}", start.elapsed());
    }

    #[test]
    fn stored_fonts_keep_their_names() {
        let id = (1, 0);
        let files = vec![("A.ttf".to_string(), id), ("A (2).ttf".to_string(), id)];
        assert_eq!(unique_name(&files, "B.ttf"), "B.ttf");
        assert_eq!(unique_name(&files, "A.ttf"), "A (3).ttf");
        assert_eq!(text_string("Ab"), Object::string_literal("Ab"));
        assert_eq!(text_string("ё"), Object::String(vec![0xFE, 0xFF, 0x04, 0x51], lopdf::StringFormat::Hexadecimal));
        let doc = crate::text::sample_document();
        let bytes = to_pdf_bytes(&doc).unwrap();
        let pdf = PdfDoc::load_mem(&bytes).unwrap();
        let names: Vec<String> = crate::load::embedded_files(&pdf).into_iter().map(|(n, _, _)| n).collect();
        assert_eq!(names, ["SourceSans3VF-Italic.ttf", "SourceSans3VF-Upright.ttf", EMBEDDED_NAME]);
        // Opening finds them by their bytes.
        let loaded = crate::load::from_pdf_bytes(&bytes).unwrap();
        assert_eq!(loaded.font_data.len(), 2);
    }
}

#[cfg(test)]
mod print_tests {
    use super::*;
    use crate::model::{BoxShape, ObjectKind, Style};

    #[test]
    fn a_print_pdf_has_trim_and_bleed_boxes_marks_and_nothing_attached() {
        // Step 18b: an A4 page with 3 mm bleed; a rectangle reaching past
        // the top-left corner is cut at the bleed.
        let mut doc = Document::new();
        doc.add_page(Length::from_mm(210.0), Length::from_mm(297.0));
        let rect = BoxShape {
            x: Length::from_mm(-10.0),
            y: Length::from_mm(-10.0),
            width: Length::from_mm(50.0),
            height: Length::from_mm(50.0),
            corner: Default::default(),
            style: Style { fill: Some(crate::model::Color { r: 200, g: 0, b: 0 }), stroke: None, image: None },
            turn: Default::default(),
        };
        let id = doc.new_id();
        doc.pages[0].objects.push(DocObject::new(id, ObjectKind::Rect(rect)));
        let options = PrintOptions { crop_marks: true, info: Some(vec!["Poster   Page 1".into()]), title: "Poster".into(), page_only: false, paper: None, picture_ppi: None, picture_packing: Default::default(), cut_pictures: false };
        let bytes = print_pdf(&doc, &[0], &options).unwrap();
        let pdf = PdfDoc::load_mem(&bytes).unwrap();
        let pages = pdf.get_pages();
        assert_eq!(pages.len(), 1);
        let page = pdf.get_dictionary(pages[&1]).unwrap();
        let numbers = |key: &[u8]| -> Vec<f64> {
            page.get(key).unwrap().as_array().unwrap().iter().map(|o| o.as_float().unwrap() as f64).collect()
        };
        let mm = |v: f64| Length::from_mm(v).to_pt();
        // Room on each side: 3 mm to the marks + 5 mm marks + 1 mm.
        let room = mm(9.0);
        let close = |a: &[f64], b: &[f64]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.001);
        assert!(close(&numbers(b"MediaBox"), &[0.0, 0.0, mm(210.0) + 2.0 * room, mm(297.0) + 2.0 * room]));
        assert!(close(&numbers(b"TrimBox"), &[room, room, room + mm(210.0), room + mm(297.0)]));
        assert!(close(&numbers(b"BleedBox"), &[room - mm(3.0), room - mm(3.0), room + mm(213.0), room + mm(300.0)]));
        let content = String::from_utf8(pdf.get_page_content(pages[&1])).unwrap();
        assert!(content.contains("re W n"), "{content}");
        assert!(content.contains("0.25 w"), "{content}");
        assert!(content.matches(" l\n").count() >= 8, "{content}");
        // No editable data, no attachments; title and program in the details.
        let catalog = pdf.catalog().unwrap();
        assert!(catalog.get(b"Names").is_err() && catalog.get(b"AF").is_err());
        assert!(!bytes.windows(b"designapp-document".len()).any(|w| w == b"designapp-document"));
        let info = pdf.trailer.get(b"Info").unwrap().as_reference().unwrap();
        let info = pdf.get_dictionary(info).unwrap();
        assert_eq!(info.get(b"Title").unwrap().as_str().unwrap(), b"Poster");
        // The information line's font is embedded.
        assert!(bytes.windows(b"FontFile".len()).any(|w| w == b"FontFile"));
    }

    #[test]
    fn without_marks_the_paper_is_the_bleed_box() {
        let mut doc = Document::new();
        doc.add_page(Length::from_mm(210.0), Length::from_mm(297.0));
        let bytes = print_pdf(&doc, &[0], &PrintOptions::default()).unwrap();
        let pdf = PdfDoc::load_mem(&bytes).unwrap();
        let page = pdf.get_dictionary(pdf.get_pages()[&1]).unwrap();
        let media: Vec<f64> = page.get(b"MediaBox").unwrap().as_array().unwrap().iter().map(|o| o.as_float().unwrap() as f64).collect();
        let w = Length::from_mm(216.0).to_pt();
        assert!((media[2] - w).abs() < 0.001, "{media:?}");
    }

    #[test]
    fn printing_on_a_chosen_paper_fits_the_page_into_its_margins() {
        let mut doc = Document::new();
        doc.add_page(Length::from_mm(100.0), Length::from_mm(50.0));
        let a4 = Paper { width: Length::from_mm(210.0).to_pt(), height: Length::from_mm(297.0).to_pt(), margins: [Length::from_mm(10.0).to_pt(); 4] };
        let options = PrintOptions { page_only: true, paper: Some(a4), ..Default::default() };
        let bytes = print_pdf(&doc, &[0], &options).unwrap();
        let pdf = PdfDoc::load_mem(&bytes).unwrap();
        let page = pdf.get_dictionary(pdf.get_pages()[&1]).unwrap();
        let numbers = |key: &[u8]| -> Vec<f64> { page.get(key).unwrap().as_array().unwrap().iter().map(|o| o.as_float().unwrap() as f64).collect() };
        let mm = |v: f64| Length::from_mm(v).to_pt();
        let media = numbers(b"MediaBox");
        assert!((media[2] - mm(210.0)).abs() < 0.001 && (media[3] - mm(297.0)).abs() < 0.001, "{media:?}");
        // 100 x 50 mm (sideways) onto upright paper: turned, 50 x 100 mm
        // scaled to the 277 mm tall area: 138.5 x 277 mm, centred.
        let trim = numbers(b"TrimBox");
        let want = [mm(35.75), mm(10.0), mm(174.25), mm(287.0)];
        for (a, b) in trim.iter().zip(want) {
            assert!((a - b).abs() < 0.01, "{trim:?} vs {want:?}");
        }
    }

    #[test]
    fn a_page_is_turned_with_sideways_paper() {
        let mm = |v: f64| Length::from_mm(v).to_pt();
        let landscape = Paper { width: mm(297.0), height: mm(210.0), margins: [0.0; 4] };
        // An upright A4 page onto sideways A4: turned, filling the paper.
        let m = landscape.matrix(mm(210.0), mm(297.0));
        let p = |x: f64, y: f64| (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]);
        let close = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6;
        // The page's top-left corner (0, h) lands at the paper's bottom-left;
        // its bottom-left (0, 0) at the bottom-right: its top is at the left.
        assert!(close(p(0.0, mm(297.0)), (0.0, 0.0)), "{:?}", p(0.0, mm(297.0)));
        assert!(close(p(0.0, 0.0), (mm(297.0), 0.0)));
        assert!(close(p(mm(210.0), mm(297.0)), (0.0, mm(210.0))));
        // Same way round: not turned.
        assert!(!landscape.turns(mm(297.0), mm(210.0)));
    }

    #[test]
    fn printing_writes_exactly_the_page() {
        let mut doc = Document::new();
        doc.add_page(Length::from_mm(210.0), Length::from_mm(297.0));
        doc.add_page(Length::from_mm(100.0), Length::from_mm(50.0));
        let options = PrintOptions { page_only: true, ..Default::default() };
        let bytes = print_pdf(&doc, &[0, 1], &options).unwrap();
        let pdf = PdfDoc::load_mem(&bytes).unwrap();
        for (n, (w, h)) in [(1, (210.0, 297.0)), (2, (100.0, 50.0))] {
            let page = pdf.get_dictionary(pdf.get_pages()[&n]).unwrap();
            let media: Vec<f64> = page.get(b"MediaBox").unwrap().as_array().unwrap().iter().map(|o| o.as_float().unwrap() as f64).collect();
            assert!(media[0].abs() < 0.001 && media[1].abs() < 0.001, "{media:?}");
            assert!((media[2] - Length::from_mm(w).to_pt()).abs() < 0.001, "{media:?}");
            assert!((media[3] - Length::from_mm(h).to_pt()).abs() < 0.001, "{media:?}");
        }
    }
}
