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

/// What a picture's colours are.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Colors {
    Gray,
    Rgb,
    Cmyk,
    /// Each pixel is a number into a list of RGB colours (red, green, blue
    /// bytes, one after another): PNG and GIF palettes.
    Indexed(Vec<u8>),
}

impl Colors {
    /// Values per pixel.
    pub fn channels(&self) -> u8 {
        match self {
            Colors::Gray | Colors::Indexed(_) => 1,
            Colors::Rgb => 3,
            Colors::Cmyk => 4,
        }
    }

    fn name(&self) -> &'static str {
        match self {
            Colors::Gray => "gray",
            Colors::Rgb => "rgb",
            Colors::Cmyk => "cmyk",
            Colors::Indexed(_) => "indexed",
        }
    }
}

/// How a picture's pixels are kept (Step 15e-1, owner, 4 Dec 2026: nothing a
/// PDF can hold is lost): its colours, bits per value (1, 2, 4, 8 or 16) and
/// its colour profile (ICC), as the file brought them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Look {
    pub colors: Colors,
    pub bits: u8,
    pub icc: Option<Arc<Vec<u8>>>,
}

impl Look {
    /// 8-bit gray (1) or RGB (3), no profile: what pictures were before 15e.
    pub fn plain(channels: u8) -> Look {
        Look { colors: if channels == 1 { Colors::Gray } else { Colors::Rgb }, bits: 8, icc: None }
    }

    fn is_plain(&self) -> bool {
        self.bits == 8 && self.icc.is_none() && matches!(self.colors, Colors::Gray | Colors::Rgb)
    }

    /// Bytes in one row of pixels (rows end on a whole byte, as in PDF).
    pub fn row_bytes(&self, width: u32) -> usize {
        (width as usize * self.colors.channels() as usize * self.bits as usize).div_ceil(8)
    }

    /// Bits per value of the see-through channel that goes with it.
    pub fn alpha_bits(&self) -> u8 {
        if self.bits == 16 { 16 } else { 8 }
    }
}

/// A picture kept in a packed form the PDF reads as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Packing {
    /// A PNG's own packed data (zlib with PNG row filters): the PDF reads it
    /// with FlateDecode and its PNG predictor, so it is never repacked.
    Png,
    /// Black-and-white fax data (CCITT Group 4 from a TIFF), as it is.
    /// `black_is_1`: the TIFF's white runs are dark (BlackIsZero).
    Fax { black_is_1: bool },
}

/// A stored picture.
#[derive(Debug, Clone)]
pub enum ImageData {
    /// A JPEG file kept byte for byte (gray, color or CMYK; its colour
    /// profile stays inside it).
    Jpeg {
        bytes: Vec<u8>,
        /// Size of the stored pixels (before the orientation is applied).
        width: u32,
        height: u32,
        /// 1 = gray, 3 = color, 4 = CMYK.
        components: u8,
        /// EXIF orientation, 1 (upright) to 8.
        orientation: u8,
    },
    /// Upright pixels as `look` says (rows end on a whole byte, 16-bit
    /// values high byte first), plus an optional see-through channel (8 bits,
    /// or 16 for a 16-bit picture; 0 = clear).
    Pixels {
        width: u32,
        height: u32,
        look: Look,
        data: Vec<u8>,
        alpha: Option<Vec<u8>>,
    },
    /// Upright pixels kept packed as the file brought them (`Packing`).
    Packed {
        width: u32,
        height: u32,
        look: Look,
        packing: Packing,
        bytes: Vec<u8>,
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
            (ImageData::Pixels { width: w1, height: h1, look: l1, data: d1, alpha: a1 }, ImageData::Pixels { width: w2, height: h2, look: l2, data: d2, alpha: a2 }) => {
                w1 == w2 && h1 == h2 && l1 == l2 && d1 == d2 && a1 == a2
            }
            (ImageData::Packed { width: w1, height: h1, look: l1, packing: p1, bytes: b1 }, ImageData::Packed { width: w2, height: h2, look: l2, packing: p2, bytes: b2 }) => {
                w1 == w2 && h1 == h2 && l1 == l2 && p1 == p2 && b1 == b2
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InFileForm {
    /// JPEG bytes as they are.
    Jpeg { components: u8, orientation: u8 },
    /// Pixels, Flate-compressed or not (`Span::packed`).
    Pixels { look: Look },
    /// Bytes kept packed as the file brought them (never unpacked here).
    Packed { look: Look, packing: Packing },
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
        self.read_at(span.offset, span.len)
    }

    /// The file's length.
    pub(crate) fn len(&self) -> std::io::Result<u64> {
        self.with_file(|f| Ok(f.metadata()?.len()))
    }

    pub(crate) fn read_at(&self, offset: u64, len: u64) -> std::io::Result<Vec<u8>> {
        let mut out = vec![0; len as usize];
        self.read_into(offset, &mut out)?;
        Ok(out)
    }

    /// Fills `out` with the bytes from `offset` on.
    pub(crate) fn read_into(&self, offset: u64, out: &mut [u8]) -> std::io::Result<()> {
        use std::io::{Read, Seek, SeekFrom};
        self.with_file(|f| {
            f.seek(SeekFrom::Start(offset))?;
            f.read_exact(out)
        })
    }

    fn with_file<T>(&self, mut action: impl FnMut(&mut std::fs::File) -> std::io::Result<T>) -> std::io::Result<T> {
        let mut guard = self.file.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(f) = guard.as_mut() {
            if let Ok(done) = action(f) {
                return Ok(done);
            }
        }
        // Open it again (a drive that was unplugged may be back).
        *guard = None;
        let mut f = std::fs::File::open(self.path())?;
        let done = action(&mut f)?;
        *guard = Some(f);
        Ok(done)
    }
}

/// `jpeg_info` of a JPEG in the file: its start is enough (else all of it).
pub(crate) fn jpeg_info_in_file(file: &OpenFile, span: Span) -> Option<JpegInfo> {
    const START: u64 = 64 * 1024;
    if span.len > START {
        let head = file.read_at(span.offset, START).ok()?;
        if let Some((info, true)) = jpeg_info_and_end(&head) {
            return Some(info);
        }
    }
    jpeg_info(&file.read(span).ok()?)
}

impl InFile {
    /// The picture in memory, read from the file and checked against its key
    /// (None when it cannot be read or is not the same picture).
    pub fn read(&self) -> Option<ImageData> {
        let main = self.file.read(self.main).ok()?;
        let data = match &self.form {
            InFileForm::Jpeg { components, orientation } => ImageData::Jpeg { bytes: main, width: self.width, height: self.height, components: *components, orientation: *orientation },
            InFileForm::Pixels { look } => {
                let data = unpack(main, self.main.packed, look.row_bytes(self.width) * self.height as usize)?;
                let alpha = match self.mask {
                    Some(span) => {
                        let size = Look { colors: Colors::Gray, bits: look.alpha_bits(), icc: None }.row_bytes(self.width) * self.height as usize;
                        Some(unpack(self.file.read(span).ok()?, span.packed, size)?)
                    }
                    None => None,
                };
                ImageData::Pixels { width: self.width, height: self.height, look: look.clone(), data, alpha }
            }
            InFileForm::Packed { look, packing } => ImageData::Packed { width: self.width, height: self.height, look: look.clone(), packing: *packing, bytes: main },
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

/// A picture's pixels for the screen: channels (1 gray, 3 RGB), 8 bits per
/// value, and the see-through channel (8 bits).
pub type StoredPixels<'a> = (u8, std::borrow::Cow<'a, [u8]>, Option<std::borrow::Cow<'a, [u8]>>);

/// A stored picture, shared (the document is copied for undo and saving).
pub type ImageBytes = Arc<ImageData>;

/// An imported picture, with the pixels per inch its file asks for (None:
/// not set, or one of the meaningless defaults 72 and 96).
pub struct Imported {
    pub data: ImageData,
    pub ppi: Option<f64>,
    /// The file as it came in, when the PDF version does not hold all of it
    /// (Step 15e-2: kept beside the picture, given back on copy).
    pub original: Option<OriginalData>,
    /// The usual ending of its kind of file ("jpg", "png", "tif", "webp", "gif").
    pub extension: &'static str,
    /// Photoshop layers (layered TIFF or .psd, Step 15f-2): placed as a
    /// group of layer pictures instead of the one picture.
    pub layers: Option<Arc<crate::layers::Layered>>,
}

/// A picture's original file, kept beside it (Step 15e-2): its name and its
/// bytes, in memory or (once saved) in the working file.
#[derive(Debug, Clone)]
pub struct Original {
    /// The file name it came with (or "Picture.<ending>").
    pub name: String,
    pub data: OriginalData,
}

#[derive(Debug, Clone)]
pub enum OriginalData {
    Memory(Arc<Vec<u8>>),
    /// In the working file: its embedded file's stream (`packed` = Flate),
    /// checked against `key` whenever it is read.
    InFile { key: String, span: Span, file: Arc<OpenFile> },
}

/// Two originals are the same when they have the same name and bytes.
impl PartialEq for Original {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name && self.key() == other.key()
    }
}

impl Eq for Original {}

/// A key for any bytes (a hash plus the length).
pub fn bytes_key(bytes: &[u8]) -> String {
    format!("{:016x}-o{}", fnv(0xcbf2_9ce4_8422_2325, bytes), bytes.len())
}

impl Original {
    pub fn new(name: String, bytes: Arc<Vec<u8>>) -> Original {
        Original { name, data: OriginalData::Memory(bytes) }
    }

    /// A key covering every byte (to check it came back exactly).
    pub fn key(&self) -> String {
        match &self.data {
            OriginalData::Memory(b) => bytes_key(b),
            OriginalData::InFile { key, .. } => key.clone(),
        }
    }

    /// Its bytes (read from the file and checked; None when they cannot be read).
    pub fn bytes(&self) -> Option<Arc<Vec<u8>>> {
        match &self.data {
            OriginalData::Memory(b) => Some(b.clone()),
            OriginalData::InFile { key, span, file } => {
                let raw = file.read(*span).ok()?;
                let bytes = if span.packed {
                    let stream = lopdf::Stream::new(lopdf::dictionary! { "Filter" => "FlateDecode" }, raw);
                    stream.decompressed_content().ok()?
                } else {
                    raw
                };
                (bytes_key(&bytes) == *key).then(|| Arc::new(bytes))
            }
        }
    }

    /// The same original as kept in `file` at `span`.
    pub fn in_file(&self, file: &Arc<OpenFile>, span: Span) -> Original {
        Original { name: self.name.clone(), data: OriginalData::InFile { key: self.key(), span, file: file.clone() } }
    }

    pub fn is_in_file(&self) -> bool {
        matches!(self.data, OriginalData::InFile { .. })
    }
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

/// A look's part of a key (colours, bits, palette, profile).
fn look_hash(mut h: u64, look: &Look) -> u64 {
    h = fnv(h, format!(" {} {}", look.colors.name(), look.bits).as_bytes());
    if let Colors::Indexed(p) = &look.colors {
        h = fnv(h, b"palette");
        h = fnv(h, p);
    }
    if let Some(icc) = &look.icc {
        h = fnv(h, b"icc");
        h = fnv(h, icc);
    }
    h
}

impl ImageData {
    /// About how many bytes it takes in the working file.
    pub fn size_in_file(&self) -> u64 {
        match self {
            ImageData::InFile(f) => f.main.len + f.mask.map_or(0, |m| m.len),
            ImageData::Jpeg { bytes, .. } | ImageData::Packed { bytes, .. } => bytes.len() as u64,
            ImageData::Pixels { data, alpha, .. } => (data.len() + alpha.as_ref().map_or(0, Vec::len)) as u64,
        }
    }

    /// The picture's key: a hash of what is stored plus its length (like
    /// fonts), so the same picture placed twice is stored once, and a file
    /// read back is checked against it.
    pub fn key(&self) -> String {
        let start = 0xcbf2_9ce4_8422_2325_u64;
        match self {
            ImageData::InFile(f) => f.key.clone(),
            ImageData::Jpeg { bytes, .. } => format!("{:016x}-{}", fnv(start, bytes), bytes.len()),
            ImageData::Pixels { width, height, look, data, alpha } => {
                // (8-bit gray and RGB without a profile keep the keys they
                // had before Step 15e, so older files still match.)
                let mut h = if look.is_plain() {
                    fnv(start, format!("pixels {width}x{height}x{}", look.colors.channels()).as_bytes())
                } else {
                    look_hash(fnv(start, format!("pixels {width}x{height}").as_bytes()), look)
                };
                h = fnv(h, data);
                if let Some(a) = alpha {
                    h = fnv(h, b"alpha");
                    h = fnv(h, a);
                }
                format!("{h:016x}-p{}", data.len() + alpha.as_ref().map_or(0, |a| a.len()))
            }
            ImageData::Packed { width, height, look, packing, bytes } => {
                let mut h = look_hash(fnv(start, format!("packed {packing:?} {width}x{height}").as_bytes()), look);
                h = fnv(h, bytes);
                format!("{h:016x}-k{}", bytes.len())
            }
        }
    }

    /// Size of the stored pixels.
    pub fn raw_size(&self) -> (u32, u32) {
        match self {
            ImageData::Jpeg { width, height, .. } | ImageData::Pixels { width, height, .. } | ImageData::Packed { width, height, .. } => (*width, *height),
            ImageData::InFile(f) => (f.width, f.height),
        }
    }

    pub fn orientation(&self) -> u8 {
        match self {
            ImageData::Jpeg { orientation, .. } => *orientation,
            ImageData::Pixels { .. } | ImageData::Packed { .. } => 1,
            ImageData::InFile(f) => match f.form {
                InFileForm::Jpeg { orientation, .. } => orientation,
                _ => 1,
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
    /// safely there (None when the spans do not fit).
    pub fn in_file(&self, file: &Arc<OpenFile>, main: Span, mask: Option<Span>) -> Option<ImageData> {
        let (width, height) = self.raw_size();
        let form = match self {
            ImageData::Jpeg { components, orientation, .. } => InFileForm::Jpeg { components: *components, orientation: *orientation },
            ImageData::Pixels { look, alpha, .. } => {
                if alpha.is_some() != mask.is_some() {
                    return None;
                }
                InFileForm::Pixels { look: look.clone() }
            }
            ImageData::Packed { look, packing, .. } => InFileForm::Packed { look: look.clone(), packing: *packing },
            ImageData::InFile(f) => {
                if f.mask.is_some() != mask.is_some() {
                    return None;
                }
                f.form.clone()
            }
        };
        Some(ImageData::InFile(InFile { key: self.key(), width, height, form, main, mask, file: file.clone() }))
    }

    /// The picture's pixels for the screen (not turned upright): channels
    /// (1 gray or 3 RGB), 8 bits per value, and the see-through channel.
    /// 8-bit gray and RGB are lent as they are; everything else (16 bits,
    /// CMYK, palettes, packed forms, JPEG) is worked out. None for a picture
    /// in the file (read it with `in_memory`) or one that cannot be read.
    pub fn pixels(&self) -> Option<StoredPixels<'_>> {
        use std::borrow::Cow;
        match self {
            ImageData::Pixels { look, data, alpha, .. } if look.bits == 8 && matches!(look.colors, Colors::Gray | Colors::Rgb) => {
                Some((look.colors.channels(), Cow::Borrowed(data.as_slice()), alpha.as_deref().map(Cow::Borrowed)))
            }
            ImageData::InFile(_) => None,
            _ => {
                let (channels, data, alpha) = self.screen_pixels()?;
                Some((channels, Cow::Owned(data), alpha.map(Cow::Owned)))
            }
        }
    }

    /// 8-bit gray or RGB pixels (and 8-bit see-through) of any stored form.
    fn screen_pixels(&self) -> Option<(u8, Vec<u8>, Option<Vec<u8>>)> {
        let (width, height) = self.raw_size();
        match self {
            ImageData::InFile(f) => f.read()?.screen_pixels(),
            ImageData::Jpeg { bytes, .. } => {
                let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Jpeg).ok()?;
                if img.width() != width || img.height() != height {
                    return None;
                }
                if img.color().channel_count() == 1 {
                    Some((1, img.to_luma8().into_raw(), None))
                } else {
                    Some((3, img.to_rgb8().into_raw(), None))
                }
            }
            ImageData::Pixels { look, data, alpha, .. } => {
                let (channels, out) = to_screen(look, width, height, data)?;
                let alpha = match alpha {
                    Some(a) => Some(to_screen(&Look { colors: Colors::Gray, bits: look.alpha_bits(), icc: None }, width, height, a)?.1),
                    None => None,
                };
                Some((channels, out, alpha))
            }
            ImageData::Packed { look, packing: Packing::Png, bytes, .. } => {
                let file = png_file(width, height, look, bytes);
                let img = image::load_from_memory_with_format(&file, image::ImageFormat::Png).ok()?;
                if img.width() != width || img.height() != height {
                    return None;
                }
                if matches!(look.colors, Colors::Gray) {
                    Some((1, img.to_luma8().into_raw(), None))
                } else {
                    Some((3, img.to_rgb8().into_raw(), None))
                }
            }
            ImageData::Packed { packing: Packing::Fax { black_is_1 }, bytes, .. } => {
                let (w, h) = (u16::try_from(width).ok()?, u16::try_from(height).ok()?);
                let mut out = Vec::with_capacity(width as usize * height as usize);
                fax::decoder::decode_g4(bytes.iter().copied(), w, Some(h), |line| {
                    out.extend(fax::decoder::pels(line, w).map(|c| {
                        // The code's black runs are dark unless the TIFF said
                        // BlackIsZero (then its white runs are).
                        let black = matches!(c, fax::Color::Black);
                        if black != *black_is_1 { 0 } else { 255 }
                    }));
                })?;
                out.resize(width as usize * height as usize, if *black_is_1 { 0 } else { 255 });
                Some((1, out, None))
            }
        }
    }

    /// Kept in the file, not in memory?
    pub fn is_in_file(&self) -> bool {
        matches!(self, ImageData::InFile(_))
    }

    /// The stored pixels (not turned upright) as RGBA, 8 bits, straight
    /// (not premultiplied). None when the picture cannot be read.
    pub fn rgba(&self) -> Option<(u32, u32, Vec<u8>)> {
        let (width, height) = self.raw_size();
        let (channels, data, alpha) = self.screen_pixels()?;
        let n = width as usize * height as usize;
        let mut out = Vec::with_capacity(n * 4);
        for i in 0..n {
            let a = alpha.as_ref().map_or(255, |a| a[i]);
            if channels == 1 {
                let g = data[i];
                out.extend_from_slice(&[g, g, g, a]);
            } else {
                out.extend_from_slice(&[data[i * 3], data[i * 3 + 1], data[i * 3 + 2], a]);
            }
        }
        Some((width, height, out))
    }
}

/// Pixels as `look` says, as 8-bit gray (1) or RGB (3) for the screen
/// (16 bits: the high byte; CMYK: a plain conversion; palettes looked up;
/// fewer than 8 bits: spread over 0..255). Colour profiles are not applied
/// on screen yet (the colour step).
pub(crate) fn to_screen(look: &Look, width: u32, height: u32, data: &[u8]) -> Option<(u8, Vec<u8>)> {
    let row = look.row_bytes(width);
    if data.len() < row * height as usize {
        return None;
    }
    let bits = look.bits as usize;
    let max = ((1u32 << bits.min(16)) - 1).max(1);
    // Value `k` of a row (0-based over all values of the row).
    let value = |r: &[u8], k: usize| -> u32 {
        match bits {
            16 => u16::from_be_bytes([r[k * 2], r[k * 2 + 1]]) as u32,
            8 => r[k] as u32,
            _ => {
                let bit = k * bits;
                let byte = r[bit / 8] as u32;
                (byte >> (8 - bits - bit % 8)) & ((1 << bits) - 1)
            }
        }
    };
    let to8 = |v: u32| ((v * 255 + max / 2) / max) as u8;
    let out_channels: u8 = match look.colors {
        Colors::Gray => 1,
        _ => 3,
    };
    let mut out = Vec::with_capacity(width as usize * height as usize * out_channels as usize);
    for y in 0..height as usize {
        let r = &data[y * row..(y + 1) * row];
        for x in 0..width as usize {
            match &look.colors {
                Colors::Gray => out.push(to8(value(r, x))),
                Colors::Rgb => {
                    for c in 0..3 {
                        out.push(to8(value(r, x * 3 + c)));
                    }
                }
                Colors::Cmyk => {
                    let v: Vec<u32> = (0..4).map(|c| to8(value(r, x * 4 + c)) as u32).collect();
                    for c in 0..3 {
                        out.push(((255 - v[c]) * (255 - v[3]) / 255) as u8);
                    }
                }
                Colors::Indexed(palette) => {
                    let i = value(r, x) as usize * 3;
                    out.extend_from_slice(palette.get(i..i + 3).unwrap_or(&[0, 0, 0]));
                }
            }
        }
    }
    Some((out_channels, out))
}

/// A PNG file around a PNG's own packed data (for reading it on screen and
/// for copying it out).
pub fn png_file(width: u32, height: u32, look: &Look, idat: &[u8]) -> Vec<u8> {
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8; 4], data: &[u8]| {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut crc_data = kind.to_vec();
        crc_data.extend_from_slice(data);
        out.extend_from_slice(&crc_data);
        out.extend_from_slice(&crc32(&crc_data).to_be_bytes());
    };
    let kind = match look.colors {
        Colors::Gray => 0,
        Colors::Rgb => 2,
        Colors::Indexed(_) => 3,
        Colors::Cmyk => 2,
    };
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[look.bits, kind, 0, 0, 0]);
    chunk(b"IHDR", &ihdr);
    if let Colors::Indexed(p) = &look.colors {
        chunk(b"PLTE", p);
    }
    chunk(b"IDAT", idat);
    chunk(b"IEND", &[]);
    out
}

/// The CRC that PNG chunks carry.
pub(crate) fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { 0xEDB8_8320 ^ (crc >> 1) } else { crc >> 1 };
        }
    }
    !crc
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
/// Nothing a PDF can hold is lost (Step 15e-1): a JPEG is kept byte for byte
/// (gray, color or CMYK, its colour profile inside); a PNG without
/// see-through parts keeps its own packed data; a TIFF keeps 16 bits, CMYK,
/// its colour profile, and fax data as it is; other pictures become lossless
/// pixels (16 bits kept).
pub fn import(bytes: &[u8]) -> Result<Imported, String> {
    if bytes.starts_with(b"8BPS") {
        let (data, ppi) = crate::layers::psd_picture(bytes).ok_or_else(|| "this Photoshop file cannot be read".to_string())?;
        let layers = crate::layers::read(bytes).map(Arc::new);
        // A .psd always keeps its original: the PDF holds only its pixels.
        return Ok(Imported { data, ppi: meaningful(ppi), original: Some(OriginalData::Memory(Arc::new(bytes.to_vec()))), extension: "psd", layers });
    }
    let mut imported = import_flat(bytes)?;
    if imported.extension == "tif" && imported.original.is_some() {
        imported.layers = crate::layers::read(bytes).map(Arc::new);
    }
    Ok(imported)
}

fn import_flat(bytes: &[u8]) -> Result<Imported, String> {
    // (The image library does not know BigTIFF's signature.)
    let format = match tiff_directories(bytes) {
        Some(_) => image::ImageFormat::Tiff,
        None => image::guess_format(bytes).map_err(|_| "this is not a picture file DesignApp can read".to_string())?,
    };
    if format == image::ImageFormat::Jpeg {
        let info = jpeg_info(bytes).ok_or_else(|| "this JPEG file is damaged".to_string())?;
        if matches!(info.components, 1 | 3 | 4) && info.width > 0 && info.height > 0 {
            let data = ImageData::Jpeg {
                bytes: bytes.to_vec(),
                width: info.width,
                height: info.height,
                components: info.components,
                orientation: info.orientation,
            };
            // Reading all its pixels would take long for big photos (0.75 s
            // for 58 megapixels); the screen reads it in the background.
            return Ok(Imported { data, ppi: meaningful(info.ppi), original: None, extension: "jpg", layers: None });
        }
    }
    let ppi = match format {
        image::ImageFormat::Png => png_ppi(bytes),
        image::ImageFormat::Tiff => tiff_fields(bytes).and_then(|t| t.ppi()),
        image::ImageFormat::Jpeg => jpeg_info(bytes).and_then(|i| i.ppi),
        _ => None,
    };
    let kept = match format {
        image::ImageFormat::Png => png_as_it_is(bytes),
        image::ImageFormat::Tiff => tiff_as_it_is(bytes),
        _ => None,
    };
    let extension = match format {
        image::ImageFormat::Jpeg => "jpg",
        image::ImageFormat::Tiff => "tif",
        f => f.extensions_str().first().copied().unwrap_or("bin"),
    };
    // The original file is kept beside the picture only when the PDF version
    // loses something (owner, 4 Dec): moving WebPs and GIFs (only their
    // first frame is shown), TIFFs with several pages or Photoshop layers,
    // or TIFFs not held as they are (floats, extra channels, JPEG or
    // several-strip fax inside ...). JPEG and PNG never. A still WebP or GIF
    // is held as its exact pixels (owner, 5 Dec: no attachment): nothing is
    // lost, a lossy WebP is only copied out bigger (as a lossless WebP).
    let needs_original = match format {
        image::ImageFormat::WebP => webp_moves(bytes),
        image::ImageFormat::Gif => gif_moves(bytes),
        image::ImageFormat::Tiff => kept.is_none() || tiff_has_more(bytes),
        _ => false,
    };
    let original = needs_original.then(|| OriginalData::Memory(Arc::new(bytes.to_vec())));
    if let Some(data) = kept {
        return Ok(Imported { data, ppi: meaningful(ppi), original, extension, layers: None });
    }
    use image::ImageDecoder;
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
    // As big as memory allows (the library's own limit is 512 MB). A number
    // rather than none: then too little memory is a message, not a crash.
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(isize::MAX as u64);
    reader.limits(limits);
    let mut decoder = reader
        .into_decoder()
        .map_err(|e| format!("the picture cannot be read: {e}"))?;
    let icc = decoder.icc_profile().ok().flatten().map(Arc::new);
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = image::DynamicImage::from_decoder(decoder).map_err(|e| format!("the picture cannot be read: {e}"))?;
    img.apply_orientation(orientation);
    Ok(Imported { data: pixels_of(&img, icc), ppi: meaningful(ppi), original, extension, layers: None })
}

/// Is this a picture file DesignApp can read (by its first bytes)?
pub fn is_picture(bytes: &[u8]) -> bool {
    tiff_directories(bytes).is_some()
        || bytes.starts_with(b"8BPS")
        || image::guess_format(bytes).is_ok_and(|f| {
            use image::ImageFormat as F;
            matches!(f, F::Jpeg | F::Png | F::WebP | F::Tiff | F::Gif)
        })
}

/// How many pages (pictures) a TIFF file holds; 1 for anything else.
pub fn page_count(bytes: &[u8]) -> usize {
    tiff_directories(bytes).map_or(1, |d| d.offsets.len().max(1))
}

/// Where a TIFF's page directories are, and how to read them.
struct TiffDirectories {
    big_endian: bool,
    /// BigTIFF: 8-byte offsets and counts, 20-byte entries.
    big_tiff: bool,
    offsets: Vec<usize>,
}

fn tiff_directories(d: &[u8]) -> Option<TiffDirectories> {
    let big_endian = match d.get(0..2)? {
        b"II" => false,
        b"MM" => true,
        _ => return None,
    };
    let num = |at: usize, len: usize| -> Option<u64> {
        let b = d.get(at..at + len)?;
        let mut v = 0u64;
        for k in 0..len {
            let byte = if big_endian { b[k] } else { b[len - 1 - k] };
            v = (v << 8) | byte as u64;
        }
        Some(v)
    };
    let big_tiff = match num(2, 2)? {
        42 => false,
        43 => true,
        _ => return None,
    };
    let (mut at, count_len, entry_len, offset_len) = if big_tiff { (num(8, 8)?, 8, 20, 8) } else { (num(4, 4)?, 2, 12, 4) };
    let mut offsets = Vec::new();
    // A damaged file could point back at an earlier page: stop there.
    while at != 0 && !offsets.contains(&(at as usize)) && offsets.len() < 100_000 {
        let ifd = at as usize;
        let count = num(ifd, count_len)? as usize;
        offsets.push(ifd);
        at = num(ifd + count_len + count * entry_len, offset_len).unwrap_or(0);
    }
    Some(TiffDirectories { big_endian, big_tiff, offsets })
}

/// Page `page` (counted from 0) of a TIFF file as a TIFF file of its own:
/// the same bytes with the header pointing at that page's directory and
/// that directory ending the list (so every reader sees just that page; the
/// other pages' data stays inside, unused). None when there is no such page.
pub fn tiff_page(bytes: &[u8], page: usize) -> Option<Vec<u8>> {
    let dirs = tiff_directories(bytes)?;
    let ifd = *dirs.offsets.get(page)?;
    let put = |out: &mut Vec<u8>, at: usize, len: usize, v: u64| {
        for k in 0..len {
            let shift = 8 * if dirs.big_endian { len - 1 - k } else { k };
            out[at + k] = (v >> shift) as u8;
        }
    };
    let mut out = bytes.to_vec();
    let (count_len, entry_len, offset_len, first_at) = if dirs.big_tiff { (8, 20, 8, 8) } else { (2, 12, 4, 4) };
    let count = {
        let b = out.get(ifd..ifd + count_len)?;
        let mut v = 0usize;
        for k in 0..count_len {
            v = (v << 8) | if dirs.big_endian { b[k] } else { b[count_len - 1 - k] } as usize;
        }
        v
    };
    let next_at = ifd + count_len + count * entry_len;
    out.get(next_at..next_at + offset_len)?;
    put(&mut out, first_at, offset_len, ifd as u64);
    put(&mut out, next_at, offset_len, 0);
    Some(out)
}

/// `import` of one page of a file (TIFF pages: `tiff_page`; any other file
/// has only page 0).
pub fn import_page(bytes: &[u8], page: usize) -> Result<Imported, String> {
    if page_count(bytes) <= 1 {
        return import(bytes);
    }
    let one = tiff_page(bytes, page).ok_or_else(|| "this page cannot be read".to_string())?;
    import(&one)
}

/// Is this WebP a moving picture (the "animation" flag of its VP8X part)?
fn webp_moves(d: &[u8]) -> bool {
    d.len() >= 21 && &d[0..4] == b"RIFF" && &d[8..12] == b"WEBP" && &d[12..16] == b"VP8X" && d[20] & 0x02 != 0
}

/// Does this GIF hold more than one frame?
fn gif_moves(d: &[u8]) -> bool {
    use image::AnimationDecoder;
    image::codecs::gif::GifDecoder::new(Cursor::new(d)).map_or(true, |g| g.into_frames().take(2).count() > 1)
}

/// Does a TIFF hold more than its first picture: more pages, or Photoshop's
/// layers (tag 37724) and resources (tag 34377)?
fn tiff_has_more(d: &[u8]) -> bool {
    use tiff::tags::Tag;
    let Ok(mut dec) = tiff::decoder::Decoder::new(Cursor::new(d)) else { return true };
    let layers = [37724u16, 34377].iter().any(|t| dec.find_tag(Tag::Unknown(*t)).ok().flatten().is_some());
    layers || dec.more_images()
}

/// `pixels_of` for the picture-file maker.
pub(crate) fn pixels_of_pub(img: &image::DynamicImage, icc: Option<Arc<Vec<u8>>>) -> ImageData {
    pixels_of(img, icc)
}

/// Upright pixels: gray stays gray, 16 bits stay 16 bits (32-bit floats
/// become 16 bits), the see-through channel only when some pixel is not
/// solid; the file's colour profile is kept.
fn pixels_of(img: &image::DynamicImage, icc: Option<Arc<Vec<u8>>>) -> ImageData {
    use image::ColorType as C;
    let (width, height) = (img.width(), img.height());
    let gray = matches!(img.color(), C::L8 | C::L16 | C::La8 | C::La16);
    let deep = matches!(img.color(), C::L16 | C::La16 | C::Rgb16 | C::Rgba16 | C::Rgb32F | C::Rgba32F);
    let colors = if gray { Colors::Gray } else { Colors::Rgb };
    if deep {
        let rgba = img.to_rgba16().into_raw();
        let pixels = rgba.as_chunks::<4>().0;
        let solid = pixels.iter().all(|p| p[3] == u16::MAX);
        let alpha = (!solid).then(|| pixels.iter().flat_map(|p| p[3].to_be_bytes()).collect());
        let data: Vec<u8> = if gray {
            pixels.iter().flat_map(|p| p[0].to_be_bytes()).collect()
        } else {
            pixels.iter().flat_map(|p| [p[0], p[1], p[2]].into_iter().flat_map(u16::to_be_bytes)).collect()
        };
        return ImageData::Pixels { width, height, look: Look { colors, bits: 16, icc }, data, alpha };
    }
    let rgba = img.to_rgba8().into_raw();
    let pixels = rgba.as_chunks::<4>().0;
    let alpha: Vec<u8> = pixels.iter().map(|p| p[3]).collect();
    let alpha = alpha.iter().any(|a| *a != 255).then_some(alpha);
    let data: Vec<u8> = if gray {
        pixels.iter().map(|p| p[0]).collect()
    } else {
        pixels.iter().flat_map(|p| [p[0], p[1], p[2]]).collect()
    };
    ImageData::Pixels { width, height, look: Look { colors, bits: 8, icc }, data, alpha }
}

/// A PNG kept as it is: its own packed data with its colours, bits, palette
/// and colour profile. Only for pictures a PDF draws straight from that data:
/// gray, RGB or palette, not interlaced, nothing see-through (a PDF keeps
/// see-through parts apart), no turn noted (else None: read as pixels).
fn png_as_it_is(d: &[u8]) -> Option<ImageData> {
    if !d.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let mut i = 8;
    let (mut width, mut height, mut bits, mut kind) = (0u32, 0u32, 0u8, 255u8);
    let mut palette = None;
    let mut icc = None;
    let mut idat = Vec::new();
    while i + 8 <= d.len() {
        let len = u32::from_be_bytes(d[i..i + 4].try_into().ok()?) as usize;
        let name = &d[i + 4..i + 8];
        let body = d.get(i + 8..i + 8 + len)?;
        match name {
            b"IHDR" => {
                width = u32::from_be_bytes(body.get(0..4)?.try_into().ok()?);
                height = u32::from_be_bytes(body.get(4..8)?.try_into().ok()?);
                bits = *body.get(8)?;
                kind = *body.get(9)?;
                if body.get(10..13)? != [0, 0, 0] {
                    return None; // interlaced (or an unknown method)
                }
            }
            b"PLTE" => palette = Some(body.to_vec()),
            b"tRNS" | b"eXIf" | b"acTL" => return None,
            b"iCCP" => {
                // A name, a zero, the method (0 = zlib), then the packed profile.
                let at = body.iter().position(|b| *b == 0)?;
                let packed = body.get(at + 2..)?.to_vec();
                let stream = lopdf::Stream::new(lopdf::dictionary! { "Filter" => "FlateDecode" }, packed);
                icc = Some(Arc::new(stream.decompressed_content_with_limit(64 << 20).ok()?));
            }
            b"IDAT" => idat.extend_from_slice(body),
            b"IEND" => break,
            _ => {}
        }
        i += 12 + len;
    }
    let colors = match kind {
        0 => Colors::Gray,
        2 => Colors::Rgb,
        3 => Colors::Indexed(palette?),
        _ => return None,
    };
    if width == 0 || height == 0 || idat.is_empty() || !matches!(bits, 1 | 2 | 4 | 8 | 16) {
        return None;
    }
    Some(ImageData::Packed { width, height, look: Look { colors, bits, icc }, packing: Packing::Png, bytes: idat })
}

/// A TIFF kept as it is where a PDF can hold it: gray, RGB or CMYK at 8 or
/// 16 bits (no extra channels, upright), with its colour profile, and
/// black-and-white fax data (Group 4, one strip) as it is. Else None (read
/// as pixels).
fn tiff_as_it_is(d: &[u8]) -> Option<ImageData> {
    match palette_as_gray(d) {
        Some(gray) => tiff_as_it_is_inner(&gray, true),
        None => tiff_as_it_is_inner(d, false),
    }
}

/// A copy of a TIFF whose first picture says Photometric = 1 (gray) instead
/// of 3 (palette), so the TIFF reader (which cannot read palettes) gives the
/// colour numbers as gray values. None when it is not a palette TIFF.
fn palette_as_gray(d: &[u8]) -> Option<Vec<u8>> {
    let big = match d.get(0..2)? {
        b"II" => false,
        b"MM" => true,
        _ => return None,
    };
    let u16_at = |i: usize| d.get(i..i + 2).map(|b| if big { u16::from_be_bytes([b[0], b[1]]) } else { u16::from_le_bytes([b[0], b[1]]) });
    let u32_at = |i: usize| d.get(i..i + 4).map(|b| if big { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) } else { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) });
    if u16_at(2)? != 42 {
        return None; // BigTIFF and others: not handled
    }
    let ifd = u32_at(4)? as usize;
    let count = u16_at(ifd)? as usize;
    for k in 0..count {
        let e = ifd + 2 + k * 12;
        if u16_at(e)? == 262 && u16_at(e + 2)? == 3 && u16_at(e + 8)? == 3 {
            let mut copy = d.to_vec();
            let one: [u8; 2] = if big { 1u16.to_be_bytes() } else { 1u16.to_le_bytes() };
            copy[e + 8..e + 10].copy_from_slice(&one);
            return Some(copy);
        }
    }
    None
}

/// `palette`: `d` is a palette TIFF marked as gray (`palette_as_gray`).
fn tiff_as_it_is_inner(d: &[u8], palette: bool) -> Option<ImageData> {
    use tiff::decoder::{Decoder, DecodingResult};
    use tiff::tags::Tag;
    use tiff::ColorType as T;
    let mut dec = Decoder::new(Cursor::new(d)).ok()?;
    let (width, height) = dec.dimensions().ok()?;
    let tag = |dec: &mut Decoder<_>, t: Tag| dec.find_tag(t).ok().flatten();
    let number = |dec: &mut Decoder<_>, t: Tag| tag(dec, t).and_then(|v| v.into_u32().ok());
    // One extra channel is fine when it is plain (unassociated) see-through:
    // the PDF keeps it apart as it is. Pre-multiplied see-through only when
    // every pixel is solid (then nothing is multiplied); other extras: no.
    let extras = tag(&mut dec, Tag::ExtraSamples).and_then(|v| v.into_u16_vec().ok());
    let (see_through, premultiplied) = match extras.as_deref() {
        None => (false, false),
        Some([2]) => (true, false),
        Some([1]) => (true, true),
        Some(_) => return None,
    };
    if number(&mut dec, Tag::Orientation).is_some_and(|o| o != 1) || number(&mut dec, Tag::PlanarConfiguration).is_some_and(|p| p != 1) {
        return None;
    }
    let icc = tag(&mut dec, Tag::IccProfile).and_then(|v| v.into_u8_vec().ok()).map(Arc::new);
    let mut photometric = number(&mut dec, Tag::PhotometricInterpretation)?;
    let compression = number(&mut dec, Tag::Compression).unwrap_or(1);
    let mut color = dec.colortype().ok()?;
    if palette {
        let T::Gray(b) = color else { return None };
        (photometric, color) = (3, T::Palette(b));
    }
    // Fax (Group 4) in one strip: its data exactly as it is.
    if compression == 4 && color == T::Gray(1) {
        let offsets = tag(&mut dec, Tag::StripOffsets).and_then(|v| v.into_u64_vec().ok())?;
        let counts = tag(&mut dec, Tag::StripByteCounts).and_then(|v| v.into_u64_vec().ok())?;
        if offsets.len() != 1 || counts.len() != 1 {
            return None;
        }
        let bytes = d.get(offsets[0] as usize..(offsets[0] + counts[0]) as usize)?.to_vec();
        let look = Look { colors: Colors::Gray, bits: 1, icc: None };
        return Some(ImageData::Packed { width, height, look, packing: Packing::Fax { black_is_1: photometric == 1 }, bytes });
    }
    // Gray at 1-16 bits (WhiteIsZero read as BlackIsZero: the same
    // picture), RGB, CMYK (separated), palettes whose
    // 16-bit colours are exact 8-bit ones.
    let (colors, bits) = match (color, photometric) {
        (T::Gray(b @ (1 | 2 | 4 | 8 | 16)), 0 | 1) if !see_through => (Colors::Gray, b),
        (T::GrayA(b @ (8 | 16)), 1) if see_through => (Colors::Gray, b),
        (T::RGBA(b @ (8 | 16)), 2) if see_through => (Colors::Rgb, b),
        (T::RGB(b @ (8 | 16)), 2) if !see_through => (Colors::Rgb, b),
        (T::CMYK(b @ (8 | 16)), 5) if !see_through => (Colors::Cmyk, b),
        (T::Palette(b @ (1 | 2 | 4 | 8)), 3) if !see_through => {
            let map = tag(&mut dec, Tag::ColorMap).and_then(|v| v.into_u16_vec().ok())?;
            let n = 1usize << b;
            // Exact 8-bit colours are stored as v * 257 or v * 256.
            if map.len() != 3 * n || map.iter().any(|v| v & 0xff != 0 && v & 0xff != v >> 8) {
                return None;
            }
            // TIFF lists all reds, then greens, then blues; PDF wants RGB triples.
            let palette = (0..n).flat_map(|i| [map[i], map[n + i], map[2 * n + i]].map(|v| (v >> 8) as u8)).collect();
            (Colors::Indexed(palette), b)
        }
        _ => return None,
    };

    // (The reader turns WhiteIsZero into BlackIsZero itself.)
    let data = match dec.read_image().ok()? {
        DecodingResult::U8(v) if bits <= 8 => v,
        DecodingResult::U16(v) if bits == 16 => v.iter().flat_map(|x| x.to_be_bytes()).collect(),
        _ => return None,
    };

    let look = Look { colors, bits, icc };
    if see_through {
        // Colour samples and the see-through sample side by side: apart.
        let size = bits as usize / 8;
        let color = look.colors.channels() as usize * size;
        let n = width as usize * height as usize;
        if data.len() != n * (color + size) {
            return None;
        }
        let (mut c, mut a) = (Vec::with_capacity(n * color), Vec::with_capacity(n * size));
        for p in data.chunks_exact(color + size) {
            c.extend_from_slice(&p[..color]);
            a.extend_from_slice(&p[color..]);
        }
        // Fully solid: no see-through channel at all.
        let solid = a.iter().all(|v| *v == 255);
        if premultiplied && !solid {
            return None;
        }
        let alpha = (!solid).then_some(a);
        return Some(ImageData::Pixels { width, height, look, data: c, alpha });
    }
    (data.len() == look.row_bytes(width) * height as usize).then_some(ImageData::Pixels { width, height, look, data, alpha: None })
}

/// What a JPEG's markers say.
#[derive(Debug, Default)]
pub struct JpegInfo {
    pub width: u32,
    pub height: u32,
    pub components: u8,
    pub orientation: u8,
    pub ppi: Option<f64>,
    /// Its colour profile (from its ICC_PROFILE pieces), if it has one.
    pub icc: Option<Vec<u8>>,
    /// Written by Adobe software (an Adobe marker): its CMYK values are
    /// stored the other way round (Photoshop's habit).
    pub adobe: bool,
}

/// Walks a JPEG's markers up to the image data: size and color channels
/// (SOF), pixels per inch (JFIF, or EXIF), orientation (EXIF).
pub fn jpeg_info(bytes: &[u8]) -> Option<JpegInfo> {
    jpeg_info_and_end(bytes).map(|(info, _)| info)
}

/// `jpeg_info`, and whether the picture data was reached (so nothing after
/// these bytes can matter).
fn jpeg_info_and_end(bytes: &[u8]) -> Option<(JpegInfo, bool)> {
    let mut reached = false;
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut info = JpegInfo { orientation: 1, ..Default::default() };
    let mut jfif_ppi = None;
    let mut exif_ppi = None;
    let mut icc_parts: Vec<(u8, Vec<u8>)> = Vec::new();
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
            0xE2 if seg.starts_with(b"ICC_PROFILE\0") && seg.len() > 14 => icc_parts.push((seg[12], seg[14..].to_vec())),
            0xEE if seg.starts_with(b"Adobe") => info.adobe = true,
            0xC0..=0xCF if marker != 0xC4 && marker != 0xC8 && marker != 0xCC && seg.len() >= 6 => {
                info.height = u16::from_be_bytes([seg[1], seg[2]]) as u32;
                info.width = u16::from_be_bytes([seg[3], seg[4]]) as u32;
                info.components = seg[5];
            }
            0xDA => {
                reached = true;
                break;
            }
            _ => {}
        }
        i += 2 + len;
    }
    info.ppi = jfif_ppi.or(exif_ppi);
    if !icc_parts.is_empty() {
        icc_parts.sort_by_key(|p| p.0);
        info.icc = Some(icc_parts.into_iter().flat_map(|p| p.1).collect());
    }
    (info.components > 0).then_some((info, reached))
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

    /// Remembers where an imported picture came from (Step 15e-2): the kind
    /// of file, and its original file when it has one (`Imported::original`),
    /// under its file name or "Picture.<ending>". Call before the picture data
    /// is handed on.
    pub fn remember_import(&mut self, imported: &Imported, name: Option<&str>) {
        let key = imported.data.key();
        self.picture_kinds.entry(key.clone()).or_insert_with(|| imported.extension.to_string());
        let Some(data) = &imported.original else { return };
        let name = name.filter(|n| !n.trim().is_empty()).map(str::to_string).unwrap_or_else(|| format!("Picture.{}", imported.extension));
        self.originals.entry(key).or_insert_with(|| Arc::new(Original { name, data: data.clone() }));
    }
}

/// The images the document's shapes use (keys), in a stable order.
pub fn used_images(doc: &crate::model::Document) -> Vec<String> {
    fn walk<'a>(objects: &'a [crate::model::Object], seen: &mut std::collections::HashSet<&'a str>, out: &mut Vec<String>) {
        for o in objects {
            if let Some(fill) = crate::model::style_of(&o.kind).and_then(|s| s.image.as_ref()) {
                if seen.insert(&fill.image) {
                    out.push(fill.image.clone());
                }
            }
            walk(o.children(), seen, out);
        }
    }
    let (mut seen, mut out) = (std::collections::HashSet::new(), Vec::new());
    for list in doc.every_list() {
        walk(list, &mut seen, &mut out);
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
        let ImageData::Pixels { width, height, look, data, alpha } = &imported.data else { panic!() };
        assert_eq!((*width, *height, look.colors.channels(), look.bits), (3, 2, 3, 8));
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
        let mut f = ImageFill { image: String::new(), mode: ImageMode::Fill, crop: None, tile_width: None, clear: None };
        // A 200 x 100 picture in a 100 x 100 box.
        assert_eq!(placement(&f, (200, 100), [0.0, 0.0, 100.0, 100.0]), [-50.0, 0.0, 150.0, 100.0]);
        f.mode = ImageMode::Fit;
        assert_eq!(placement(&f, (200, 100), [0.0, 0.0, 100.0, 100.0]), [0.0, 25.0, 100.0, 75.0]);
    }

    #[test]
    fn a_hand_placed_picture_is_never_stretched() {
        // Placed to fill a 100 x 50 box exactly (a 200 x 100 picture)...
        let f = ImageFill { image: String::new(), mode: ImageMode::Crop, crop: Some([0, 0, 1_000_000, 1_000_000]), tile_width: None, clear: None };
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

    // --- Step 15e-1: nothing a PDF can hold is lost ------------------------

    /// The picture saved in a PDF on a page and read back.
    fn round_trip(data: &ImageData) -> ImageData {
        use crate::model::{BoxShape, Corner, Document, ImageFill, Object, ObjectKind, Style};
        let mut doc = Document::new();
        let key = doc.add_image(data.clone());
        let id = doc.new_id();
        let style = Style { fill: None, stroke: None, image: Some(ImageFill { image: key.clone(), mode: ImageMode::Fill, crop: None, tile_width: None, clear: None }) };
        let shape = BoxShape { x: Length::ZERO, y: Length::ZERO, width: Length::from_mm(50.0), height: Length::from_mm(50.0), corner: Corner::default(), style, turn: Default::default() };
        doc.add_page(Length::from_mm(100.0), Length::from_mm(100.0)).objects.push(Object::new(id, ObjectKind::Rect(shape)));
        let bytes = crate::pdf::to_pdf_bytes(&doc).unwrap();
        let back = crate::load::from_pdf_bytes(&bytes).unwrap();
        // And through a file on disk (kept in the file, read when needed).
        let dir = std::env::temp_dir().join(format!("designapp-15e-{}-{}", std::process::id(), key));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.pdf");
        crate::file::save_whole_with_layout(&doc, &path).unwrap();
        let loaded = crate::file::open_checked_from_path(&path).unwrap();
        let in_file = loaded.document.image_data[&key].clone();
        assert!(in_file.is_in_file(), "kept in the file");
        assert_eq!(in_file.in_memory().unwrap().as_ref(), data, "read back from the file exactly");
        let _ = std::fs::remove_dir_all(&dir);
        (*back.image_data[&key]).clone()
    }

    fn encode(img: image::DynamicImage, format: image::ImageFormat) -> Vec<u8> {
        let mut out = Vec::new();
        img.write_to(&mut Cursor::new(&mut out), format).unwrap();
        out
    }

    #[test]
    fn a_png_without_see_through_keeps_its_own_packed_data() {
        let img = image::RgbImage::from_fn(7, 5, |x, y| image::Rgb([(x * 30) as u8, (y * 50) as u8, 90]));
        let file = encode(image::DynamicImage::ImageRgb8(img.clone()), image::ImageFormat::Png);
        let data = import(&file).unwrap().data;
        let ImageData::Packed { packing: Packing::Png, look, .. } = &data else { panic!("{data:?}") };
        assert_eq!((look.colors.clone(), look.bits), (Colors::Rgb, 8));
        let (_, _, rgba) = data.rgba().unwrap();
        let expected: Vec<u8> = img.pixels().flat_map(|p| [p[0], p[1], p[2], 255]).collect();
        assert_eq!(rgba, expected, "drawn exactly");
        assert_eq!(round_trip(&data), data);
    }

    #[test]
    fn a_palette_png_keeps_its_palette() {
        // Two colours, one index per pixel (row filter byte 0 first).
        let palette = vec![255, 0, 0, 0, 0, 255];
        // (Big enough that packing makes it smaller: tiny data stays unpacked.)
        let rows: Vec<u8> = (0..60).flat_map(|y| [0u8, (y % 2) as u8, 1, 0]).collect();
        let mut packed = lopdf::Stream::new(lopdf::dictionary! {}, rows);
        packed.compress().unwrap();
        assert!(packed.dict.get(b"Filter").is_ok(), "packed");
        let look = Look { colors: Colors::Indexed(palette), bits: 8, icc: None };
        let file = png_file(3, 60, &look, &packed.content);
        let data = import(&file).unwrap().data;
        let ImageData::Packed { look: kept, .. } = &data else { panic!("{data:?}") };
        assert_eq!(kept, &look);
        let (_, _, rgba) = data.rgba().unwrap();
        assert_eq!(&rgba[..12], &[255, 0, 0, 255, 0, 0, 255, 255, 255, 0, 0, 255]);
        assert_eq!(round_trip(&data), data);
    }

    #[test]
    fn sixteen_bits_and_see_through_are_kept() {
        let img = image::ImageBuffer::<image::Rgba<u16>, Vec<u16>>::from_fn(4, 3, |x, y| image::Rgba([x as u16 * 3000 + 7, y as u16 * 9000 + 1, 65535, if x == 0 { 1000 } else { 65535 }]));
        let file = encode(image::DynamicImage::ImageRgba16(img), image::ImageFormat::Png);
        let data = import(&file).unwrap().data;
        let ImageData::Pixels { look, data: px, alpha, .. } = &data else { panic!("{data:?}") };
        assert_eq!((look.colors.clone(), look.bits), (Colors::Rgb, 16));
        assert_eq!(&px[0..2], &7u16.to_be_bytes(), "every bit of the first value");
        assert_eq!(&alpha.as_ref().unwrap()[0..2], &1000u16.to_be_bytes());
        assert_eq!(round_trip(&data), data);
    }

    #[test]
    fn tiffs_keep_cmyk_and_sixteen_bits() {
        use tiff::encoder::{colortype, TiffEncoder};
        let cmyk: Vec<u8> = (0..6 * 4 * 4).map(|i| (i * 7 % 256) as u8).collect();
        let mut file = Vec::new();
        TiffEncoder::new(Cursor::new(&mut file)).unwrap().write_image::<colortype::CMYK8>(6, 4, &cmyk).unwrap();
        let data = import(&file).unwrap().data;
        let ImageData::Pixels { look, data: px, .. } = &data else { panic!("{data:?}") };
        assert_eq!((look.colors.clone(), look.bits), (Colors::Cmyk, 8));
        assert_eq!(px, &cmyk, "the CMYK values as they are");
        assert_eq!(round_trip(&data), data);

        let rgb16: Vec<u16> = (0..5 * 2 * 3).map(|i| (i * 2003) as u16).collect();
        let mut file = Vec::new();
        TiffEncoder::new(Cursor::new(&mut file)).unwrap().write_image::<colortype::RGB16>(5, 2, &rgb16).unwrap();
        let data = import(&file).unwrap().data;
        let ImageData::Pixels { look, .. } = &data else { panic!("{data:?}") };
        assert_eq!((look.colors.clone(), look.bits), (Colors::Rgb, 16));
        assert_eq!(round_trip(&data), data);
    }

    /// A TIFF with `pages` pages, each 3 x 2 gray pixels all set to its
    /// page number times 40 (BigTIFF when `big`).
    pub fn pages_tiff(pages: u8, big: bool) -> Vec<u8> {
        use tiff::encoder::{colortype, TiffEncoder};
        let mut file = Vec::new();
        if big {
            let mut enc = TiffEncoder::new_big(Cursor::new(&mut file)).unwrap();
            for p in 0..pages {
                enc.write_image::<colortype::Gray8>(3, 2, &[p * 40; 6]).unwrap();
            }
        } else {
            let mut enc = TiffEncoder::new(Cursor::new(&mut file)).unwrap();
            for p in 0..pages {
                enc.write_image::<colortype::Gray8>(3, 2, &[p * 40; 6]).unwrap();
            }
        }
        file
    }

    #[test]
    fn every_page_of_a_tiff_can_be_placed_on_its_own() {
        for big in [false, true] {
            let file = pages_tiff(3, big);
            assert_eq!(page_count(&file), 3);
            for page in 0..3 {
                let imported = import_page(&file, page).unwrap();
                assert!(imported.original.is_none(), "the page is held as it is: nothing lost");
                let ImageData::Pixels { data, .. } = &imported.data else { panic!("{:?}", imported.data) };
                assert_eq!(data, &vec![page as u8 * 40; 6], "page {page} (big {big})");
                // The one-page file shows just that page to other readers too.
                let one = tiff_page(&file, page).unwrap();
                assert_eq!(page_count(&one), 1);
                assert_eq!(image::load_from_memory_with_format(&one, image::ImageFormat::Tiff).unwrap().to_luma8().into_raw(), vec![page as u8 * 40; 6]);
            }
            assert!(import_page(&file, 3).is_err());
        }
        assert_eq!(page_count(&png(2, 2)), 1);
    }

    /// A 16 x 4 black-and-white picture, Group 4 coded, in a TIFF.
    pub fn fax_tiff() -> Vec<u8> {
        let (w, h) = (16u16, 4u16);
        let black = |x: u16, y: u16| (x / 4 + y) % 2 == 1;
        let mut enc = fax::encoder::Encoder::new(fax::VecWriter::new());
        for y in 0..h {
            enc.encode_line((0..w).map(|x| if black(x, y) { fax::Color::Black } else { fax::Color::White }), w).unwrap();
        }
        let coded = enc.finish().unwrap().finish();
        let mut t = b"II*\0".to_vec();
        t.extend_from_slice(&8u32.to_le_bytes());
        let entries: [(u16, u16, u32); 9] = [
            (256, 3, w as u32),
            (257, 3, h as u32),
            (258, 3, 1),
            (259, 3, 4),
            (262, 3, 0),
            (273, 4, 8 + 2 + 9 * 12 + 4),
            (277, 3, 1),
            (278, 3, h as u32),
            (279, 4, coded.len() as u32),
        ];
        t.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        for (tag, kind, value) in entries {
            t.extend_from_slice(&tag.to_le_bytes());
            t.extend_from_slice(&kind.to_le_bytes());
            t.extend_from_slice(&1u32.to_le_bytes());
            t.extend_from_slice(&value.to_le_bytes());
        }
        t.extend_from_slice(&0u32.to_le_bytes());
        t.extend_from_slice(&coded);
        t
    }

    #[test]
    fn fax_data_is_kept_as_it_is() {
        let (w, h) = (16u16, 4u16);
        let black = |x: u16, y: u16| (x / 4 + y) % 2 == 1;
        let t = fax_tiff();
        let coded = {
            let mut enc = fax::encoder::Encoder::new(fax::VecWriter::new());
            for y in 0..h {
                enc.encode_line((0..w).map(|x| if black(x, y) { fax::Color::Black } else { fax::Color::White }), w).unwrap();
            }
            enc.finish().unwrap().finish()
        };
        let data = import(&t).unwrap().data;
        let ImageData::Packed { packing: Packing::Fax { black_is_1: false }, bytes, .. } = &data else { panic!("{data:?}") };
        assert_eq!(bytes, &coded, "the fax data as it is");
        let (_, _, rgba) = data.rgba().unwrap();
        for y in 0..h {
            for x in 0..w {
                let v = rgba[(y as usize * w as usize + x as usize) * 4];
                assert_eq!(v, if black(x, y) { 0 } else { 255 }, "pixel {x},{y}");
            }
        }
        assert_eq!(round_trip(&data), data);
    }

    #[test]
    fn colour_profiles_are_kept() {
        let look = Look { colors: Colors::Rgb, bits: 8, icc: Some(Arc::new(b"not a real profile, just bytes to keep".to_vec())) };
        let data = ImageData::Pixels { width: 2, height: 1, look, data: vec![1, 2, 3, 4, 5, 6], alpha: None };
        assert_eq!(round_trip(&data), data);
    }
}
