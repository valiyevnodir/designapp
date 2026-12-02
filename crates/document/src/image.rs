//! Images (Step 15). An image is a FILL that a shape can have (like Figma):
//! the shape's `Style::image` names the picture by its key and says how it
//! sits in the shape (Fill, Fit, Crop, Tile). The pictures themselves are
//! kept in `Document::image_data`, never in the JSON.
//!
//! How a picture is stored (owner, 28 Nov 2026, answer A): ONCE, as the
//! picture the PDF pages show. A JPEG photo is kept byte for byte (never
//! compressed again); other formats become lossless pixels (8 bits per
//! channel, gray or RGB, plus a separate see-through channel). Opening a file
//! reads the pictures back from its pages.
//!
//! Phone photos usually store their pixels sideways plus an "orientation"
//! note (EXIF). A JPEG keeps its bytes, so the note is applied when drawing
//! (screen and PDF, `raw_to_shown`); other formats are turned upright when
//! they are imported.

use std::io::Cursor;
use std::sync::Arc;

use crate::model::{ImageFill, ImageMode};
use crate::units::Length;

/// A stored picture.
#[derive(Debug, Clone)]
pub enum ImageData {
    /// A JPEG file kept byte for byte (gray or color).
    Jpeg {
        bytes: Vec<u8>,
        /// Size of the stored pixels (before the orientation is applied).
        width: u32,
        height: u32,
        /// 1 = gray, 3 = color.
        components: u8,
        /// EXIF orientation, 1 (upright) to 8.
        orientation: u8,
    },
    /// Upright pixels, 8 bits per channel: 1 channel (gray) or 3 (RGB), plus
    /// an optional see-through channel (0 = clear, 255 = solid).
    Pixels {
        width: u32,
        height: u32,
        channels: u8,
        data: Vec<u8>,
        alpha: Option<Vec<u8>>,
    },
    /// A picture already safely in the working file on disk (Step 15d-2):
    /// its bytes are read from the file when they are needed (drawing,
    /// copying, saving the whole file), not kept in memory.
    InFile(InFile),
}

/// Two pictures are the same when they hold the same picture (one in
/// memory and one in the file can be equal: the key covers every byte).
impl PartialEq for ImageData {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (ImageData::Jpeg { bytes: a, width: w1, height: h1, components: c1, orientation: o1 }, ImageData::Jpeg { bytes: b, width: w2, height: h2, components: c2, orientation: o2 }) => {
                a == b && w1 == w2 && h1 == h2 && c1 == c2 && o1 == o2
            }
            (ImageData::Pixels { width: w1, height: h1, channels: c1, data: d1, alpha: a1 }, ImageData::Pixels { width: w2, height: h2, channels: c2, data: d2, alpha: a2 }) => {
                w1 == w2 && h1 == h2 && c1 == c2 && d1 == d2 && a1 == a2
            }
            _ => self.key() == other.key() && self.raw_size() == other.raw_size(),
        }
    }
}

impl Eq for ImageData {}

/// Where a picture's bytes sit in the working file.
#[derive(Debug, Clone)]
pub struct InFile {
    /// The picture's key (checked again whenever the bytes are read).
    pub key: String,
    pub width: u32,
    pub height: u32,
    pub form: InFileForm,
    /// The picture's stream in the file: where it starts and how long it is.
    pub main: Span,
    /// The see-through channel's stream (pixels only).
    pub mask: Option<Span>,
    pub file: Arc<OpenFile>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InFileForm {
    /// JPEG bytes as they are.
    Jpeg { components: u8, orientation: u8 },
    /// Pixels (1 = gray, 3 = RGB), Flate-compressed or not (`Span::packed`).
    Pixels { channels: u8 },
}

/// Bytes `len` long from `offset` on; `packed` = Flate-compressed (pixels
/// are written packed only when that makes them smaller).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub offset: u64,
    pub len: u64,
    pub packed: bool,
}

/// A working file kept open while it is edited (Step 15d-2). On Linux,
/// FreeBSD, macOS, Android and iOS an open file stays readable even when it
/// is deleted or replaced, so pictures read from it never go missing; when
/// reading fails (a drive unplugged), the file is opened again by its path
/// (the drive may be back) and every read is checked against the picture's
/// key, so a different file is never used.
#[derive(Debug)]
pub struct OpenFile {
    path: std::sync::Mutex<std::path::PathBuf>,
    file: std::sync::Mutex<Option<std::fs::File>>,
}

impl OpenFile {
    pub fn open(path: &std::path::Path) -> std::io::Result<Arc<OpenFile>> {
        let file = std::fs::File::open(path)?;
        Ok(Arc::new(OpenFile { path: std::sync::Mutex::new(path.to_path_buf()), file: std::sync::Mutex::new(Some(file)) }))
    }

    /// Where the file is (where it is opened again if reading fails).
    pub fn path(&self) -> std::path::PathBuf {
        self.path.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// The file was renamed (it is the same file under another name).
    pub fn set_path(&self, path: &std::path::Path) {
        *self.path.lock().unwrap_or_else(|e| e.into_inner()) = path.to_path_buf();
    }

    /// The bytes of `span`.
    pub fn read(&self, span: Span) -> std::io::Result<Vec<u8>> {
        let mut guard = self.file.lock().unwrap_or_else(|e| e.into_inner());
        let read = |f: &mut std::fs::File| -> std::io::Result<Vec<u8>> {
            use std::io::{Read, Seek, SeekFrom};
            f.seek(SeekFrom::Start(span.offset))?;
            let mut out = vec![0; span.len as usize];
            f.read_exact(&mut out)?;
            Ok(out)
        };
        if let Some(f) = guard.as_mut() {
            if let Ok(bytes) = read(f) {
                return Ok(bytes);
            }
        }
        // Open it again (a drive that was unplugged may be back).
        *guard = None;
        let mut f = std::fs::File::open(self.path())?;
        let bytes = read(&mut f)?;
        *guard = Some(f);
        Ok(bytes)
    }
}

impl InFile {
    /// The picture in memory, read from the file and checked against its key
    /// (None when it cannot be read or is not the same picture).
    pub fn read(&self) -> Option<ImageData> {
        let main = self.file.read(self.main).ok()?;
        let data = match self.form {
            InFileForm::Jpeg { components, orientation } => ImageData::Jpeg { bytes: main, width: self.width, height: self.height, components, orientation },
            InFileForm::Pixels { channels } => {
                let pixels = self.width as usize * self.height as usize;
                let data = unpack(main, self.main.packed, pixels * channels as usize)?;
                let alpha = match self.mask {
                    Some(span) => Some(unpack(self.file.read(span).ok()?, span.packed, pixels)?),
                    None => None,
                };
                ImageData::Pixels { width: self.width, height: self.height, channels, data, alpha }
            }
        };
        (data.key() == self.key).then_some(data)
    }
}

/// Stored bytes as pixels, exactly `size` long (else None).
fn unpack(bytes: Vec<u8>, packed: bool, size: usize) -> Option<Vec<u8>> {
    if !packed {
        return (bytes.len() == size).then_some(bytes);
    }
    let stream = lopdf::Stream::new(lopdf::dictionary! { "Filter" => "FlateDecode" }, bytes);
    let out = stream.decompressed_content_with_limit(size).ok()?;
    (out.len() == size).then_some(out)
}

/// A picture's stored pixels: channels (1 gray, 3 RGB), the pixels, and the
/// see-through channel.
pub type StoredPixels<'a> = (u8, std::borrow::Cow<'a, [u8]>, Option<&'a [u8]>);

/// A stored picture, shared (the document is copied for undo and saving).
pub type ImageBytes = Arc<ImageData>;

/// An imported picture, with the pixels per inch its file asks for (None:
/// not set, or one of the meaningless defaults 72 and 96).
pub struct Imported {
    pub data: ImageData,
    pub ppi: Option<f64>,
}

/// The pixels per inch used when a file sets none (owner: 300 is the usual
/// print resolution).
pub const DEFAULT_PPI: f64 = 300.0;

fn fnv(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

impl ImageData {
    /// The picture's key: a hash of what is stored plus its length (like
    /// fonts), so the same picture placed twice is stored once, and a file
    /// read back is checked against it.
    pub fn key(&self) -> String {
        let start = 0xcbf2_9ce4_8422_2325_u64;
        match self {
            ImageData::InFile(f) => f.key.clone(),
            ImageData::Jpeg { bytes, .. } => format!("{:016x}-{}", fnv(start, bytes), bytes.len()),
            ImageData::Pixels { width, height, channels, data, alpha } => {
                let mut h = fnv(start, format!("pixels {width}x{height}x{channels}").as_bytes());
                h = fnv(h, data);
                if let Some(a) = alpha {
                    h = fnv(h, b"alpha");
                    h = fnv(h, a);
                }
                format!("{h:016x}-p{}", data.len() + alpha.as_ref().map_or(0, |a| a.len()))
            }
        }
    }

    /// Size of the stored pixels.
    pub fn raw_size(&self) -> (u32, u32) {
        match self {
            ImageData::Jpeg { width, height, .. } | ImageData::Pixels { width, height, .. } => (*width, *height),
            ImageData::InFile(f) => (f.width, f.height),
        }
    }

    pub fn orientation(&self) -> u8 {
        match self {
            ImageData::Jpeg { orientation, .. } => *orientation,
            ImageData::Pixels { .. } => 1,
            ImageData::InFile(f) => match f.form {
                InFileForm::Jpeg { orientation, .. } => orientation,
                InFileForm::Pixels { .. } => 1,
            },
        }
    }

    /// Size as shown (upright), in pixels.
    pub fn shown_size(&self) -> (u32, u32) {
        let (w, h) = self.raw_size();
        if self.orientation() >= 5 { (h, w) } else { (w, h) }
    }

    pub fn has_alpha(&self) -> bool {
        matches!(self, ImageData::Pixels { alpha: Some(_), .. }) || matches!(self, ImageData::InFile(f) if f.mask.is_some())
    }

    /// The picture with its bytes in memory: itself, or read from the file.
    pub fn in_memory(&self) -> Option<std::borrow::Cow<'_, ImageData>> {
        match self {
            ImageData::InFile(f) => f.read().map(std::borrow::Cow::Owned),
            other => Some(std::borrow::Cow::Borrowed(other)),
        }
    }

    /// The same picture as kept in `file` at `main` (and `mask`), once it is
    /// safely there (None when it already is, or the spans do not fit).
    pub fn in_file(&self, file: &Arc<OpenFile>, main: Span, mask: Option<Span>) -> Option<ImageData> {
        let (width, height) = self.raw_size();
        let form = match self {
            ImageData::Jpeg { components, orientation, .. } => InFileForm::Jpeg { components: *components, orientation: *orientation },
            ImageData::Pixels { channels, alpha, .. } => {
                if alpha.is_some() != mask.is_some() {
                    return None;
                }
                InFileForm::Pixels { channels: *channels }
            }
            ImageData::InFile(_) => return None,
        };
        Some(ImageData::InFile(InFile { key: self.key(), width, height, form, main, mask, file: file.clone() }))
    }

    /// The stored pixels (not turned upright), without making RGBA: channels
    /// (1 gray or 3 RGB), the pixels, and the see-through channel. A JPEG is
    /// decoded; None for a picture in the file (read it with `in_memory`) or
    /// a JPEG that cannot be read.
    pub fn pixels(&self) -> Option<StoredPixels<'_>> {
        use std::borrow::Cow;
        match self {
            ImageData::Pixels { channels, data, alpha, .. } => Some((*channels, Cow::Borrowed(data.as_slice()), alpha.as_deref())),
            ImageData::Jpeg { bytes, width, height, .. } => {
                let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Jpeg).ok()?.to_rgb8();
                (img.width() == *width && img.height() == *height).then(|| (3, Cow::Owned(img.into_raw()), None))
            }
            ImageData::InFile(_) => None,
        }
    }

    /// Kept in the file, not in memory?
    pub fn is_in_file(&self) -> bool {
        matches!(self, ImageData::InFile(_))
    }

    /// The stored pixels (not turned upright) as RGBA, 8 bits, straight
    /// (not premultiplied). None when a JPEG cannot be read.
    pub fn rgba(&self) -> Option<(u32, u32, Vec<u8>)> {
        match self {
            ImageData::InFile(f) => f.read()?.rgba(),
            ImageData::Jpeg { bytes, width, height, .. } => {
                let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Jpeg).ok()?;
                let rgba = img.to_rgba8();
                (rgba.width() == *width && rgba.height() == *height).then(|| (*width, *height, rgba.into_raw()))
            }
            ImageData::Pixels { width, height, channels, data, alpha } => {
                let n = (*width as usize) * (*height as usize);
                let mut out = Vec::with_capacity(n * 4);
                for i in 0..n {
                    let a = alpha.as_ref().map_or(255, |a| a[i]);
                    if *channels == 1 {
                        let g = data[i];
                        out.extend_from_slice(&[g, g, g, a]);
                    } else {
                        out.extend_from_slice(&[data[i * 3], data[i * 3 + 1], data[i * 3 + 2], a]);
                    }
                }
                Some((*width, *height, out))
            }
        }
    }
}

/// Where a point of the stored picture appears in the upright picture:
/// (u, v) and the result in 0..1, u to the right, v down (EXIF orientations).
pub fn raw_to_shown(orientation: u8, u: f64, v: f64) -> (f64, f64) {
    match orientation {
        2 => (1.0 - u, v),
        3 => (1.0 - u, 1.0 - v),
        4 => (u, 1.0 - v),
        5 => (v, u),
        6 => (1.0 - v, u),
        7 => (1.0 - v, 1.0 - u),
        8 => (v, 1.0 - u),
        _ => (u, v),
    }
}

/// The affine map from the stored picture's unit square (u right, v down) to
/// `rect` [left, top, right, bottom] (any units, y down), applying the
/// orientation: [a, b, c, d, e, f] with x = a u + c v + e, y = b u + d v + f.
pub fn raw_matrix(orientation: u8, rect: [f64; 4]) -> [f64; 6] {
    let place = |u: f64, v: f64| {
        let (s, t) = raw_to_shown(orientation, u, v);
        (rect[0] + s * (rect[2] - rect[0]), rect[1] + t * (rect[3] - rect[1]))
    };
    let (e, f) = place(0.0, 0.0);
    let (x1, y1) = place(1.0, 0.0);
    let (x2, y2) = place(0.0, 1.0);
    [x1 - e, y1 - f, x2 - e, y2 - f, e, f]
}

/// Where the whole (upright) picture lies for a shape whose box is `b`
/// [left, top, right, bottom] in points; `shown` = the picture's upright size
/// in pixels. Fill covers the box (the picture's edges cut off), Fit shows
/// all of it, Crop is the user's own placement (fractions of the box), Tile
/// gives one tile (starting at the box's top-left).
pub fn placement(fill: &ImageFill, shown: (u32, u32), b: [f64; 4]) -> [f64; 4] {
    let (bw, bh) = (b[2] - b[0], b[3] - b[1]);
    let (iw, ih) = (shown.0.max(1) as f64, shown.1.max(1) as f64);
    let centered = |scale: f64| {
        let (w, h) = (iw * scale, ih * scale);
        let x = b[0] + (bw - w) / 2.0;
        let y = b[1] + (bh - h) / 2.0;
        [x, y, x + w, y + h]
    };
    match fill.mode {
        ImageMode::Fill => centered((bw / iw).max(bh / ih)),
        ImageMode::Fit => centered((bw / iw).min(bh / ih)),
        ImageMode::Crop => match fill.crop {
            Some([x, y, w, h]) => {
                // The stored place, in fractions of the box. A box whose
                // proportions changed since then would stretch it; a picture
                // is NEVER stretched (owner): it is scaled evenly to cover
                // that stretched place, around the same middle.
                let f = |v: i64| v as f64 / 1_000_000.0;
                let (left, top) = (b[0] + f(x) * bw, b[1] + f(y) * bh);
                let (sw, sh) = (f(w) * bw, f(h) * bh);
                let scale = (sw / iw).max(sh / ih);
                let (pw, ph) = (iw * scale, ih * scale);
                let (cx, cy) = (left + sw / 2.0, top + sh / 2.0);
                [cx - pw / 2.0, cy - ph / 2.0, cx + pw / 2.0, cy + ph / 2.0]
            }
            None => centered((bw / iw).max(bh / ih)),
        },
        ImageMode::Tile => {
            let w = fill.tile_width.map_or(iw / DEFAULT_PPI * 72.0, |l| l.to_pt()).max(0.01);
            [b[0], b[1], b[0] + w, b[1] + w * ih / iw]
        }
    }
}

/// The size a picture gets when it is placed: its pixels at `ppi`.
pub fn natural_size(data: &ImageData, ppi: f64) -> (Length, Length) {
    let (w, h) = data.shown_size();
    let inch = |px: u32| Length::from_units((px as f64 / ppi * 9_144_000.0).round() as i64);
    (inch(w), inch(h))
}

/// A file's own pixels per inch, if it sets one that means something:
/// missing, 72 and 96 are the usual meaningless defaults (owner's rule).
fn meaningful(ppi: Option<f64>) -> Option<f64> {
    ppi.filter(|p| p.is_finite() && *p >= 1.0 && (p - 72.0).abs() > 0.5 && (p - 96.0).abs() > 0.5)
}

/// Reads a picture file (JPEG, PNG, WebP, TIFF, GIF: the first frame).
pub fn import(bytes: &[u8]) -> Result<Imported, String> {
    let format = image::guess_format(bytes).map_err(|_| "this is not a picture file DesignApp can read".to_string())?;
    if format == image::ImageFormat::Jpeg {
        let info = jpeg_info(bytes).ok_or_else(|| "this JPEG file is damaged".to_string())?;
        // Gray and color JPEGs are kept as they are; others (CMYK) become pixels.
        if (info.components == 1 || info.components == 3) && info.width > 0 && info.height > 0 {
            let data = ImageData::Jpeg {
                bytes: bytes.to_vec(),
                width: info.width,
                height: info.height,
                components: info.components,
                orientation: info.orientation,
            };
            // Reading all its pixels would take long for big photos (0.75 s
            // for 58 megapixels); the screen reads it in the background.
            return Ok(Imported { data, ppi: meaningful(info.ppi) });
        }
    }
    let ppi = match format {
        image::ImageFormat::Png => png_ppi(bytes),
        image::ImageFormat::Tiff => tiff_fields(bytes).and_then(|t| t.ppi()),
        image::ImageFormat::Jpeg => jpeg_info(bytes).and_then(|i| i.ppi),
        _ => None,
    };
    use image::ImageDecoder;
    let mut decoder = image::ImageReader::with_format(Cursor::new(bytes), format)
        .into_decoder()
        .map_err(|e| format!("the picture cannot be read: {e}"))?;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = image::DynamicImage::from_decoder(decoder).map_err(|e| format!("the picture cannot be read: {e}"))?;
    img.apply_orientation(orientation);
    Ok(Imported { data: pixels_of(&img), ppi: meaningful(ppi) })
}

/// Upright pixels: gray stays gray, the see-through channel only when some
/// pixel is not solid.
fn pixels_of(img: &image::DynamicImage) -> ImageData {
    let (width, height) = (img.width(), img.height());
    let gray = matches!(img.color(), image::ColorType::L8 | image::ColorType::L16 | image::ColorType::La8 | image::ColorType::La16);
    let rgba = img.to_rgba8().into_raw();
    let pixels = rgba.as_chunks::<4>().0;
    let alpha: Vec<u8> = pixels.iter().map(|p| p[3]).collect();
    let alpha = alpha.iter().any(|a| *a != 255).then_some(alpha);
    let data: Vec<u8> = if gray {
        pixels.iter().map(|p| p[0]).collect()
    } else {
        pixels.iter().flat_map(|p| [p[0], p[1], p[2]]).collect()
    };
    ImageData::Pixels { width, height, channels: if gray { 1 } else { 3 }, data, alpha }
}

/// What a JPEG's markers say.
#[derive(Debug, Default)]
pub struct JpegInfo {
    pub width: u32,
    pub height: u32,
    pub components: u8,
    pub orientation: u8,
    pub ppi: Option<f64>,
}

/// Walks a JPEG's markers up to the image data: size and color channels
/// (SOF), pixels per inch (JFIF, or EXIF), orientation (EXIF).
pub fn jpeg_info(bytes: &[u8]) -> Option<JpegInfo> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut info = JpegInfo { orientation: 1, ..Default::default() };
    let mut jfif_ppi = None;
    let mut exif_ppi = None;
    let mut i = 2;
    while i + 4 <= bytes.len() {
        if bytes[i] != 0xFF {
            i += 1;
            continue;
        }
        let marker = bytes[i + 1];
        if marker == 0xFF {
            i += 1;
            continue;
        }
        if marker == 0x01 || (0xD0..=0xD9).contains(&marker) {
            i += 2;
            continue;
        }
        let len = u16::from_be_bytes([bytes[i + 2], bytes[i + 3]]) as usize;
        let seg = bytes.get(i + 4..i + 2 + len)?;
        match marker {
            0xE0 if seg.starts_with(b"JFIF\0") && seg.len() >= 12 => {
                let density = u16::from_be_bytes([seg[8], seg[9]]) as f64;
                jfif_ppi = match seg[7] {
                    1 => Some(density),
                    2 => Some(density * 2.54),
                    _ => None,
                };
            }
            0xE1 if seg.starts_with(b"Exif\0\0") => {
                if let Some(t) = tiff_fields(&seg[6..]) {
                    info.orientation = t.orientation.filter(|o| (1..=8).contains(o)).unwrap_or(1) as u8;
                    exif_ppi = t.ppi();
                }
            }
            0xC0..=0xCF if marker != 0xC4 && marker != 0xC8 && marker != 0xCC && seg.len() >= 6 => {
                info.height = u16::from_be_bytes([seg[1], seg[2]]) as u32;
                info.width = u16::from_be_bytes([seg[3], seg[4]]) as u32;
                info.components = seg[5];
            }
            0xDA => break,
            _ => {}
        }
        i += 2 + len;
    }
    info.ppi = jfif_ppi.or(exif_ppi);
    (info.components > 0).then_some(info)
}

/// The few TIFF/EXIF fields we read.
#[derive(Debug, Default)]
struct TiffFields {
    orientation: Option<u16>,
    x_resolution: Option<f64>,
    unit: Option<u16>,
}

impl TiffFields {
    fn ppi(&self) -> Option<f64> {
        let r = self.x_resolution?;
        match self.unit.unwrap_or(2) {
            2 => Some(r),
            3 => Some(r * 2.54),
            _ => None,
        }
    }
}

/// The first directory of a TIFF structure (a TIFF file, or EXIF data).
fn tiff_fields(d: &[u8]) -> Option<TiffFields> {
    let little = match d.get(0..4)? {
        [b'I', b'I', 42, 0] => true,
        [b'M', b'M', 0, 42] => false,
        _ => return None,
    };
    let u16_at = |o: usize| d.get(o..o + 2).map(|b| if little { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) });
    let u32_at = |o: usize| d.get(o..o + 4).map(|b| {
        let a = [b[0], b[1], b[2], b[3]];
        if little { u32::from_le_bytes(a) } else { u32::from_be_bytes(a) }
    });
    let ifd = u32_at(4)? as usize;
    let count = u16_at(ifd)? as usize;
    let mut out = TiffFields::default();
    for k in 0..count {
        let e = ifd + 2 + k * 12;
        let (tag, kind) = (u16_at(e)?, u16_at(e + 2)?);
        match (tag, kind) {
            (0x0112, 3) => out.orientation = u16_at(e + 8),
            (0x0128, 3) => out.unit = u16_at(e + 8),
            (0x011A, 5) => {
                let at = u32_at(e + 8)? as usize;
                let (num, den) = (u32_at(at)?, u32_at(at + 4)?);
                if den > 0 {
                    out.x_resolution = Some(num as f64 / den as f64);
                }
            }
            _ => {}
        }
    }
    Some(out)
}

/// A PNG's pixels per inch (its pHYs chunk, when given per metre).
fn png_ppi(d: &[u8]) -> Option<f64> {
    let mut i = 8;
    while i + 8 <= d.len() {
        let len = u32::from_be_bytes(d[i..i + 4].try_into().ok()?) as usize;
        let kind = &d[i + 4..i + 8];
        if kind == b"pHYs" {
            let c = d.get(i + 8..i + 17)?;
            let per_metre = u32::from_be_bytes([c[0], c[1], c[2], c[3]]) as f64;
            return (c[8] == 1).then_some(per_metre * 0.0254);
        }
        if kind == b"IDAT" || kind == b"IEND" {
            return None;
        }
        i += 12 + len;
    }
    None
}

impl crate::model::Document {
    /// Keeps a picture in the document (once, however often it is placed)
    /// and gives its key.
    pub fn add_image(&mut self, data: ImageData) -> String {
        let key = data.key();
        self.image_data.entry(key.clone()).or_insert_with(|| Arc::new(data));
        key
    }
}

/// The images the document's shapes use (keys), in a stable order.
pub fn used_images(doc: &crate::model::Document) -> Vec<String> {
    fn walk(objects: &[crate::model::Object], out: &mut Vec<String>) {
        for o in objects {
            if let Some(fill) = crate::model::style_of(&o.kind).and_then(|s| s.image.as_ref()) {
                if !out.contains(&fill.image) {
                    out.push(fill.image.clone());
                }
            }
            walk(o.children(), out);
        }
    }
    let mut out = Vec::new();
    for page in &doc.pages {
        walk(&page.objects, &mut out);
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A small JPEG (w x h, color) made by the image library.
    pub fn jpeg(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbImage::from_fn(w, h, |x, y| image::Rgb([(x * 40) as u8, (y * 40) as u8, 128]));
        let mut out = Vec::new();
        image::DynamicImage::ImageRgb8(img).write_to(&mut Cursor::new(&mut out), image::ImageFormat::Jpeg).unwrap();
        out
    }

    /// A small PNG with a see-through corner.
    pub fn png(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_fn(w, h, |x, y| image::Rgba([200, (x * 30) as u8, (y * 30) as u8, if x == 0 && y == 0 { 0 } else { 255 }]));
        let mut out = Vec::new();
        image::DynamicImage::ImageRgba8(img).write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }

    #[test]
    fn jpegs_are_kept_byte_for_byte() {
        let bytes = jpeg(6, 4);
        let imported = import(&bytes).unwrap();
        match &imported.data {
            ImageData::Jpeg { bytes: kept, width, height, components, orientation } => {
                assert_eq!(kept, &bytes);
                assert_eq!((*width, *height, *components, *orientation), (6, 4, 3, 1));
            }
            other => panic!("expected a JPEG, got {other:?}"),
        }
        assert!(imported.data.rgba().is_some());
    }

    #[test]
    fn pngs_become_pixels_with_their_see_through_channel() {
        let imported = import(&png(3, 2)).unwrap();
        let ImageData::Pixels { width, height, channels, data, alpha } = &imported.data else { panic!() };
        assert_eq!((*width, *height, *channels), (3, 2, 3));
        assert_eq!(&data[3..6], &[200, 30, 0]);
        assert_eq!(alpha.as_ref().unwrap()[0], 0);
        assert_eq!(alpha.as_ref().unwrap()[1], 255);
    }

    #[test]
    fn meaningless_ppi_values_are_ignored() {
        assert_eq!(meaningful(Some(72.0)), None);
        assert_eq!(meaningful(Some(96.0)), None);
        assert_eq!(meaningful(None), None);
        assert_eq!(meaningful(Some(150.0)), Some(150.0));
    }

    #[test]
    fn orientation_turns_the_picture_upright() {
        // 6 = turned a quarter clockwise to show: the stored top-left lands top-right.
        assert_eq!(raw_to_shown(6, 0.0, 0.0), (1.0, 0.0));
        assert_eq!(raw_to_shown(6, 1.0, 0.0), (1.0, 1.0));
        let m = raw_matrix(6, [0.0, 0.0, 10.0, 20.0]);
        // u = 1, v = 0 -> (10, 20)
        assert_eq!((m[0] + m[4], m[1] + m[5]), (10.0, 20.0));
    }

    #[test]
    fn fill_covers_and_fit_shows_all() {
        let mut f = ImageFill { image: String::new(), mode: ImageMode::Fill, crop: None, tile_width: None };
        // A 200 x 100 picture in a 100 x 100 box.
        assert_eq!(placement(&f, (200, 100), [0.0, 0.0, 100.0, 100.0]), [-50.0, 0.0, 150.0, 100.0]);
        f.mode = ImageMode::Fit;
        assert_eq!(placement(&f, (200, 100), [0.0, 0.0, 100.0, 100.0]), [0.0, 25.0, 100.0, 75.0]);
    }

    #[test]
    fn a_hand_placed_picture_is_never_stretched() {
        // Placed to fill a 100 x 50 box exactly (a 200 x 100 picture)...
        let f = ImageFill { image: String::new(), mode: ImageMode::Crop, crop: Some([0, 0, 1_000_000, 1_000_000]), tile_width: None };
        assert_eq!(placement(&f, (200, 100), [0.0, 0.0, 100.0, 50.0]), [0.0, 0.0, 100.0, 50.0]);
        // ...then the box is made twice as tall: the picture grows evenly.
        let r = placement(&f, (200, 100), [0.0, 0.0, 100.0, 100.0]);
        assert!(((r[2] - r[0]) / (r[3] - r[1]) - 2.0).abs() < 1e-9, "{r:?}");
        assert_eq!(r, [-50.0, 0.0, 150.0, 100.0]);
    }

    #[test]
    fn natural_size_follows_the_ppi() {
        let data = import(&jpeg(300, 150)).unwrap().data;
        let (w, h) = natural_size(&data, 300.0);
        assert_eq!(w, Length::from_mm(25.4));
        assert_eq!(h, Length::from_mm(12.7));
    }

    #[test]
    fn png_ppi_is_read() {
        // A PNG with pHYs = 11811 per metre (300 per inch).
        let mut bytes = png(2, 2);
        let mut chunk = Vec::new();
        chunk.extend_from_slice(&9u32.to_be_bytes());
        let mut body = b"pHYs".to_vec();
        body.extend_from_slice(&11811u32.to_be_bytes());
        body.extend_from_slice(&11811u32.to_be_bytes());
        body.push(1);
        chunk.extend_from_slice(&body);
        chunk.extend_from_slice(&0u32.to_be_bytes());
        // After the 33-byte signature + IHDR.
        bytes.splice(33..33, chunk);
        let ppi = png_ppi(&bytes).unwrap();
        assert!((ppi - 300.0).abs() < 0.01, "{ppi}");
    }
}
