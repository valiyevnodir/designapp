//! Photoshop's layers (Step 15f-2): a layered TIFF keeps them in its tag
//! 37724 ("ImageSourceData"), a .psd file in its layer section, both in the
//! layer format of Adobe's published Photoshop File Formats Specification.
//! Each layer becomes a picture of its own place and size; layer folders
//! become folders (groups). Owner's answers (6 Dec): a layer's opacity is
//! mixed into its see-through, masks are left out, blend modes are only
//! remembered (all of these return with the raster tools); hidden layers
//! stay, hidden.
//!
//! Byte order: a .psd file is big-endian; the TIFF tag follows the TIFF
//! file's own byte order, four-letter codes included ("MIB8" for "8BIM" in
//! a little-endian file). I believe this from psdtags' reader (BSD); checked
//! with our own files only.

use crate::image::{Colors, ImageData, Look};

/// The layers of a picture file, bottom first.
#[derive(Debug, Clone, PartialEq)]
pub struct Layered {
    /// The whole picture's size in pixels.
    pub width: u32,
    pub height: u32,
    pub items: Vec<LayerItem>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LayerItem {
    /// A layer with pixels: its top-left corner in the whole picture.
    Picture { name: String, left: i32, top: i32, data: ImageData, hidden: bool, blend: String },
    /// A layer folder and what it holds (bottom first).
    Folder { name: String, hidden: bool, blend: String, items: Vec<LayerItem> },
}

impl Layered {
    /// Worth showing as layers: two or more pictures, or a folder.
    fn worth_it(&self) -> bool {
        let pictures = self.items.iter().filter(|i| matches!(i, LayerItem::Picture { .. })).count();
        pictures >= 2 || self.items.iter().any(|i| matches!(i, LayerItem::Folder { .. }))
    }
}

/// The layers of a layered TIFF or a .psd file (None when it has none, or
/// only one: then the picture alone is enough).
pub fn read(bytes: &[u8]) -> Option<Layered> {
    let layered = if bytes.starts_with(b"8BPS") { psd(bytes) } else { tiff(bytes) }?;
    layered.worth_it().then_some(layered)
}

/// A reader of numbers in the file's byte order.
#[derive(Clone)]
struct Reader<'a> {
    d: &'a [u8],
    pos: usize,
    big_endian: bool,
}

impl<'a> Reader<'a> {
    fn new(d: &'a [u8], big_endian: bool) -> Self {
        Reader { d, pos: 0, big_endian }
    }
    fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        let b = self.d.get(self.pos..self.pos.checked_add(n)?)?;
        self.pos += n;
        Some(b)
    }
    fn number(&mut self, n: usize) -> Option<u64> {
        let b = self.bytes(n)?;
        let mut v = 0u64;
        for k in 0..n {
            v = (v << 8) | if self.big_endian { b[k] } else { b[n - 1 - k] } as u64;
        }
        Some(v)
    }
    fn u8(&mut self) -> Option<u8> {
        self.bytes(1).map(|b| b[0])
    }
    fn u16(&mut self) -> Option<u16> {
        self.number(2).map(|v| v as u16)
    }
    fn u32(&mut self) -> Option<u32> {
        self.number(4).map(|v| v as u32)
    }
    fn i32(&mut self) -> Option<i32> {
        self.u32().map(|v| v as i32)
    }
    /// A length: 4 bytes, or 8 in a large document (PSB).
    fn length(&mut self, long: bool) -> Option<usize> {
        self.number(if long { 8 } else { 4 }).map(|v| v as usize)
    }
    /// A four-letter code, always in reading order ("8BIM").
    fn code(&mut self) -> Option<[u8; 4]> {
        let b = self.bytes(4)?;
        let mut c = [b[0], b[1], b[2], b[3]];
        if !self.big_endian {
            c.reverse();
        }
        Some(c)
    }
}

/// Is this a tagged block's signature?
fn signature(c: &[u8; 4]) -> bool {
    c == b"8BIM" || c == b"8B64"
}

/// The layers of a layered TIFF (its tag 37724).
fn tiff(bytes: &[u8]) -> Option<Layered> {
    use tiff::tags::Tag;
    let mut dec = tiff::decoder::Decoder::new(std::io::Cursor::new(bytes)).ok()?;
    let source = dec.find_tag(Tag::Unknown(37724)).ok().flatten()?.into_u8_vec().ok()?;
    let (width, height) = dec.dimensions().ok()?;
    let colors = match dec.colortype().ok()? {
        tiff::ColorType::Gray(_) | tiff::ColorType::GrayA(_) => Colors::Gray,
        tiff::ColorType::CMYK(_) | tiff::ColorType::CMYKA(_) => Colors::Cmyk,
        _ => Colors::Rgb,
    };
    let big_endian = bytes.starts_with(b"MM");
    const PREFIX: &[u8] = b"Adobe Photoshop Document Data Block\0";
    let mut r = Reader::new(source.strip_prefix(PREFIX)?, big_endian);
    let mut found: Option<Vec<LayerItem>> = None;
    while r.pos + 12 <= r.d.len() {
        let sig = r.code()?;
        if !signature(&sig) {
            break;
        }
        let key = r.code()?;
        let len = r.u32()? as usize;
        let start = r.pos;
        let data = r.bytes(len)?;
        let depth = match &key {
            b"Layr" => Some(8),
            b"Lr16" => Some(16),
            b"Lr32" => Some(32),
            _ => None,
        };
        if let Some(depth) = depth {
            let items = layer_info(&mut Reader::new(data, big_endian), &colors, depth, false).unwrap_or_default();
            if !items.is_empty() && found.is_none() {
                found = Some(items);
            }
        }
        // Blocks are padded to 4 bytes.
        r.pos = start + len.div_ceil(4) * 4;
    }
    Some(Layered { width, height, items: found? })
}

/// The colours of a .psd file's mode.
fn psd_colors(mode: u16) -> Option<Colors> {
    match mode {
        1 => Some(Colors::Gray),
        3 => Some(Colors::Rgb),
        4 => Some(Colors::Cmyk),
        _ => None,
    }
}

/// What a .psd file's header says.
struct PsdHeader {
    long: bool,
    channels: u16,
    width: u32,
    height: u32,
    depth: u8,
    colors: Colors,
}

fn psd_header(r: &mut Reader) -> Option<PsdHeader> {
    if r.bytes(4)? != b"8BPS" {
        return None;
    }
    let long = match r.u16()? {
        1 => false,
        2 => true,
        _ => return None,
    };
    r.bytes(6)?;
    let channels = r.u16()?;
    let height = r.u32()?;
    let width = r.u32()?;
    let depth = r.u16()?;
    let colors = psd_colors(r.u16()?)?;
    let depth = match depth {
        8 | 16 | 32 => depth as u8,
        _ => return None,
    };
    Some(PsdHeader { long, channels, width, height, depth, colors })
}

/// The layers of a .psd (or large .psb) file.
fn psd(bytes: &[u8]) -> Option<Layered> {
    let mut r = Reader::new(bytes, true);
    let h = psd_header(&mut r)?;
    let mode_data = r.u32()? as usize;
    r.bytes(mode_data)?;
    let resources = r.u32()? as usize;
    r.bytes(resources)?;
    let section = r.length(h.long)?;
    let end = r.pos + section;
    let info = r.length(h.long)?;
    let info_start = r.pos;
    let mut items = if info > 0 { layer_info(&mut Reader { d: &bytes[..info_start + info], pos: info_start, big_endian: true }, &h.colors, h.depth, h.long)? } else { Vec::new() };
    // 16- and 32-bit layers may sit in a tagged block after the global mask.
    if items.is_empty() {
        r.pos = info_start + info;
        let mask = r.u32()? as usize;
        r.bytes(mask)?;
        while r.pos + 12 <= end {
            let sig = r.code()?;
            if !signature(&sig) {
                break;
            }
            let key = r.code()?;
            let len = if h.long && matches!(&key, b"Lr16" | b"Lr32" | b"Layr") { r.length(true)? } else { r.u32()? as usize };
            let data = r.bytes(len)?;
            if matches!(&key, b"Lr16" | b"Lr32" | b"Layr") {
                items = layer_info(&mut Reader::new(data, true), &h.colors, h.depth, h.long).unwrap_or_default();
                break;
            }
            r.pos += r.pos % 2;
        }
    }
    Some(Layered { width: h.width, height: h.height, items })
}

/// A .psd file's own picture (all layers merged, as Photoshop saved it),
/// its pixels per inch, and whether it has layers (then the file itself is
/// kept beside the picture).
pub fn psd_picture(bytes: &[u8]) -> Option<(ImageData, Option<f64>)> {
    let mut r = Reader::new(bytes, true);
    let h = psd_header(&mut r)?;
    let mode_data = r.u32()? as usize;
    r.bytes(mode_data)?;
    let resources_len = r.u32()? as usize;
    let resources = r.bytes(resources_len)?;
    let ppi = resolution(resources);
    let section = r.length(h.long)?;
    r.bytes(section)?;
    let compression = r.u16()?;
    let n = h.colors.channels() as usize;
    if (h.channels as usize) < n {
        return None;
    }
    let (w, ht) = (h.width as usize, h.height as usize);
    let bps = h.depth as usize / 8;
    let plane = w * ht * bps;
    let rest = &bytes[r.pos..];
    let planes: Vec<Vec<u8>> = match compression {
        0 => (0..n).map(|c| rest.get(c * plane..(c + 1) * plane).map(<[u8]>::to_vec)).collect::<Option<_>>()?,
        1 => {
            // The row lengths of ALL channels come first, then the rows.
            let count_size = if h.long { 4 } else { 2 };
            let rows = h.channels as usize * ht;
            let mut cr = Reader::new(rest, true);
            let counts: Vec<usize> = (0..rows).map(|_| cr.number(count_size).map(|v| v as usize)).collect::<Option<_>>()?;
            let mut pos = rows * count_size;
            let mut out = Vec::new();
            for c in 0..n {
                let mut p = Vec::with_capacity(plane);
                for row in 0..ht {
                    let len = counts[c * ht + row];
                    unpack_bits(rest.get(pos..pos + len)?, &mut p, w * bps)?;
                    pos += len;
                }
                out.push(p);
            }
            out
        }
        _ => return None,
    };
    let refs: Vec<&[u8]> = planes.iter().map(Vec::as_slice).collect();
    let data = interleave(&refs, &h.colors, h.depth, w, ht)?;
    let look = Look { colors: h.colors, bits: if h.depth == 8 { 8 } else { 16 }, icc: None };
    Some((ImageData::Pixels { width: h.width, height: h.height, look, data, alpha: None }, ppi))
}

/// The pixels per inch in a .psd file's resources (resource 1005).
fn resolution(resources: &[u8]) -> Option<f64> {
    let mut r = Reader::new(resources, true);
    while r.pos + 12 <= resources.len() {
        if !signature(&r.code()?) {
            return None;
        }
        let id = r.u16()?;
        let name = r.u8()? as usize;
        r.bytes(name + (name + 1) % 2)?;
        let len = r.u32()? as usize;
        let data = r.bytes(len)?;
        r.pos += len % 2;
        if id == 1005 && data.len() >= 4 {
            // Fixed point 16.16, pixels per inch.
            let v = u32::from_be_bytes([data[0], data[1], data[2], data[3]]) as f64 / 65536.0;
            return (v > 0.0).then_some(v);
        }
    }
    None
}

/// One layer record (the layer's description, before its pixels).
struct Record {
    name: String,
    rect: [i32; 4],
    channels: Vec<(i16, usize)>,
    blend: String,
    opacity: u8,
    hidden: bool,
    /// Folder markers: 1/2 = a folder (open/closed), 3 = a folder's end.
    section: u32,
}

/// The layer info: the records, then every layer's channel pixels.
fn layer_info(r: &mut Reader, colors: &Colors, depth: u8, long: bool) -> Option<Vec<LayerItem>> {
    let count = (r.u16()? as i16).unsigned_abs() as usize;
    let mut records = Vec::with_capacity(count);
    for _ in 0..count {
        let top = r.i32()?;
        let left = r.i32()?;
        let bottom = r.i32()?;
        let right = r.i32()?;
        let n = r.u16()? as usize;
        let mut channels = Vec::with_capacity(n);
        for _ in 0..n {
            let id = r.u16()? as i16;
            let len = r.length(long)?;
            channels.push((id, len));
        }
        if !signature(&r.code()?) {
            return None;
        }
        let blend = String::from_utf8_lossy(&r.code()?).to_string();
        let opacity = r.u8()?;
        let _clipping = r.u8()?;
        let flags = r.u8()?;
        let _filler = r.u8()?;
        let extra = r.u32()? as usize;
        let extra_end = r.pos + extra;
        let mask = r.u32()? as usize;
        r.bytes(mask)?;
        let ranges = r.u32()? as usize;
        r.bytes(ranges)?;
        let name_len = r.u8()? as usize;
        let mut name = String::from_utf8_lossy(r.bytes(name_len)?).to_string();
        // The name with its length byte is padded to 4 bytes.
        r.pos += (4 - (name_len + 1) % 4) % 4;
        let mut section = 0;
        while r.pos + 12 <= extra_end {
            let sig = r.code()?;
            if !signature(&sig) {
                break;
            }
            let key = r.code()?;
            let long_key = long && matches!(&key, b"LMsk" | b"Lr16" | b"Lr32" | b"Layr" | b"Mt16" | b"Mt32" | b"Mtrn" | b"Alph" | b"FMsk" | b"lnk2" | b"FEid" | b"FXid" | b"PxSD");
            let len = if long_key { r.length(true)? } else { r.u32()? as usize };
            let start = r.pos;
            let data = r.bytes(len)?;
            match &key {
                b"luni" if data.len() >= 4 => {
                    let mut d = Reader::new(data, r.big_endian);
                    let chars = d.u32()? as usize;
                    let units: Option<Vec<u16>> = (0..chars).map(|_| d.u16()).collect();
                    if let Some(units) = units {
                        name = String::from_utf16_lossy(&units).trim_end_matches('\0').to_string();
                    }
                }
                b"lsct" | b"lsdk" if data.len() >= 4 => {
                    section = Reader::new(data, r.big_endian).u32()?;
                }
                _ => {}
            }
            r.pos = start + len;
            // Some writers pad blocks: find the next signature (or the end).
            let mut probe = r.clone();
            for pad in 0..4 {
                probe.pos = r.pos + pad;
                if probe.pos + 4 > extra_end || probe.code().is_some_and(|c| signature(&c)) {
                    r.pos += pad;
                    break;
                }
            }
        }
        r.pos = extra_end;
        records.push(Record { name, rect: [top, left, bottom, right], channels, blend, opacity, hidden: flags & 0x02 != 0, section });
    }
    // The pixels: every layer's channels, in the records' order.
    let mut layers = Vec::with_capacity(count);
    for rec in &records {
        let (w, h) = ((rec.rect[3] - rec.rect[1]).max(0) as usize, (rec.rect[2] - rec.rect[0]).max(0) as usize);
        let mut planes: Vec<(i16, Vec<u8>)> = Vec::new();
        for (id, len) in &rec.channels {
            let start = r.pos;
            let data = r.bytes(*len)?;
            r.pos = start + len;
            // Masks (-2, -3) have their own size: left out (owner, 6 Dec).
            if *id < -1 || w == 0 || h == 0 || data.len() < 2 {
                continue;
            }
            let compression = u16::from_be_bytes([data[0], data[1]]);
            let compression = if r.big_endian { compression } else { compression.swap_bytes() };
            if let Some(p) = channel(&data[2..], compression, w, h, depth, long, r.big_endian) {
                planes.push((*id, p));
            }
        }
        layers.push(planes);
    }
    // Bottom first; folders: an end marker (3), their layers, then the
    // folder itself (1 or 2) with its name.
    let mut stack: Vec<Vec<LayerItem>> = vec![Vec::new()];
    for (rec, planes) in records.into_iter().zip(layers) {
        match rec.section {
            3 => stack.push(Vec::new()),
            1 | 2 => {
                let items = if stack.len() > 1 { stack.pop()? } else { Vec::new() };
                stack.last_mut()?.push(LayerItem::Folder { name: rec.name, hidden: rec.hidden, blend: rec.blend, items });
            }
            _ => {
                let (w, h) = ((rec.rect[3] - rec.rect[1]).max(0) as u32, (rec.rect[2] - rec.rect[0]).max(0) as u32);
                if let Some(data) = layer_picture(&planes, colors, depth, rec.opacity, w, h) {
                    stack.last_mut()?.push(LayerItem::Picture { name: rec.name, left: rec.rect[1], top: rec.rect[0], data, hidden: rec.hidden, blend: rec.blend });
                }
            }
        }
    }
    // Unclosed folders: their layers go to the level around them.
    while stack.len() > 1 {
        let inner = stack.pop()?;
        stack.last_mut()?.extend(inner);
    }
    stack.pop()
}

/// One channel's pixels (rows of `w` samples, `depth` bits), unpacked; 16-
/// and 32-bit samples come back high byte first (32-bit floats as 16 bits).
fn channel(data: &[u8], compression: u16, w: usize, h: usize, depth: u8, long: bool, big_endian: bool) -> Option<Vec<u8>> {
    let bps = depth as usize / 8;
    let row = w * bps;
    let mut raw = match compression {
        0 => data.get(..row * h)?.to_vec(),
        1 => {
            let count_size = if long { 4 } else { 2 };
            let mut cr = Reader::new(data, big_endian);
            let counts: Vec<usize> = (0..h).map(|_| cr.number(count_size).map(|v| v as usize)).collect::<Option<_>>()?;
            let mut pos = h * count_size;
            let mut out = Vec::with_capacity(row * h);
            for len in counts {
                unpack_bits(data.get(pos..pos + len)?, &mut out, row)?;
                pos += len;
            }
            out
        }
        2 | 3 => {
            use std::io::Read;
            let mut out = Vec::with_capacity(row * h);
            flate2::read::ZlibDecoder::new(data).read_to_end(&mut out).ok()?;
            if out.len() < row * h {
                return None;
            }
            out.truncate(row * h);
            if compression == 3 {
                unpredict(&mut out, w, h, depth, big_endian)?;
            }
            out
        }
        _ => return None,
    };
    let sample = |b: &[u8]| -> u64 {
        let mut v = 0u64;
        for k in 0..b.len() {
            v = (v << 8) | if big_endian { b[k] } else { b[b.len() - 1 - k] } as u64;
        }
        v
    };
    match depth {
        8 => Some(raw),
        16 => {
            if !big_endian {
                for s in raw.as_chunks_mut::<2>().0 {
                    s.swap(0, 1);
                }
            }
            Some(raw)
        }
        32 => Some(
            raw.as_chunks::<4>()
                .0
                .iter()
                .flat_map(|b| {
                    let v = f32::from_bits(sample(b) as u32);
                    ((v.clamp(0.0, 1.0) * 65535.0).round() as u16).to_be_bytes()
                })
                .collect(),
        ),
        _ => None,
    }
}

/// Zip with prediction: each sample was stored as its difference to the one
/// before it in the row (32-bit: the bytes of a row were also regrouped).
fn unpredict(d: &mut [u8], w: usize, h: usize, depth: u8, big_endian: bool) -> Option<()> {
    match depth {
        8 => {
            for row in d.chunks_exact_mut(w) {
                for i in 1..row.len() {
                    row[i] = row[i].wrapping_add(row[i - 1]);
                }
            }
        }
        16 => {
            for row in d.chunks_exact_mut(w * 2) {
                let get = |r: &[u8], i: usize| if big_endian { u16::from_be_bytes([r[2 * i], r[2 * i + 1]]) } else { u16::from_le_bytes([r[2 * i], r[2 * i + 1]]) };
                for i in 1..w {
                    let v = get(row, i).wrapping_add(get(row, i - 1));
                    let b = if big_endian { v.to_be_bytes() } else { v.to_le_bytes() };
                    row[2 * i..2 * i + 2].copy_from_slice(&b);
                }
            }
        }
        32 => {
            for row in d.chunks_exact_mut(w * 4) {
                for i in 1..row.len() {
                    row[i] = row[i].wrapping_add(row[i - 1]);
                }
                // The row holds all first bytes, then all second bytes, ...
                let copy = row.to_vec();
                for i in 0..w {
                    for k in 0..4 {
                        let b = copy[k * w + i];
                        let at = if big_endian { k } else { 3 - k };
                        row[4 * i + at] = b;
                    }
                }
            }
            let _ = h;
        }
        _ => return None,
    }
    Some(())
}

/// PackBits: one row's bytes added to `out` (exactly `row` bytes).
fn unpack_bits(src: &[u8], out: &mut Vec<u8>, row: usize) -> Option<()> {
    let start = out.len();
    let mut i = 0;
    while i < src.len() && out.len() - start < row {
        let n = src[i] as i8;
        i += 1;
        if n >= 0 {
            let len = n as usize + 1;
            out.extend_from_slice(src.get(i..i + len)?);
            i += len;
        } else if n != -128 {
            let b = *src.get(i)?;
            i += 1;
            out.extend(std::iter::repeat_n(b, (1 - n as isize) as usize));
        }
    }
    out.resize(start + row, 0);
    Some(())
}

/// Colour planes side by side, pixel by pixel. Photoshop stores CMYK with
/// 0 = full ink (I believe; inverted here to the PDF's 0 = no ink).
fn interleave(planes: &[&[u8]], colors: &Colors, depth: u8, w: usize, h: usize) -> Option<Vec<u8>> {
    let size = if depth == 8 { 1 } else { 2 };
    let n = planes.len();
    let count = w * h;
    if planes.iter().any(|p| p.len() < count * size) {
        return None;
    }
    let mut out = vec![0u8; count * n * size];
    if n == 1 {
        out.copy_from_slice(&planes[0][..count * size]);
    } else if size == 1 {
        for (c, p) in planes.iter().enumerate() {
            for (o, v) in out[c..].iter_mut().step_by(n).zip(&p[..count]) {
                *o = *v;
            }
        }
    } else {
        for (c, p) in planes.iter().enumerate() {
            for (i, v) in p[..count * 2].as_chunks::<2>().0.iter().enumerate() {
                let at = (i * n + c) * 2;
                out[at] = v[0];
                out[at + 1] = v[1];
            }
        }
    }
    if *colors == Colors::Cmyk {
        for v in &mut out {
            *v = 255 - *v;
        }
    }
    Some(out)
}

/// A layer's picture from its channels: colours + see-through (with the
/// layer's opacity mixed in). None when a colour channel is missing.
fn layer_picture(planes: &[(i16, Vec<u8>)], colors: &Colors, depth: u8, opacity: u8, w: u32, h: u32) -> Option<ImageData> {
    if w == 0 || h == 0 {
        return None;
    }
    let n = colors.channels() as i16;
    let color: Vec<&[u8]> = (0..n).map(|id| planes.iter().find(|(i, _)| *i == id).map(|(_, p)| p.as_slice())).collect::<Option<_>>()?;
    let data = interleave(&color, colors, depth, w as usize, h as usize)?;
    let bits = if depth == 8 { 8 } else { 16 };
    let pixels = w as usize * h as usize;
    let size = if bits == 8 { 1 } else { 2 };
    let mut alpha: Vec<u8> = match planes.iter().find(|(i, _)| *i == -1) {
        Some((_, p)) if p.len() >= pixels * size => p[..pixels * size].to_vec(),
        _ => vec![255; pixels * size],
    };
    if opacity < 255 {
        if size == 1 {
            for a in &mut alpha {
                *a = ((*a as u32 * opacity as u32 + 127) / 255) as u8;
            }
        } else {
            for a in alpha.as_chunks_mut::<2>().0 {
                let v = (u16::from_be_bytes([a[0], a[1]]) as u32 * opacity as u32 + 127) / 255;
                a.copy_from_slice(&(v as u16).to_be_bytes());
            }
        }
    }
    let solid = alpha.iter().all(|a| *a == 255);
    let look = Look { colors: colors.clone(), bits, icc: None };
    Some(ImageData::Pixels { width: w, height: h, look, data, alpha: (!solid).then_some(alpha) })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A small .psd file (big-endian, RGB, 8 bits, raw data): layers given
    /// bottom first as (name, rect [top, left, bottom, right], rgb, opacity,
    /// hidden, section); the composite is plain gray.
    /// (name, [left, top, right, bottom], color, opacity, hidden, section kind)
    type TestLayer<'a> = (&'a str, [i32; 4], [u8; 3], u8, bool, u32);

    pub fn psd_file(w: u32, h: u32, layers: &[TestLayer]) -> Vec<u8> {
        let mut f = Vec::new();
        f.extend_from_slice(b"8BPS");
        f.extend_from_slice(&1u16.to_be_bytes());
        f.extend_from_slice(&[0; 6]);
        f.extend_from_slice(&3u16.to_be_bytes());
        f.extend_from_slice(&h.to_be_bytes());
        f.extend_from_slice(&w.to_be_bytes());
        f.extend_from_slice(&8u16.to_be_bytes());
        f.extend_from_slice(&3u16.to_be_bytes());
        f.extend_from_slice(&0u32.to_be_bytes()); // colour mode data
        // Resources: 150 ppi.
        let mut res = Vec::new();
        res.extend_from_slice(b"8BIM");
        res.extend_from_slice(&1005u16.to_be_bytes());
        res.extend_from_slice(&[0, 0]); // empty name, padded
        res.extend_from_slice(&16u32.to_be_bytes());
        res.extend_from_slice(&(150u32 << 16).to_be_bytes());
        res.extend_from_slice(&[0; 12]);
        f.extend_from_slice(&(res.len() as u32).to_be_bytes());
        f.extend_from_slice(&res);
        // Layer info.
        let mut info = Vec::new();
        info.extend_from_slice(&(layers.len() as u16).to_be_bytes());
        let mut pixels = Vec::new();
        for (name, rect, rgb, opacity, hidden, section) in layers {
            for v in rect {
                info.extend_from_slice(&v.to_be_bytes());
            }
            let (lw, lh) = ((rect[3] - rect[1]) as usize, (rect[2] - rect[0]) as usize);
            info.extend_from_slice(&3u16.to_be_bytes());
            for id in 0..3i16 {
                info.extend_from_slice(&id.to_be_bytes());
                info.extend_from_slice(&((2 + lw * lh) as u32).to_be_bytes());
                pixels.extend_from_slice(&0u16.to_be_bytes());
                pixels.extend(std::iter::repeat_n(rgb[id as usize], lw * lh));
            }
            info.extend_from_slice(b"8BIMnorm");
            info.extend_from_slice(&[*opacity, 0, if *hidden { 2 } else { 0 }, 0]);
            let mut extra = Vec::new();
            extra.extend_from_slice(&0u32.to_be_bytes());
            extra.extend_from_slice(&0u32.to_be_bytes());
            extra.push(name.len() as u8);
            extra.extend_from_slice(name.as_bytes());
            while extra.len() % 4 != 0 {
                extra.push(0);
            }
            // The Unicode name says it with an accent.
            let uname: Vec<u16> = format!("{name}é").encode_utf16().collect();
            extra.extend_from_slice(b"8BIMluni");
            extra.extend_from_slice(&((4 + 2 * uname.len()) as u32).to_be_bytes());
            extra.extend_from_slice(&(uname.len() as u32).to_be_bytes());
            for u in &uname {
                extra.extend_from_slice(&u.to_be_bytes());
            }
            if *section != 0 {
                extra.extend_from_slice(b"8BIMlsct");
                extra.extend_from_slice(&4u32.to_be_bytes());
                extra.extend_from_slice(&section.to_be_bytes());
            }
            info.extend_from_slice(&(extra.len() as u32).to_be_bytes());
            info.extend_from_slice(&extra);
        }
        info.extend_from_slice(&pixels);
        let mut section = Vec::new();
        section.extend_from_slice(&(info.len() as u32).to_be_bytes());
        section.extend_from_slice(&info);
        section.extend_from_slice(&0u32.to_be_bytes()); // global mask
        f.extend_from_slice(&(section.len() as u32).to_be_bytes());
        f.extend_from_slice(&section);
        // The composite: raw, gray 128.
        f.extend_from_slice(&0u16.to_be_bytes());
        f.extend(std::iter::repeat_n(128u8, 3 * (w * h) as usize));
        f
    }

    #[test]
    fn psd_layers_and_folders_are_read() {
        let file = psd_file(
            8,
            6,
            &[
                ("Back", [0, 0, 6, 8], [255, 255, 255], 255, false, 0),
                ("</Layer group>", [0, 0, 0, 0], [0, 0, 0], 255, false, 3),
                ("Red", [1, 2, 3, 5], [255, 0, 0], 128, false, 0),
                ("Off", [0, 0, 2, 2], [0, 0, 255], 255, true, 0),
                ("Folder", [0, 0, 0, 0], [0, 0, 0], 255, false, 1),
            ],
        );
        let l = read(&file).unwrap();
        assert_eq!((l.width, l.height), (8, 6));
        assert_eq!(l.items.len(), 2, "the background and the folder: {:#?}", l.items);
        let LayerItem::Picture { name, data, .. } = &l.items[0] else { panic!() };
        assert_eq!(name, "Backé", "the Unicode name wins");
        assert!(matches!(data, ImageData::Pixels { width: 8, height: 6, alpha: None, .. }));
        let LayerItem::Folder { name, items, .. } = &l.items[1] else { panic!() };
        assert_eq!(name, "Folderé");
        assert_eq!(items.len(), 2);
        let LayerItem::Picture { left, top, data: ImageData::Pixels { width, height, data, alpha, .. }, hidden, .. } = &items[0] else { panic!() };
        assert_eq!((*left, *top, *width, *height, *hidden), (2, 1, 3, 2, false));
        assert_eq!(&data[..3], &[255, 0, 0]);
        assert_eq!(alpha.as_deref(), Some(&[128u8; 6][..]), "half opacity mixed into the see-through");
        let LayerItem::Picture { hidden, .. } = &items[1] else { panic!() };
        assert!(*hidden);

        let (composite, ppi) = psd_picture(&file).unwrap();
        assert_eq!(ppi, Some(150.0));
        let ImageData::Pixels { width: 8, height: 6, data, .. } = composite else { panic!() };
        assert!(data.iter().all(|v| *v == 128));
    }

    #[test]
    fn one_layer_is_not_worth_layers() {
        let file = psd_file(4, 4, &[("Only", [0, 0, 4, 4], [1, 2, 3], 255, false, 0)]);
        assert!(read(&file).is_none());
        assert!(psd_picture(&file).is_some());
    }

    #[test]
    fn packbits_rows_are_unpacked() {
        let mut out = Vec::new();
        unpack_bits(&[2, 1, 2, 3, 0xFE, 9], &mut out, 6).unwrap();
        assert_eq!(out, vec![1, 2, 3, 9, 9, 9]);
    }

    #[test]
    fn a_layered_tiff_gives_its_layers() {
        // The layer info of a .psd placed in a TIFF's tag 37724 (big-endian
        // TIFF, so the same byte order).
        let psd = psd_file(8, 6, &[("A", [0, 0, 6, 8], [10, 20, 30], 255, false, 0), ("B", [1, 1, 3, 3], [200, 0, 0], 255, false, 0)]);
        // Find the layer info inside it: after header (26), mode (4), resources.
        let res = u32::from_be_bytes([psd[30], psd[31], psd[32], psd[33]]) as usize;
        let at = 34 + res + 4; // the section length
        let info_len = u32::from_be_bytes([psd[at], psd[at + 1], psd[at + 2], psd[at + 3]]) as usize;
        let info = &psd[at + 4..at + 4 + info_len];
        let mut source = b"Adobe Photoshop Document Data Block\0".to_vec();
        source.extend_from_slice(b"8BIMLayr");
        source.extend_from_slice(&(info.len() as u32).to_be_bytes());
        source.extend_from_slice(info);
        while !source.len().is_multiple_of(4) {
            source.push(0);
        }
        let tiff = crate::picture_file::tiff_with_tag(8, 6, 37724, &source);
        let l = read(&tiff).unwrap();
        assert_eq!(l.items.len(), 2);
        let LayerItem::Picture { name, left, top, .. } = &l.items[1] else { panic!() };
        assert_eq!((name.as_str(), *left, *top), ("Bé", 1, 1));
    }
}
