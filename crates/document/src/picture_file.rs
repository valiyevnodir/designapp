//! A picture as a file of its own kind again (Step 15e-2), for copying it
//! out: its original file when the document keeps one; else a JPEG byte for
//! byte, a PNG around a PNG's own data, a TIFF for TIFFs, CMYK and fax data,
//! and a PNG for everything else. Nothing is lost: colours, bits (16 stay
//! 16), see-through parts and the colour profile all go into the file.

use crate::image::{Colors, ImageData, Look, Packing};
use crate::model::Document;

/// The picture `key` as a file: its bytes and its usual ending ("jpg",
/// "png", "tif", or the original's own). `ppi` is written into the file
/// where its kind has a place for it (not into originals or JPEGs).
pub fn own_file(doc: &Document, key: &str, ppi: f64) -> Option<(Vec<u8>, String)> {
    if let Some(original) = doc.originals.get(key) {
        if let Some(bytes) = original.bytes() {
            let ext = original.name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_else(|| "bin".to_string());
            return Some((bytes.to_vec(), ext));
        }
    }
    let data = doc.image_data.get(key)?.in_memory()?;
    match data.as_ref() {
        ImageData::Jpeg { bytes, .. } => Some((bytes.clone(), "jpg".to_string())),
        ImageData::Packed { width, height, look, packing: Packing::Png, bytes } => {
            Some((crate::image::png_file(*width, *height, look, bytes), "png".to_string()))
        }
        ImageData::Packed { width, height, packing: Packing::Fax { black_is_1 }, bytes, .. } => {
            // The same photometric value the TIFF came with (see `import`).
            let photometric = if *black_is_1 { 1 } else { 0 };
            let fields = Tiff { width: *width, height: *height, bits: 1, samples: 1, extra: false, photometric, compression: 4, icc: None, ppi, colormap: None, tags: Vec::new() };
            Some((fields.file(bytes), "tif".to_string()))
        }
        ImageData::Pixels { width, height, look, data, alpha } => pixels_file(*width, *height, look, data, alpha.as_deref(), ppi, doc.picture_kinds.get(key).map(String::as_str)),
        ImageData::InFile(_) => None,
    }
}

/// Colour samples and see-through samples side by side, pixel by pixel
/// (the alpha has the same bits as the colours: 8 or 16).
fn interleave(look: &Look, width: u32, height: u32, data: &[u8], alpha: Option<&[u8]>) -> Option<Vec<u8>> {
    let Some(alpha) = alpha else { return Some(data.to_vec()) };
    if look.bits < 8 {
        return None;
    }
    let size = (look.bits / 8) as usize;
    let color = look.colors.channels() as usize * size;
    let n = width as usize * height as usize;
    if data.len() < n * color || alpha.len() < n * size {
        return None;
    }
    let mut out = Vec::with_capacity(n * (color + size));
    for i in 0..n {
        out.extend_from_slice(&data[i * color..(i + 1) * color]);
        out.extend_from_slice(&alpha[i * size..(i + 1) * size]);
    }
    Some(out)
}

/// A PNG of stored pixels: gray or RGB at their own bits (1-16), palettes,
/// see-through parts and the colour profile kept. CMYK has no PNG form (None).
fn png_of(width: u32, height: u32, look: &Look, data: &[u8], alpha: Option<&[u8]>, ppi: f64) -> Option<Vec<u8>> {
    let kind: u8 = match (&look.colors, alpha.is_some()) {
        (Colors::Gray, false) => 0,
        (Colors::Rgb, false) => 2,
        (Colors::Indexed(_), false) => 3,
        (Colors::Gray, true) => 4,
        (Colors::Rgb, true) => 6,
        _ => return None,
    };
    let samples = interleave(look, width, height, data, alpha)?;
    let mut info = png::Info::with_size(width, height);
    info.color_type = match kind {
        0 => png::ColorType::Grayscale,
        2 => png::ColorType::Rgb,
        3 => png::ColorType::Indexed,
        4 => png::ColorType::GrayscaleAlpha,
        _ => png::ColorType::Rgba,
    };
    info.bit_depth = png::BitDepth::from_u8(look.bits)?;
    if let Colors::Indexed(palette) = &look.colors {
        info.palette = Some(std::borrow::Cow::Borrowed(palette.as_slice()));
    }
    info.icc_profile = look.icc.as_deref().map(|v| std::borrow::Cow::Borrowed(v.as_slice()));
    let per_metre = (ppi / 0.0254).round() as u32;
    info.pixel_dims = Some(png::PixelDimensions { xppu: per_metre, yppu: per_metre, unit: png::Unit::Meter });
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::with_info(&mut out, info).ok()?;
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(&samples).ok()?;
        writer.finish().ok()?;
    }
    Some(out)
}

/// A TIFF of stored pixels: gray (1-16 bits), RGB or CMYK (8 or 16 bits),
/// palettes, see-through as an extra (unassociated) channel, the colour
/// profile kept.
fn tiff_of(width: u32, height: u32, look: &Look, data: &[u8], alpha: Option<&[u8]>, ppi: f64) -> Option<Vec<u8>> {
    let (samples, photometric, colormap) = match &look.colors {
        Colors::Gray => (1, 1, None),
        Colors::Rgb => (3, 2, None),
        Colors::Cmyk => (4, 5, None),
        Colors::Indexed(p) => {
            let n = 1usize << look.bits;
            let entry = |i: usize, c: usize| p.get(i * 3 + c).copied().unwrap_or(0) as u16 * 257;
            (1, 3, Some((0..3).flat_map(|c| (0..n).map(move |i| (i, c))).map(|(i, c)| entry(i, c)).collect::<Vec<u16>>()))
        }
    };
    let deep = matches!(look.bits, 8 | 16);
    if !(deep || (samples == 1 && alpha.is_none() && matches!(look.bits, 1 | 2 | 4))) {
        return None;
    }
    let body = interleave(look, width, height, data, alpha)?;
    // Packed with Deflate (lossless; owner, 18 Dec: copies used to be
    // uncompressed, hundreds of MB for big photos), unless that is no smaller.
    let (body, compression) = match deflate_fast(&body) {
        Some(packed) if packed.len() < body.len() => (packed, 8),
        _ => (body, 1),
    };
    let fields = Tiff { width, height, bits: look.bits as u16, samples: samples + alpha.is_some() as u16, extra: alpha.is_some(), photometric, compression, icc: look.icc.as_deref().map(|v| v.as_slice()), ppi, colormap, tags: Vec::new() };
    Some(fields.file(&body))
}

/// zlib data at Flate's fast level (TIFF compression 8).
fn deflate_fast(data: &[u8]) -> Option<Vec<u8>> {
    use std::io::Write;
    let mut z = flate2::write::ZlibEncoder::new(Vec::with_capacity(data.len() / 2), flate2::Compression::fast());
    z.write_all(data).ok()?;
    z.finish().ok()
}

/// A file of stored pixels: a TIFF when `tiff` (or CMYK, which PNG cannot
/// hold), else a PNG (a TIFF again when PNG cannot hold it).
fn pixels_file(width: u32, height: u32, look: &Look, data: &[u8], alpha: Option<&[u8]>, ppi: f64, kind: Option<&str>) -> Option<(Vec<u8>, String)> {
    // A WebP stays a WebP: packed without loss (8-bit gray or colour).
    if kind == Some("webp") {
        if let Some(f) = webp_of(width, height, look, data, alpha) {
            return Some((f, "webp".to_string()));
        }
    }
    let tiff = kind == Some("tif");
    if tiff || look.colors == Colors::Cmyk {
        if let Some(f) = tiff_of(width, height, look, data, alpha, ppi) {
            return Some((f, "tif".to_string()));
        }
    }
    if let Some(f) = png_of(width, height, look, data, alpha, ppi) {
        return Some((f, "png".to_string()));
    }
    tiff_of(width, height, look, data, alpha, ppi).map(|f| (f, "tif".to_string()))
}

/// A lossless WebP of 8-bit gray or RGB pixels (with see-through parts).
fn webp_of(width: u32, height: u32, look: &Look, data: &[u8], alpha: Option<&[u8]>) -> Option<Vec<u8>> {
    use image::ExtendedColorType as E;
    if look.bits != 8 {
        return None;
    }
    let color = match (&look.colors, alpha.is_some()) {
        (Colors::Gray, false) => E::L8,
        (Colors::Gray, true) => E::La8,
        (Colors::Rgb, false) => E::Rgb8,
        (Colors::Rgb, true) => E::Rgba8,
        _ => return None,
    };
    let samples = interleave(look, width, height, data, alpha)?;
    let mut out = Vec::new();
    image::codecs::webp::WebPEncoder::new_lossless(&mut out).encode(&samples, width, height, color).ok()?;
    Some(out)
}

/// What is seen, already drawn (8-bit RGBA, see-through not multiplied in):
/// a TIFF when the picture came from a TIFF, else a PNG.
pub fn rgba_file(doc: &Document, key: &str, width: u32, height: u32, rgba: &[u8], ppi: f64) -> Option<(Vec<u8>, String)> {
    let n = width as usize * height as usize;
    if rgba.len() < n * 4 {
        return None;
    }
    let data: Vec<u8> = rgba.as_chunks::<4>().0.iter().take(n).flat_map(|p| [p[0], p[1], p[2]]).collect();
    let alpha: Vec<u8> = rgba.as_chunks::<4>().0.iter().take(n).map(|p| p[3]).collect();
    let alpha = alpha.iter().any(|a| *a != 255).then_some(alpha);
    let look = Look { colors: Colors::Rgb, bits: 8, icc: None };
    pixels_file(width, height, &look, &data, alpha.as_deref(), ppi, doc.picture_kinds.get(key).map(String::as_str))
}

/// The part `part` = [left, top, right, bottom] (0..1 of the upright
/// picture) of picture `key` as a file of its own kind, cut from the stored
/// pixels (bits, colours, palette, profile and see-through kept): TIFFs and
/// CMYK give a TIFF, the rest a PNG. A JPEG whose part starts on its own
/// 8/16-pixel grid is cut without loss and stays a JPEG (`jpeg_cut`; owner,
/// 18 Dec); otherwise its pixels go into a PNG, or a TIFF for CMYK (a copy
/// cannot hide extra pixels). The whole picture gives `own_file`.
pub fn part_file(doc: &Document, key: &str, part: [f64; 4], ppi: f64) -> Option<(Vec<u8>, String)> {
    let data = doc.image_data.get(key)?.in_memory()?;
    let (sw, sh) = data.shown_size();
    let px = |v: f64, n: u32, up: bool| {
        let x = v.clamp(0.0, 1.0) * n as f64;
        // Half a pixel either way counts as the edge (no slivers).
        (if up { (x - 0.01).ceil() } else { (x + 0.01).floor() }).clamp(0.0, n as f64) as u32
    };
    let (l, t, r, b) = (px(part[0], sw, false), px(part[1], sh, false), px(part[2], sw, true), px(part[3], sh, true));
    if r <= l || b <= t {
        return None;
    }
    if (l, t, r, b) == (0, 0, sw, sh) {
        return own_file(doc, key, ppi);
    }
    if let ImageData::Jpeg { bytes, width, height, orientation, .. } = data.as_ref() {
        let stored = crate::jpeg_cut::shown_to_stored(*orientation, (*width, *height), (l, t, r, b));
        if let Some((cut, _)) = crate::jpeg_cut::cut(bytes, stored, true) {
            return Some((cut, "jpg".to_string()));
        }
    }
    let (look, data, alpha) = upright_pixels(&data)?;
    let cut = crop(&look, sw, &data, (l, t, r, b));
    let alpha_look = Look { colors: Colors::Gray, bits: look.alpha_bits(), icc: None };
    let cut_alpha = alpha.as_deref().map(|a| crop(&alpha_look, sw, a, (l, t, r, b)));
    pixels_file(r - l, b - t, &look, &cut, cut_alpha.as_deref(), ppi, doc.picture_kinds.get(key).map(String::as_str))
}

/// A rectangle of rows of samples (any bits per pixel).
pub(crate) fn crop(look: &Look, width: u32, data: &[u8], (l, t, r, b): (u32, u32, u32, u32)) -> Vec<u8> {
    let row = look.row_bytes(width);
    let new_row = look.row_bytes(r - l);
    let bpp = look.colors.channels() as usize * look.bits as usize;
    let mut out = vec![0u8; new_row * (b - t) as usize];
    for (k, y) in (t..b).enumerate() {
        let src = &data[y as usize * row..(y as usize + 1) * row];
        let dst = &mut out[k * new_row..(k + 1) * new_row];
        if bpp.is_multiple_of(8) {
            let n = bpp / 8;
            dst.copy_from_slice(&src[l as usize * n..r as usize * n]);
        } else {
            for i in 0..(r - l) as usize * bpp {
                let from = l as usize * bpp + i;
                if src[from / 8] & (0x80 >> (from % 8)) != 0 {
                    dst[i / 8] |= 0x80 >> (i % 8);
                }
            }
        }
    }
    out
}

/// A picture's stored pixels, upright, with their own look: JPEGs read in
/// their own colours (gray, RGB or CMYK) and turned by their orientation; a
/// PNG's own data unpacked; fax data as 1-bit gray.
pub(crate) fn upright_pixels(data: &ImageData) -> Option<(Look, Vec<u8>, Option<Vec<u8>>)> {
    match data {
        ImageData::Pixels { look, data, alpha, .. } => Some((look.clone(), data.clone(), alpha.clone())),
        ImageData::Packed { width, height, look, packing: Packing::Png, bytes } => {
            let file = crate::image::png_file(*width, *height, look, bytes);
            let img = image::load_from_memory_with_format(&file, image::ImageFormat::Png).ok()?;
            match crate::image::pixels_of_pub(&img, look.icc.clone()) {
                ImageData::Pixels { look, data, alpha, .. } => Some((look, data, alpha)),
                _ => None,
            }
        }
        ImageData::Packed { packing: Packing::Fax { .. }, .. } => {
            let (w, _h, rgba) = data.rgba()?;
            let row = (w as usize).div_ceil(8);
            let mut out = vec![0u8; row * (rgba.len() / 4 / w.max(1) as usize)];
            for (i, p) in rgba.as_chunks::<4>().0.iter().enumerate() {
                let (x, y) = (i % w as usize, i / w as usize);
                if p[0] >= 128 {
                    out[y * row + x / 8] |= 0x80 >> (x % 8);
                }
            }
            Some((Look { colors: Colors::Gray, bits: 1, icc: None }, out, None))
        }
        ImageData::Jpeg { bytes, width, height, orientation, .. } => {
            let info = crate::image::jpeg_info(bytes)?;
            use zune_core::colorspace::ColorSpace;
            let (out, colors) = match info.components {
                1 => (ColorSpace::Luma, Colors::Gray),
                4 => (ColorSpace::CMYK, Colors::Cmyk),
                _ => (ColorSpace::RGB, Colors::Rgb),
            };
            let options = zune_core::options::DecoderOptions::default().jpeg_set_out_colorspace(out).set_max_width(1 << 16).set_max_height(1 << 16);
            let mut dec = zune_jpeg::JpegDecoder::new_with_options(zune_core::bytestream::ZCursor::new(bytes.as_slice()), options);
            let mut raw = dec.decode().ok()?;
            let n = colors.channels() as usize;
            if raw.len() != *width as usize * *height as usize * n {
                return None;
            }
            if info.adobe && colors == Colors::Cmyk {
                raw.iter_mut().for_each(|v| *v = !*v);
            }
            let look = Look { colors, bits: 8, icc: info.icc.map(std::sync::Arc::new) };
            Some((look, turn_upright(&raw, *width, *height, n, *orientation), None))
        }
        ImageData::InFile(_) => None,
    }
}

/// 8-bit pixels (n bytes each) turned upright by an EXIF orientation.
pub(crate) fn turn_upright(raw: &[u8], w: u32, h: u32, n: usize, orientation: u8) -> Vec<u8> {
    if !(2..=8).contains(&orientation) {
        return raw.to_vec();
    }
    let (w, h) = (w as usize, h as usize);
    let (sw, sh) = if orientation >= 5 { (h, w) } else { (w, h) };
    let mut out = vec![0u8; raw.len()];
    for sy in 0..sh {
        for sx in 0..sw {
            let (rx, ry) = match orientation {
                2 => (w - 1 - sx, sy),
                3 => (w - 1 - sx, h - 1 - sy),
                4 => (sx, h - 1 - sy),
                5 => (sy, sx),
                6 => (sy, h - 1 - sx),
                7 => (w - 1 - sy, h - 1 - sx),
                _ => (w - 1 - sy, sx),
            };
            let (from, to) = ((ry * w + rx) * n, (sy * sw + sx) * n);
            out[to..to + n].copy_from_slice(&raw[from..from + n]);
        }
    }
    out
}

/// The fields of a one-picture, one-strip TIFF (big-endian, "MM", so 16-bit
/// samples are stored the way the picture keeps them: high byte first).
struct Tiff<'a> {
    width: u32,
    height: u32,
    bits: u16,
    samples: u16,
    extra: bool,
    photometric: u16,
    compression: u16,
    icc: Option<&'a [u8]>,
    ppi: f64,
    /// A palette: all reds, then greens, then blues (16 bits each).
    colormap: Option<Vec<u16>>,
    /// More fields as plain bytes (tag, bytes), e.g. Photoshop's layers.
    tags: Vec<(u16, Vec<u8>)>,
}

impl Tiff<'_> {
    fn file(&self, strip: &[u8]) -> Vec<u8> {
        tiff_pages(&[(self, strip)])
    }

    /// This page's field list written at the end of `out` (its strip at
    /// `strip_at`); returns where its "next page" pointer lies.
    fn write_fields(&self, out: &mut Vec<u8>, strip_at: usize, strip_len: usize) -> usize {
        // Field: tag, type (3 short, 4 long, 5 rational, 7 undefined), count, value.
        enum V {
            Short(Vec<u16>),
            Long(u32),
            Rational(u32, u32),
            Bytes(Vec<u8>),
        }
        let ppi = (self.ppi.max(1.0) * 100.0).round() as u32;
        let mut fields: Vec<(u16, V)> = vec![
            (256, V::Long(self.width)),
            (257, V::Long(self.height)),
            (258, V::Short(vec![self.bits; self.samples as usize])),
            (259, V::Short(vec![self.compression])),
            (262, V::Short(vec![self.photometric])),
            (273, V::Long(strip_at as u32)),
            (277, V::Short(vec![self.samples])),
            (278, V::Long(self.height)),
            (279, V::Long(strip_len as u32)),
            (282, V::Rational(ppi, 100)),
            (283, V::Rational(ppi, 100)),
            (284, V::Short(vec![1])),
            (296, V::Short(vec![2])),
        ];
        if let Some(map) = &self.colormap {
            fields.push((320, V::Short(map.clone())));
        }
        if self.extra {
            fields.push((338, V::Short(vec![2])));
        }
        if let Some(icc) = self.icc {
            fields.push((34675, V::Bytes(icc.to_vec())));
        }
        for (tag, bytes) in &self.tags {
            fields.push((*tag, V::Bytes(bytes.clone())));
        }
        fields.sort_by_key(|f| f.0);
        let ifd_at = out.len();
        let extra_at = ifd_at + 2 + fields.len() * 12 + 4;
        let mut extra: Vec<u8> = Vec::new();
        let mut ifd: Vec<u8> = (fields.len() as u16).to_be_bytes().to_vec();
        for (tag, value) in &fields {
            let (kind, count, bytes): (u16, u32, Vec<u8>) = match value {
                V::Short(v) => (3, v.len() as u32, v.iter().flat_map(|x| x.to_be_bytes()).collect()),
                V::Long(v) => (4, 1, v.to_be_bytes().to_vec()),
                V::Rational(a, b) => (5, 1, [a.to_be_bytes(), b.to_be_bytes()].concat()),
                V::Bytes(v) => (7, v.len() as u32, v.clone()),
            };
            ifd.extend_from_slice(&tag.to_be_bytes());
            ifd.extend_from_slice(&kind.to_be_bytes());
            ifd.extend_from_slice(&count.to_be_bytes());
            if bytes.len() <= 4 {
                let mut v = bytes;
                v.resize(4, 0);
                ifd.extend_from_slice(&v);
            } else {
                ifd.extend_from_slice(&((extra_at + extra.len()) as u32).to_be_bytes());
                extra.extend_from_slice(&bytes);
                if extra.len() & 1 == 1 {
                    extra.push(0);
                }
            }
        }
        let next = ifd_at + ifd.len();
        ifd.extend_from_slice(&0u32.to_be_bytes());
        out.extend_from_slice(&ifd);
        out.extend_from_slice(&extra);
        next
    }
}

/// A TIFF (big-endian) of one or more pages, each one strip: per page its
/// strip, then its field list; each page's list points to the next.
fn tiff_pages(pages: &[(&Tiff, &[u8])]) -> Vec<u8> {
    let mut out = b"MM\0\x2a\0\0\0\0".to_vec();
    let mut pointer = 4;
    for (fields, strip) in pages {
        let strip_at = out.len();
        out.extend_from_slice(strip);
        if out.len() & 1 == 1 {
            out.push(0);
        }
        let ifd_at = out.len() as u32;
        out[pointer..pointer + 4].copy_from_slice(&ifd_at.to_be_bytes());
        pointer = fields.write_fields(&mut out, strip_at, strip.len());
    }
    out
}

/// Drawn pages (8-bit RGBA, see-through not multiplied in) as ONE TIFF with
/// a page each (Step 18a, owner): RGB, plus see-through as an extra channel
/// when a page has any; packed with Deflate (TIFF compression 8). Pages are
/// packed as they are added, so only one page's pixels are held at a time.
#[derive(Default)]
pub struct TiffPages {
    pages: Vec<(Tiff<'static>, Vec<u8>)>,
}

impl TiffPages {
    pub fn add(&mut self, width: u32, height: u32, rgba: &[u8], ppi: f64) -> Option<()> {
        use std::io::Write;
        let n = width as usize * height as usize;
        let pixels = rgba.get(..n * 4)?.as_chunks::<4>().0;
        let solid = pixels.iter().all(|p| p[3] == 255);
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        if solid {
            let body: Vec<u8> = pixels.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
            z.write_all(&body).ok()?;
        } else {
            z.write_all(&rgba[..n * 4]).ok()?;
        }
        let strip = z.finish().ok()?;
        let samples = if solid { 3 } else { 4 };
        self.pages.push((Tiff { width, height, bits: 8, samples, extra: !solid, photometric: 2, compression: 8, icc: None, ppi, colormap: None, tags: Vec::new() }, strip));
        Some(())
    }

    /// None: over 4 GB, more than a TIFF can hold (its places have 32 bits).
    pub fn finish(&self) -> Option<Vec<u8>> {
        let size: u64 = self.pages.iter().map(|(_, s)| s.len() as u64 + 4096).sum();
        if size > u32::MAX as u64 {
            return None;
        }
        let refs: Vec<(&Tiff, &[u8])> = self.pages.iter().map(|(t, s)| (t, s.as_slice())).collect();
        Some(tiff_pages(&refs))
    }
}

/// Several drawn pages as one TIFF (see `TiffPages`).
pub fn export_tiff_pages(pages: &[(u32, u32, Vec<u8>)], ppi: f64) -> Option<Vec<u8>> {
    let mut out = TiffPages::default();
    for (w, h, rgba) in pages {
        out.add(*w, *h, rgba, ppi)?;
    }
    out.finish()
}

/// An 8-bit RGB TIFF (big-endian), all pixels mid gray, with one more
/// field of plain bytes (for tests of Photoshop's layers).
#[cfg(test)]
pub(crate) fn tiff_with_tag(width: u32, height: u32, tag: u16, bytes: &[u8]) -> Vec<u8> {
    let strip = vec![128u8; (width * height * 3) as usize];
    let fields = Tiff { width, height, bits: 8, samples: 3, extra: false, photometric: 2, compression: 1, icc: None, ppi: 300.0, colormap: None, tags: vec![(tag, bytes.to_vec())] };
    fields.file(&strip)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn doc_with(imported: crate::image::Imported, name: Option<&str>) -> (Document, String) {
        let mut doc = Document::new();
        doc.remember_import(&imported, name);
        let key = doc.add_image(imported.data);
        (doc, key)
    }

    #[test]
    fn jpegs_come_back_byte_for_byte() {
        let jpeg = crate::image::tests::jpeg(8, 6);
        let (doc, key) = doc_with(crate::image::import(&jpeg).unwrap(), None);
        assert_eq!(own_file(&doc, &key, 300.0).unwrap(), (jpeg, "jpg".to_string()));
    }

    #[test]
    fn tiffs_come_back_as_tiffs_with_every_sample() {
        // A 16-bit CMYK picture with a profile, as a TIFF and read back.
        let (w, h) = (3u32, 2u32);
        let data: Vec<u8> = (0..w * h * 8).map(|i| (i * 7) as u8).collect();
        let look = Look { colors: Colors::Cmyk, bits: 16, icc: Some(Arc::new(vec![1, 2, 3, 4, 5])) };
        let imported = crate::image::Imported { data: ImageData::Pixels { width: w, height: h, look, data: data.clone(), alpha: None }, ppi: None, original: None, extension: "tif", layers: None };
        let (doc, key) = doc_with(imported, None);
        let (file, ext) = own_file(&doc, &key, 300.0).unwrap();
        assert_eq!(ext, "tif");
        let again = crate::image::import(&file).unwrap();
        assert_eq!(again.data.key(), key, "the TIFF holds exactly the same picture");
        // An RGB picture from a TIFF goes back out as a TIFF too.
        let rgb = Look { colors: Colors::Rgb, bits: 8, icc: None };
        let imported = crate::image::Imported { data: ImageData::Pixels { width: w, height: h, look: rgb, data: data[..18].to_vec(), alpha: None }, ppi: None, original: None, extension: "tif", layers: None };
        let (doc, key) = doc_with(imported, None);
        let (file, ext) = own_file(&doc, &key, 300.0).unwrap();
        assert_eq!(ext, "tif");
        assert_eq!(crate::image::import(&file).unwrap().data.key(), key);
    }

    #[test]
    fn pngs_with_see_through_parts_come_back_exactly() {
        let (w, h) = (4u32, 3u32);
        let look = Look { colors: Colors::Rgb, bits: 16, icc: None };
        let data: Vec<u8> = (0..w * h * 6).map(|i| (i * 13) as u8).collect();
        let alpha: Vec<u8> = (0..w * h * 2).map(|i| (i * 31) as u8).collect();
        let picture = ImageData::Pixels { width: w, height: h, look, data, alpha: Some(alpha) };
        let imported = crate::image::Imported { data: picture, ppi: None, original: None, extension: "png", layers: None };
        let (doc, key) = doc_with(imported, None);
        let (file, ext) = own_file(&doc, &key, 300.0).unwrap();
        assert_eq!(ext, "png");
        assert_eq!(crate::image::import(&file).unwrap().data.key(), key);
    }

    #[test]
    fn fax_data_comes_back_as_a_fax_tiff() {
        let (doc, key) = {
            let tiff = crate::image::tests::fax_tiff();
            doc_with(crate::image::import(&tiff).unwrap(), None)
        };
        let (file, ext) = own_file(&doc, &key, 300.0).unwrap();
        assert_eq!(ext, "tif");
        assert_eq!(crate::image::import(&file).unwrap().data.key(), key);
    }

    #[test]
    fn a_cropped_jpeg_gives_its_part_as_a_png() {
        let jpeg = crate::image::tests::jpeg(16, 12);
        let (doc, key) = doc_with(crate::image::import(&jpeg).unwrap(), None);
        let (file, ext) = part_file(&doc, &key, [0.25, 0.5, 0.75, 1.0], 300.0).unwrap();
        assert_eq!(ext, "png");
        let part = image::load_from_memory(&file).unwrap().to_rgb8();
        assert_eq!(part.dimensions(), (8, 6));
        let whole = image::load_from_memory(&jpeg).unwrap().to_rgb8();
        for (x, y, p) in part.enumerate_pixels() {
            let q = whole.get_pixel(x + 4, y + 6);
            assert!(p.0.iter().zip(q.0).all(|(a, b)| a.abs_diff(b) <= 2), "pixel {x},{y}: {p:?} vs {q:?}");
        }
        // The whole picture is the JPEG itself.
        assert_eq!(part_file(&doc, &key, [0.0, 0.0, 1.0, 1.0], 300.0).unwrap(), (jpeg, "jpg".to_string()));
    }

    #[test]
    fn a_part_on_the_jpegs_grid_stays_a_jpeg_cut_without_loss() {
        let jpeg = crate::image::tests::jpeg(64, 48);
        let (doc, key) = doc_with(crate::image::import(&jpeg).unwrap(), None);
        // From x = 32, y = 16 (on its 16-pixel grid) to 50 x 41.
        let (file, ext) = part_file(&doc, &key, [0.5, 1.0 / 3.0, 50.0 / 64.0, 41.0 / 48.0], 300.0).unwrap();
        assert_eq!(ext, "jpg");
        let part = image::load_from_memory(&file).unwrap().to_rgb8();
        assert_eq!(part.dimensions(), (18, 25));
        let whole = image::load_from_memory(&jpeg).unwrap().to_rgb8();
        for y in 0..23 {
            for x in 0..16 {
                assert_eq!(part.get_pixel(x, y), whole.get_pixel(x + 32, y + 16), "({x}, {y})");
            }
        }
    }

    #[test]
    fn small_bit_depths_and_palettes_are_cut_exactly() {
        // 2-bit palette pixels, 5 wide: rows end on whole bytes.
        let (w, h) = (5u32, 3u32);
        let palette: Vec<u8> = (0..12).map(|i| i * 20).collect();
        let look = Look { colors: Colors::Indexed(palette), bits: 2, icc: None };
        let index = |x: u32, y: u32| ((x + y) % 4) as u8;
        let mut data = vec![0u8; look.row_bytes(w) * h as usize];
        for y in 0..h {
            for x in 0..w {
                let bit = (y as usize * look.row_bytes(w) * 8) + x as usize * 2;
                data[bit / 8] |= index(x, y) << (6 - bit % 8);
            }
        }
        let imported = crate::image::Imported { data: ImageData::Pixels { width: w, height: h, look: look.clone(), data, alpha: None }, ppi: None, original: None, extension: "tif", layers: None };
        let (doc, key) = doc_with(imported, None);
        let (file, ext) = part_file(&doc, &key, [0.2, 1.0 / 3.0, 1.0, 1.0], 300.0).unwrap();
        assert_eq!(ext, "tif", "a palette TIFF stays a palette TIFF");
        let back = crate::image::import(&file).unwrap().data;
        let ImageData::Pixels { width: 4, height: 2, look: back_look, data: back_data, .. } = &back else { panic!("{back:?}") };
        assert_eq!(back_look, &look);
        for y in 0..2u32 {
            for x in 0..4u32 {
                let bit = (y as usize * look.row_bytes(4) * 8) + x as usize * 2;
                assert_eq!((back_data[bit / 8] >> (6 - bit % 8)) & 3, index(x + 1, y + 1));
            }
        }
    }

    #[test]
    fn a_white_is_zero_tiff_is_held_as_it_is() {
        // 1-bit, WhiteIsZero (a 1 bit is black), uncompressed.
        let (w, h) = (10u32, 2u32);
        let bits = [0b1010_0000u8, 0b0100_0000, 0b0000_0000, 0b1100_0000];
        let fields = Tiff { width: w, height: h, bits: 1, samples: 1, extra: false, photometric: 0, compression: 1, icc: None, ppi: 300.0, colormap: None, tags: Vec::new() };
        let data = crate::image::import(&fields.file(&bits)).unwrap();
        assert!(data.original.is_none(), "nothing lost: no original kept");
        let ImageData::Pixels { look, data, .. } = &data.data else { panic!() };
        assert_eq!((look.colors.clone(), look.bits), (Colors::Gray, 1));
        assert_eq!(data[0] & 0xE0, 0b0100_0000, "black became 0, white 1");
    }

    #[test]
    fn a_cropped_cmyk_jpeg_stays_cmyk() {
        let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(16, 16, |x, y| image::Rgb([(x * 15) as u8, (y * 15) as u8, 60])));
        // A CMYK JPEG straight from colour numbers (Adobe-style, stored the other way round).
        let mut cmyk = Vec::new();
        {
            let rgb = img.to_rgb8();
            let raw: Vec<u8> = rgb.pixels().flat_map(|p| [255 - p[0], 255 - p[1], 255 - p[2], 0].map(|v| 255 - v)).collect();
            let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut cmyk, 100);
            if enc.encode(&raw, 16, 16, image::ExtendedColorType::Cmyk8).is_err() {
                return; // this encoder cannot write CMYK: nothing to check
            }
        }
        let imported = crate::image::import(&cmyk).unwrap();
        let (doc, key) = doc_with(imported, None);
        let (file, ext) = part_file(&doc, &key, [0.0, 0.0, 0.5, 0.5], 300.0).unwrap();
        assert_eq!(ext, "tif");
        let back = crate::image::import(&file).unwrap().data;
        let ImageData::Pixels { width: 8, height: 8, look, .. } = &back else { panic!("{back:?}") };
        assert_eq!(look.colors, Colors::Cmyk);
    }

    #[test]
    fn a_cropped_webp_stays_a_webp() {
        let rgb: Vec<u8> = (0..12 * 8 * 3).map(|i| (i * 5) as u8).collect();
        let mut webp = Vec::new();
        image::codecs::webp::WebPEncoder::new_lossless(&mut webp).encode(&rgb, 12, 8, image::ExtendedColorType::Rgb8).unwrap();
        let imported = crate::image::import(&webp).unwrap();
        assert!(imported.original.is_none(), "a still WebP is held as its pixels");
        let (doc, key) = doc_with(imported, Some("leaf.webp"));
        let (whole, ext) = part_file(&doc, &key, [0.0, 0.0, 1.0, 1.0], 300.0).unwrap();
        assert_eq!(ext, "webp");
        assert_eq!(image::load_from_memory(&whole).unwrap().to_rgb8().into_raw(), rgb, "the whole picture, every pixel");
        let (file, ext) = part_file(&doc, &key, [0.5, 0.0, 1.0, 0.5], 300.0).unwrap();
        assert_eq!(ext, "webp");
        let part = image::load_from_memory(&file).unwrap().to_rgb8();
        assert_eq!(part.dimensions(), (6, 4));
        assert_eq!(part.get_pixel(0, 0).0, [rgb[18], rgb[19], rgb[20]], "packed without loss");
    }

    #[test]
    fn a_tiff_with_plain_see_through_is_held_as_it_is() {
        let (w, h) = (3u32, 2u32);
        let look = Look { colors: Colors::Rgb, bits: 8, icc: None };
        let data: Vec<u8> = (0..18).map(|i| i * 10).collect();
        let alpha = vec![0, 50, 100, 150, 200, 255];
        let tiff = tiff_of(w, h, &look, &data, Some(&alpha), 300.0).unwrap();
        let imported = crate::image::import(&tiff).unwrap();
        assert!(imported.original.is_none(), "nothing lost: no original kept");
        assert_eq!(imported.data, ImageData::Pixels { width: w, height: h, look, data, alpha: Some(alpha) });
    }

    #[test]
    fn only_moving_gifs_keep_their_original() {
        use image::codecs::gif::GifEncoder;
        let frame = |v: u8| image::Frame::new(image::RgbaImage::from_pixel(4, 3, image::Rgba([v, 0, 0, 255])));
        let gif = |frames: Vec<image::Frame>| {
            let mut out = Vec::new();
            GifEncoder::new(&mut out).encode_frames(frames).unwrap();
            out
        };
        let still = crate::image::import(&gif(vec![frame(200)])).unwrap();
        assert!(still.original.is_none(), "one frame: held as its pixels");
        let moving = gif(vec![frame(200), frame(50)]);
        let imported = crate::image::import(&moving).unwrap();
        assert_eq!(imported.original.map(|o| crate::image::Original { name: String::new(), data: o }.bytes().unwrap().to_vec()), Some(moving.clone()), "frames kept in the original");
    }

    #[test]
    fn a_kept_original_is_given_back_as_it_came() {
        let bytes = vec![b'G', b'I', b'F', 1, 2, 3];
        let picture = ImageData::Pixels { width: 1, height: 1, look: Look { colors: Colors::Gray, bits: 8, icc: None }, data: vec![7], alpha: None };
        let imported = crate::image::Imported { data: picture, ppi: None, original: Some(crate::image::OriginalData::Memory(Arc::new(bytes.clone()))), extension: "gif", layers: None };
        let (doc, key) = doc_with(imported, Some("cat.gif"));
        assert_eq!(own_file(&doc, &key, 300.0).unwrap(), (bytes, "gif".to_string()));
    }
}

/// The picture formats of Export (Step 18a).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum ExportFormat {
    #[default]
    Png,
    Jpeg,
    Webp,
    Tiff,
    /// PDF for print (Step 18b): pages with bleed and crop marks.
    Pdf,
}

impl ExportFormat {
    pub const ALL: [ExportFormat; 5] = [ExportFormat::Png, ExportFormat::Jpeg, ExportFormat::Webp, ExportFormat::Tiff, ExportFormat::Pdf];

    /// A picture format (not the PDF)?
    pub fn is_picture(self) -> bool {
        self != ExportFormat::Pdf
    }

    /// The file ending.
    pub fn extension(self) -> &'static str {
        match self {
            ExportFormat::Png => "png",
            ExportFormat::Jpeg => "jpg",
            ExportFormat::Webp => "webp",
            ExportFormat::Tiff => "tif",
            ExportFormat::Pdf => "pdf",
        }
    }

    /// Can the format hold see-through parts (JPEG cannot)?
    pub fn has_see_through(self) -> bool {
        matches!(self, ExportFormat::Png | ExportFormat::Webp | ExportFormat::Tiff)
    }
}

/// A drawn picture (8-bit RGBA, see-through not multiplied in) as a file:
/// PNG, lossless WebP and TIFF keep see-through parts (left out when every
/// pixel is solid); JPEG lies them on white, packed at `quality` (1-100).
/// `ppi` is written where the format has a place for it (WebP has none).
pub fn export_file(width: u32, height: u32, rgba: &[u8], ppi: f64, format: ExportFormat, quality: u8) -> Option<Vec<u8>> {
    let n = width as usize * height as usize;
    let pixels = rgba.get(..n * 4)?.as_chunks::<4>().0;
    let solid = pixels.iter().all(|p| p[3] == 255);
    let rgb: Vec<u8> = if format == ExportFormat::Jpeg {
        // On white paper.
        pixels.iter().flat_map(|p| {
            let a = p[3] as u32;
            [0, 1, 2].map(|c| ((p[c] as u32 * a + 255 * (255 - a) + 127) / 255) as u8)
        }).collect()
    } else {
        pixels.iter().flat_map(|p| [p[0], p[1], p[2]]).collect()
    };
    let alpha: Option<Vec<u8>> = (!solid && format.has_see_through()).then(|| pixels.iter().map(|p| p[3]).collect());
    let look = Look { colors: Colors::Rgb, bits: 8, icc: None };
    match format {
        ExportFormat::Png => png_of(width, height, &look, &rgb, alpha.as_deref(), ppi),
        // Packed with Deflate (the same writer as several-page TIFFs).
        ExportFormat::Tiff => export_tiff_pages(&[(width, height, rgba[..n * 4].to_vec())], ppi),
        ExportFormat::Webp => webp_of(width, height, &look, &rgb, alpha.as_deref()),
        ExportFormat::Jpeg => {
            use image::codecs::jpeg::{JpegEncoder, PixelDensity};
            let mut out = Vec::new();
            let mut encoder = JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100));
            encoder.set_pixel_density(PixelDensity::dpi(ppi.round().clamp(1.0, 65535.0) as u16));
            encoder.encode(&rgb, width, height, image::ExtendedColorType::Rgb8).ok()?;
            Some(out)
        }
        ExportFormat::Pdf => None,
    }
}

#[cfg(test)]
mod export_tests {
    use super::*;

    #[test]
    fn every_format_reads_back_with_its_pixels() {
        // 3 x 2: a see-through pixel, the rest solid colours.
        let mut rgba = [200u8, 40, 30, 255].repeat(6);
        rgba[3] = 0;
        for format in ExportFormat::ALL.into_iter().filter(|f| f.is_picture()) {
            let file = export_file(3, 2, &rgba, 300.0, format, 95).unwrap();
            let back = image::load_from_memory(&file).unwrap().to_rgba8();
            assert_eq!(back.dimensions(), (3, 2), "{format:?}");
            let p = back.get_pixel(2, 1).0;
            if format == ExportFormat::Jpeg {
                assert!(p[0].abs_diff(200) < 12 && p[1].abs_diff(40) < 12, "{p:?}");
                assert_eq!(back.get_pixel(0, 0).0[3], 255, "JPEG has no see-through");
            } else {
                assert_eq!(p, [200, 40, 30, 255], "{format:?}");
                assert_eq!(back.get_pixel(0, 0).0[3], 0, "{format:?} keeps see-through");
            }
        }
        // Several pages in one TIFF: each page reads back, see-through kept.
        let red = [255u8, 0, 0, 255].repeat(12);
        let file = export_tiff_pages(&[(3, 2, rgba.clone()), (4, 3, red)], 150.0).unwrap();
        assert_eq!(crate::image::page_count(&file), 2);
        let mut decoder = tiff::decoder::Decoder::new(std::io::Cursor::new(file.clone())).unwrap();
        assert_eq!(decoder.dimensions().unwrap(), (3, 2));
        decoder.next_image().unwrap();
        assert_eq!(decoder.dimensions().unwrap(), (4, 3));
        let first = image::load_from_memory(&file).unwrap().to_rgba8();
        assert_eq!(first.get_pixel(0, 0).0[3], 0);
        assert_eq!(first.get_pixel(2, 1).0, [200, 40, 30, 255]);
        // A PNG says its ppi.
        let file = export_file(3, 2, &rgba, 300.0, ExportFormat::Png, 90).unwrap();
        let reader = png::Decoder::new(std::io::Cursor::new(file)).read_info().unwrap();
        assert_eq!(reader.info().pixel_dims.unwrap().xppu, 11811);
    }
}
