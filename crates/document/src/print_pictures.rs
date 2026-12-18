//! Pictures in a PDF for print (Step 20d, owner's answers of 17 Dec): the
//! pictures are prepared on a copy of the document just before it is
//! written.
//!
//! - A cropped picture (part of it hidden by its shape) keeps only the part
//!   shown, at its own pixels, lossless; the working file keeps the whole.
//! - With a chosen resolution, a picture sharper than it is brought down to
//!   exactly that many pixels per inch (lossless); softer ones are never
//!   made bigger.
//! - Everything else stays as it is: a JPEG nobody cropped stays byte for
//!   byte.
//!
//! A reworked picture is placed exactly where the part it shows lay (its
//! rectangle is given to the PDF writer by the shape's id), so nothing moves
//! by even a fraction of a pixel: the pixel count is rounded, and the
//! picture is spread over the exact place (the resolution is within one
//! pixel over the whole width of the chosen one).

use std::collections::HashMap;

use crate::image::{Colors, ImageData, Look};
use crate::model::{Document, Id, ImageMode, Object};

/// A document ready for printing, and the exact place (own space, points:
/// left, top, right, bottom) of every reworked picture, by its shape.
pub(crate) struct Prepared {
    pub doc: Document,
    pub exact: HashMap<Id, [f64; 4]>,
}

/// One shape's picture, worked out.
struct Use {
    id: Id,
    key: String,
    /// The part of the upright picture kept (pixels: left, top, right, bottom).
    part: (u32, u32, u32, u32),
    /// Its new size in pixels.
    size: (u32, u32),
    /// Where that part lies (own space, points).
    place: [f64; 4],
}

/// The document with its pictures prepared for printing `pages` (and the
/// pages sharing a spread with them, whose objects may reach over); `ppi` =
/// the chosen resolution, None = Original.
pub(crate) fn prepare(doc: &Document, pages: &[usize], ppi: Option<f64>) -> Prepared {
    let mut wanted: Vec<usize> = pages.to_vec();
    for &p in pages {
        if let Some((other, _)) = crate::pages::partner(doc, p) {
            wanted.push(other);
        }
    }
    let mut uses = Vec::new();
    for (i, page) in doc.pages.iter().enumerate() {
        if wanted.contains(&i) {
            collect(doc, &page.objects, ppi, &mut uses);
        }
    }
    let mut out = Prepared { doc: doc.clone(), exact: HashMap::new() };
    if uses.is_empty() {
        return out;
    }
    // Each different piece is made once (on several cores), then given to
    // every shape that shows it.
    let mut jobs: Vec<Job> = Vec::new();
    for u in &uses {
        let job = (u.key.clone(), u.part, u.size);
        if !jobs.contains(&job) {
            jobs.push(job);
        }
    }
    let made = make_all(doc, &jobs);
    for u in uses {
        let Some(Some(data)) = made.get(&(u.key.clone(), u.part, u.size)) else { continue };
        let key = out.doc.add_image(data.clone());
        // The new picture is plain pixels: what the original file was no
        // longer matters (nothing is attached to a PDF for print anyway).
        if let Some(object) = out.doc.find_object_mut(u.id) {
            if let Some(fill) = style_mut(object).and_then(|s| s.image.as_mut()) {
                fill.image = key;
            }
        }
        out.exact.insert(u.id, u.place);
    }
    out
}

fn style_mut(object: &mut Object) -> Option<&mut crate::model::Style> {
    use crate::model::ObjectKind;
    match &mut object.kind {
        ObjectKind::Frame(f) => Some(&mut f.style),
        ObjectKind::Rect(b) | ObjectKind::Ellipse(b) => Some(&mut b.style),
        ObjectKind::Path(p) => Some(&mut p.style),
        ObjectKind::Group(_) | ObjectKind::Text(_) => None,
    }
}

/// The shapes with a picture that needs reworking (hidden ones are not
/// printed).
fn collect(doc: &Document, objects: &[Object], ppi: Option<f64>, out: &mut Vec<Use>) {
    for o in objects.iter().filter(|o| !o.hidden) {
        if let Some(u) = rework(doc, o, ppi) {
            out.push(u);
        }
        collect(doc, o.children(), ppi, out);
    }
}

/// What a shape's picture becomes, or None when it stays as it is.
fn rework(doc: &Document, object: &Object, ppi: Option<f64>) -> Option<Use> {
    let fill = crate::model::style_of(&object.kind)?.image.as_ref()?;
    let data = doc.image_data.get(&fill.image)?;
    let (iw, ih) = data.shown_size();
    let b = crate::turn::own_box(&object.kind)?;
    let b = [b.left.to_pt(), b.top.to_pt(), b.right.to_pt(), b.bottom.to_pt()];
    let rect = crate::image::placement(fill, (iw, ih), b);
    let (rw, rh) = (rect[2] - rect[0], rect[3] - rect[1]);
    if rw <= 0.0 || rh <= 0.0 || iw == 0 || ih == 0 {
        return None;
    }
    // The part shown: where the picture and the shape's box overlap, in
    // whole pixels (outward; a hundredth of a pixel counts as the edge).
    // Tiles repeat the whole picture.
    let part = if fill.mode == ImageMode::Tile {
        (0, 0, iw, ih)
    } else {
        let u = |x: f64| (x - rect[0]) / rw * iw as f64;
        let v = |y: f64| (y - rect[1]) / rh * ih as f64;
        let down = |p: f64, n: u32| ((p + 0.01).floor().max(0.0) as u32).min(n);
        let up = |p: f64, n: u32| ((p - 0.01).ceil().max(0.0) as u32).min(n);
        let (l, t) = (down(u(b[0].max(rect[0])), iw), down(v(b[1].max(rect[1])), ih));
        let (r, bt) = (up(u(b[2].min(rect[2])), iw), up(v(b[3].min(rect[3])), ih));
        if r <= l || bt <= t {
            // Nothing of it shows: left as it is (it is clipped away).
            return None;
        }
        (l, t, r, bt)
    };
    let (cw, ch) = (part.2 - part.0, part.3 - part.1);
    // Its resolution on paper (the picture is never stretched: one ppi).
    let own_ppi = iw as f64 / (rw / 72.0);
    let size = match ppi {
        Some(target) if target > 0.0 && own_ppi > target => {
            let k = target / own_ppi;
            (((cw as f64 * k).round() as u32).clamp(1, cw), ((ch as f64 * k).round() as u32).clamp(1, ch))
        }
        _ => (cw, ch),
    };
    if part == (0, 0, iw, ih) && size == (cw, ch) {
        return None;
    }
    let place = if fill.mode == ImageMode::Tile {
        rect
    } else {
        let x = |p: u32| rect[0] + p as f64 / iw as f64 * rw;
        let y = |p: u32| rect[1] + p as f64 / ih as f64 * rh;
        [x(part.0), y(part.1), x(part.2), y(part.3)]
    };
    Some(Use { id: object.id, key: fill.image.clone(), part, size, place })
}

type Job = (String, (u32, u32, u32, u32), (u32, u32));

/// Every piece made, on up to 4 cores.
fn make_all(doc: &Document, jobs: &[Job]) -> HashMap<Job, Option<ImageData>> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 4).min(jobs.len().max(1));
    let next = AtomicUsize::new(0);
    let out = std::sync::Mutex::new(HashMap::new());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(job) = jobs.get(i) else { break };
                let made = doc.image_data.get(&job.0).and_then(|d| reworked(d, job.1, job.2));
                if let Ok(mut out) = out.lock() {
                    out.insert(job.clone(), made);
                }
            });
        }
    });
    out.into_inner().unwrap_or_default()
}

/// The part `part` (upright pixels) of a picture at `size` pixels, as
/// lossless pixels: colours, bits, profile and see-through kept (a palette
/// or fewer than 8 bits become 8-bit colours or gray when made smaller:
/// averaged pixels need in-between values).
pub fn reworked(data: &ImageData, part: (u32, u32, u32, u32), size: (u32, u32)) -> Option<ImageData> {
    let data = data.in_memory()?;
    let (sw, sh) = data.shown_size();
    let (l, t, r, b) = part;
    if r > sw || b > sh || r <= l || b <= t || size.0 == 0 || size.1 == 0 {
        return None;
    }
    let (look, pixels, alpha) = crate::picture_file::upright_pixels(&data)?;
    let alpha_look = Look { colors: Colors::Gray, bits: look.alpha_bits(), icc: None };
    let (cw, ch) = (r - l, b - t);
    let (mut look, mut pixels, mut alpha) = if part == (0, 0, sw, sh) {
        (look, pixels, alpha)
    } else {
        let cut = crate::picture_file::crop(&look, sw, &pixels, part);
        let cut_alpha = alpha.as_deref().map(|a| crate::picture_file::crop(&alpha_look, sw, a, part));
        (look, cut, cut_alpha)
    };
    if size != (cw, ch) {
        // Averaging needs whole bytes per value and real colours.
        if look.bits < 8 || matches!(look.colors, Colors::Indexed(_)) {
            let (channels, eight) = crate::image::to_screen(&look, cw, ch, &pixels)?;
            look = Look { colors: if channels == 1 { Colors::Gray } else { Colors::Rgb }, bits: 8, icc: look.icc.clone() };
            pixels = eight;
        }
        let (p, a) = shrink(cw, ch, look.colors.channels() as usize, look.bits == 16, &pixels, alpha.as_deref(), size);
        pixels = p;
        alpha = a;
    }
    Some(ImageData::Pixels { width: size.0, height: size.1, look, data: pixels, alpha })
}

/// For each new pixel along one side: the old pixels it covers and how much
/// of each (the weights add up to 1).
fn spans(from: u32, to: u32) -> Vec<Vec<(usize, f64)>> {
    let k = from as f64 / to as f64;
    (0..to)
        .map(|d| {
            let (start, end) = (d as f64 * k, (d + 1) as f64 * k);
            let mut out = Vec::new();
            let mut s = start.floor() as usize;
            while (s as f64) < end && s < from as usize {
                let w = end.min(s as f64 + 1.0) - start.max(s as f64);
                if w > 1e-12 {
                    out.push((s, w / k));
                }
                s += 1;
            }
            out
        })
        .collect()
}

/// Pixels made smaller by averaging (each new pixel = the average of the
/// area it covers, partly covered old pixels counting in part). `n` values
/// per pixel, 8 or 16 bits (high byte first); see-through pixels count by
/// how solid they are, so clear areas do not darken the edges.
fn shrink(w: u32, h: u32, n: usize, wide: bool, data: &[u8], alpha: Option<&[u8]>, (nw, nh): (u32, u32)) -> (Vec<u8>, Option<Vec<u8>>) {
    let max = if wide { 65535.0 } else { 255.0 };
    let bytes = if wide { 2 } else { 1 };
    let read = |buf: &[u8], i: usize| -> f64 {
        if wide { u16::from_be_bytes([buf[i * 2], buf[i * 2 + 1]]) as f64 } else { buf[i] as f64 }
    };
    let xs = spans(w, nw);
    let ys = spans(h, nh);
    let mut out = Vec::with_capacity(nw as usize * nh as usize * n * bytes);
    let mut out_alpha = alpha.map(|_| Vec::with_capacity(nw as usize * nh as usize * bytes));
    let mut acc = vec![0.0f64; nw as usize * (n + 1)];
    let put = |v: f64, to: &mut Vec<u8>| {
        let v = v.round().clamp(0.0, max);
        if wide {
            to.extend_from_slice(&(v as u16).to_be_bytes());
        } else {
            to.push(v as u8);
        }
    };
    for row in &ys {
        acc.iter_mut().for_each(|v| *v = 0.0);
        for &(sy, wy) in row {
            let line = sy * w as usize;
            for (dx, col) in xs.iter().enumerate() {
                let a = &mut acc[dx * (n + 1)..(dx + 1) * (n + 1)];
                for &(sx, wx) in col {
                    let i = line + sx;
                    let weight = wx * wy;
                    let solid = alpha.map_or(1.0, |al| read(al, i) / max);
                    let ws = weight * solid;
                    for (c, sum) in a[..n].iter_mut().enumerate() {
                        *sum += read(data, i * n + c) * ws;
                    }
                    a[n] += ws;
                }
            }
        }
        for dx in 0..nw as usize {
            let a = &acc[dx * (n + 1)..(dx + 1) * (n + 1)];
            let solid = a[n];
            for &v in &a[..n] {
                put(if solid > 1e-12 { v / solid } else { 0.0 }, &mut out);
            }
            if let Some(oa) = out_alpha.as_mut() {
                put(solid * max, oa);
            }
        }
    }
    (out, out_alpha)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BoxShape, ImageFill, Object, ObjectKind, Style};
    use crate::units::Length;

    /// A 400 x 200 RGB picture: left half red, right half blue.
    fn halves() -> ImageData {
        let mut data = Vec::new();
        for _y in 0..200 {
            for x in 0..400 {
                data.extend_from_slice(if x < 200 { &[255, 0, 0] } else { &[0, 0, 255] });
            }
        }
        ImageData::Pixels { width: 400, height: 200, look: Look { colors: Colors::Rgb, bits: 8, icc: None }, data, alpha: None }
    }

    /// A document with one rectangle w x h mm filled with `data` (mode Fill).
    fn with_picture(data: ImageData, w: f64, h: f64, mode: ImageMode) -> (Document, Id) {
        let mut doc = Document::new();
        doc.add_page(Length::from_mm(210.0), Length::from_mm(297.0));
        let key = doc.add_image(data);
        let style = Style { fill: None, stroke: None, image: Some(ImageFill { image: key, mode, crop: None, tile_width: None }) };
        let shape = BoxShape { x: Length::from_mm(10.0), y: Length::from_mm(10.0), width: Length::from_mm(w), height: Length::from_mm(h), corner: Default::default(), style, turn: Default::default() };
        let id = doc.new_id();
        doc.pages[0].objects.push(Object::new(id, ObjectKind::Rect(shape)));
        (doc, id)
    }

    fn picture_of(p: &Prepared, id: Id) -> (u32, u32) {
        let o = p.doc.find_object(id).unwrap();
        let key = &crate::model::style_of(&o.kind).unwrap().image.as_ref().unwrap().image;
        p.doc.image_data[key].shown_size()
    }

    #[test]
    fn sharper_pictures_come_down_to_the_chosen_ppi_and_softer_ones_stay() {
        // 400 px over 2 inches (50.8 mm) = 200 ppi.
        let (doc, id) = with_picture(halves(), 50.8, 25.4, ImageMode::Fill);
        let key = crate::model::style_of(&doc.find_object(id).unwrap().kind).unwrap().image.clone().unwrap().image;
        // 150 ppi: 300 x 150 px, placed exactly where the picture was.
        let p = prepare(&doc, &[0], Some(150.0));
        assert_eq!(picture_of(&p, id), (300, 150));
        let place = p.exact[&id];
        let mm = |v: f64| v / 72.0 * 25.4;
        assert!((mm(place[0]) - 10.0).abs() < 1e-9 && (mm(place[2]) - 60.8).abs() < 1e-9, "{place:?}");
        // The colours are averaged, the halves stay clean (lossless).
        let ImageData::Pixels { data, look, .. } = &p.doc.image_data[&crate::model::style_of(&p.doc.find_object(id).unwrap().kind).unwrap().image.as_ref().unwrap().image].as_ref().clone() else { panic!() };
        assert_eq!((look.bits, look.colors.channels()), (8, 3));
        assert_eq!(&data[0..3], &[255, 0, 0]);
        assert_eq!(&data[(299) * 3..300 * 3], &[0, 0, 255]);
        // 300 ppi or Original: softer than that, nothing changes (the very
        // same picture: a JPEG would stay byte for byte).
        for ppi in [Some(300.0), Some(200.0), None] {
            let p = prepare(&doc, &[0], ppi);
            assert!(p.exact.is_empty(), "{ppi:?}");
            assert_eq!(crate::model::style_of(&p.doc.find_object(id).unwrap().kind).unwrap().image.as_ref().unwrap().image, key);
        }
    }

    #[test]
    fn a_cropped_picture_keeps_only_the_part_shown() {
        // A 400 x 200 picture filling a square: the box shows the middle 200 x 200.
        let (doc, id) = with_picture(halves(), 50.0, 50.0, ImageMode::Fill);
        let p = prepare(&doc, &[0], None);
        assert_eq!(picture_of(&p, id), (200, 200), "Original: the part shown, own pixels");
        let place = p.exact[&id];
        let mm = |v: f64| v / 72.0 * 25.4;
        assert!((mm(place[0]) - 10.0).abs() < 1e-9 && (mm(place[2]) - 60.0).abs() < 1e-9, "{place:?}");
        // At 100 ppi too: 200 px over 50 mm (101.6 ppi) -> 197 px.
        let p = prepare(&doc, &[0], Some(100.0));
        assert_eq!(picture_of(&p, id), (197, 197));
        // Only the pages printed are touched.
        let mut two = doc.clone();
        two.add_page(Length::from_mm(100.0), Length::from_mm(100.0));
        assert!(prepare(&two, &[1], Some(100.0)).exact.is_empty());
    }

    #[test]
    fn see_through_edges_and_sixteen_bits_survive_shrinking() {
        // 16-bit gray with see-through: left half clear black, right half solid white.
        let (mut data, mut alpha) = (Vec::new(), Vec::new());
        for _y in 0..4 {
            for x in 0..4u32 {
                data.extend_from_slice(&(if x < 2 { 0u16 } else { 65535 }).to_be_bytes());
                alpha.extend_from_slice(&(if x < 2 { 0u16 } else { 65535 }).to_be_bytes());
            }
        }
        let pic = ImageData::Pixels { width: 4, height: 4, look: Look { colors: Colors::Gray, bits: 16, icc: None }, data, alpha: Some(alpha) };
        let out = reworked(&pic, (0, 0, 4, 4), (1, 1)).unwrap();
        let ImageData::Pixels { data, alpha, look, .. } = out else { panic!() };
        assert_eq!(look.bits, 16);
        // The colour comes only from the solid half (white), half solid.
        assert_eq!(data, 65535u16.to_be_bytes().to_vec());
        assert_eq!(alpha.unwrap(), 32768u16.to_be_bytes().to_vec());
    }

    #[test]
    fn an_uncropped_jpeg_stays_byte_for_byte_and_a_cropped_one_becomes_lossless() {
        let jpeg = crate::image::tests::jpeg(400, 200);
        let data = crate::image::import(&jpeg).unwrap().data;
        let has = |pdf: &[u8], what: &[u8]| pdf.windows(what.len()).any(|w| w == what);
        // Fit: the whole picture shows (Original and 300 ppi keep the JPEG:
        // 400 px over 100 mm = 101.6 ppi).
        let (doc, _) = with_picture(data.clone(), 100.0, 100.0, ImageMode::Fit);
        for ppi in [None, Some(300.0)] {
            let options = crate::pdf::PrintOptions { picture_ppi: ppi, ..Default::default() };
            let pdf = crate::pdf::print_pdf(&doc, &[0], &options).unwrap();
            assert!(has(&pdf, &jpeg), "the JPEG's own bytes are in the PDF ({ppi:?})");
        }
        // Fill: the square box cuts the sides off: lossless pixels, 200 x 200.
        let (doc, _) = with_picture(data, 100.0, 100.0, ImageMode::Fill);
        let pdf = crate::pdf::print_pdf(&doc, &[0], &Default::default()).unwrap();
        assert!(!has(&pdf, b"DCTDecode") && !has(&pdf, &jpeg[..200]));
        let back = lopdf::Document::load_mem(&pdf).unwrap();
        let sizes: Vec<(i64, i64)> = back
            .objects
            .values()
            .filter_map(|o| o.as_stream().ok())
            .filter(|s| s.dict.get(b"Subtype").and_then(|v| v.as_name()).ok() == Some(b"Image".as_slice()))
            .map(|s| (s.dict.get(b"Width").unwrap().as_i64().unwrap(), s.dict.get(b"Height").unwrap().as_i64().unwrap()))
            .collect();
        assert_eq!(sizes, vec![(200, 200)]);
    }
}
