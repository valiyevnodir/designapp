//! Pictures in a PDF for print (Step 20d, owner's answers of 17 Dec): the
//! pictures are prepared on a copy of the document just before it is
//! written.
//!
//! - A cropped picture (part of it hidden by its shape or the sheet's
//!   edge) is kept whole, the rest hidden (the default), or with
//!   `cut_pictures` (owner, 20 Dec: one switch for every picture) keeps only
//!   the part shown, 2 mm (at least 2 pixels) more under the edges: lossless pixels at its own
//!   pixels, or a JPEG cut without loss on its own 8/16-pixel grid
//!   (`jpeg_cut`; up to 15 more pixels kept and hidden at its left and top).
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

use crate::clear::ClearColor;
use crate::image::{Colors, ImageData, Look};
use crate::bounds::Bounds;
use crate::model::{Document, Id, ImageMode, Object};
use crate::units::Length;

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
    /// Its background, taken out in the new picture itself (programs like
    /// Scribus misplace a see-through channel that stands beside it).
    clear: Option<ClearColor>,
    /// The part of the upright picture kept (pixels: left, top, right, bottom).
    part: (u32, u32, u32, u32),
    /// Its new size in pixels.
    size: (u32, u32),
    /// A JPEG cut without loss (on its grid) instead of made into pixels.
    cut: bool,
    /// Where the whole picture lies (own space, points), its upright size,
    /// and whether it is tiled.
    rect: [f64; 4],
    shown: (u32, u32),
    tile: bool,
}

impl Use {
    /// Where `part` of the picture lies (own space, points).
    fn place(&self, part: (u32, u32, u32, u32)) -> [f64; 4] {
        if self.tile {
            return self.rect;
        }
        let (iw, ih) = self.shown;
        let (rw, rh) = (self.rect[2] - self.rect[0], self.rect[3] - self.rect[1]);
        let x = |p: u32| self.rect[0] + p as f64 / iw as f64 * rw;
        let y = |p: u32| self.rect[1] + p as f64 / ih as f64 * rh;
        [x(part.0), y(part.1), x(part.2), y(part.3)]
    }
}

/// The document with its pictures prepared for printing `pages` (and the
/// pages sharing a spread with them, whose objects may reach over); `ppi` =
/// the chosen resolution, None = Original; `cut_pictures` = cropped JPEGs cut
/// on their grid (else kept whole, the rest hidden); `page_only` = the
/// sheets carry no bleed (File > Print).
///
/// What lies wholly outside every printed sheet (page + bleed) is left out,
/// and a picture's part shown is also cut at the sheet's edge (owner, 19 Dec:
/// other programs, Scribus too, show what the sheet's edge hides).
///
/// `spill`: where pictures made anew wait, and whether to pack them there.
pub(crate) fn prepare(doc: &Document, pages: &[usize], ppi: Option<f64>, cut_pictures: bool, page_only: bool, spill: Option<(&crate::spill::Spill, bool)>) -> Prepared {
    let areas = printed_areas(doc, pages, page_only);
    let mut out = Prepared { doc: doc.clone(), exact: HashMap::new() };
    for (&i, area) in &areas {
        let area = Bounds { left: Length::from_pt(area[0]), top: Length::from_pt(area[1]), right: Length::from_pt(area[2]), bottom: Length::from_pt(area[3]) };
        prune(&mut out.doc.pages[i].objects, &area);
    }
    let mut uses = Vec::new();
    let mut drops = Vec::new();
    for (&i, area) in &areas {
        collect(&out.doc, &out.doc.pages[i].objects, *area, ppi, cut_pictures, &mut uses, &mut drops);
    }
    // Pictures nothing of which shows (only the outline reaches the sheet).
    for id in drops {
        if let Some(object) = out.doc.find_object_mut(id) {
            if let Some(style) = style_mut(object) {
                style.image = None;
            }
        }
    }
    if uses.is_empty() {
        return out;
    }
    // Each different piece is made once (on several cores), then given to
    // every shape that shows it.
    let mut jobs: Vec<Job> = Vec::new();
    for u in &uses {
        let job = (u.key.clone(), u.part, u.size, u.cut, u.clear);
        if !jobs.contains(&job) {
            jobs.push(job);
        }
    }
    let made = make_all(doc, &jobs, spill);
    for u in uses {
        let Some(Some((data, part))) = made.get(&(u.key.clone(), u.part, u.size, u.cut, u.clear)) else { continue };
        let key = out.doc.add_image(data.clone());
        // The new picture is plain pixels: what the original file was no
        // longer matters (nothing is attached to a PDF for print anyway).
        if let Some(object) = out.doc.find_object_mut(u.id) {
            if let Some(fill) = style_mut(object).and_then(|s| s.image.as_mut()) {
                fill.image = key;
                fill.clear = None;
            }
        }
        out.exact.insert(u.id, u.place(*part));
    }
    out
}

/// For every page whose objects get printed: the area of the printed sheets
/// they can show on (page positions, points: left, top, right, bottom): its
/// own page + bleed if printed, and the spread partner's if that is printed
/// (one box round both).
fn printed_areas(doc: &Document, pages: &[usize], page_only: bool) -> HashMap<usize, [f64; 4]> {
    let sheet = |p: usize| {
        let b = if page_only { crate::aids::Sides::default() } else { crate::aids::print_bleed(doc, p) };
        let page = &doc.pages[p];
        [-b.left.to_pt(), -b.top.to_pt(), (page.width + b.right).to_pt(), (page.height + b.bottom).to_pt()]
    };
    let mut areas: HashMap<usize, [f64; 4]> = HashMap::new();
    let mut add = |p: usize, a: [f64; 4]| {
        let e = areas.entry(p).or_insert(a);
        *e = [e[0].min(a[0]), e[1].min(a[1]), e[2].max(a[2]), e[3].max(a[3])];
    };
    for &p in pages.iter().filter(|&&p| p < doc.pages.len()) {
        let s = sheet(p);
        add(p, s);
        // The partner's objects are moved by `dx` onto this page.
        if let Some((other, dx)) = crate::pages::partner(doc, p) {
            let d = dx.to_pt();
            add(other, [s[0] - d, s[1], s[2] - d, s[3]]);
        }
    }
    areas
}

/// Leave out every object (also inside groups and frames) that lies wholly
/// outside `area`.
fn prune(objects: &mut Vec<Object>, area: &Bounds) {
    objects.retain(|o| crate::pdf::painted_extent(o).is_some_and(|b| crate::pdf::overlaps(&b, area)));
    for o in objects.iter_mut() {
        if let Some(children) = o.children_mut() {
            prune(children, area);
        }
    }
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

/// The shapes with a picture that needs reworking, and those whose picture
/// shows nowhere (hidden ones are not printed).
fn collect(doc: &Document, objects: &[Object], area: [f64; 4], ppi: Option<f64>, cut_pictures: bool, out: &mut Vec<Use>, drops: &mut Vec<Id>) {
    for o in objects.iter().filter(|o| !o.hidden) {
        match rework(doc, o, area, ppi, cut_pictures) {
            Some(Rework::Use(u)) => out.push(u),
            Some(Rework::Drop) => drops.push(o.id),
            None => {}
        }
        collect(doc, o.children(), area, ppi, cut_pictures, out, drops);
    }
}

/// How far a cut picture still runs past the edge that hides it (owner,
/// 20 Dec: 2 mm, and never less than `EDGE_OVERLAP_PIXELS` of its own
/// pixels, for viewers that smooth pictures with their neighbours).
const EDGE_OVERLAP_PT: f64 = 2.0 * 72.0 / 25.4;
const EDGE_OVERLAP_PIXELS: f64 = 2.0;

/// A picture to make anew, or one to leave out.
enum Rework {
    Use(Use),
    Drop,
}

/// `area` (page positions, points) in the shape's own upright space: the box
/// round it there.
fn own_area(kind: &crate::model::ObjectKind, area: [f64; 4]) -> [f64; 4] {
    let Some(m) = crate::turn::matrix_pt(kind) else { return area };
    let back = m.inverse();
    let corners = [(area[0], area[1]), (area[2], area[1]), (area[2], area[3]), (area[0], area[3])].map(|(x, y)| back * kurbo::Point::new(x, y));
    let xs = corners.map(|p| p.x);
    let ys = corners.map(|p| p.y);
    let min = |v: [f64; 4]| v.into_iter().fold(f64::INFINITY, f64::min);
    let max = |v: [f64; 4]| v.into_iter().fold(f64::NEG_INFINITY, f64::max);
    [min(xs), min(ys), max(xs), max(ys)]
}

/// What a shape's picture becomes, or None when it stays as it is.
fn rework(doc: &Document, object: &Object, area: [f64; 4], ppi: Option<f64>, cut_pictures: bool) -> Option<Rework> {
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
    // The part shown: where the picture, the shape's box and the printed
    // sheet overlap, in whole pixels (outward; a hundredth of a pixel counts
    // as the edge). Tiles repeat the whole picture.
    // Both grown a little, so the picture still runs under the shape's and
    // the sheet's edges (a picture ending exactly on an edge can leave the
    // edge pixel empty in some programs, Ghostscript too).
    let g = EDGE_OVERLAP_PT.max(EDGE_OVERLAP_PIXELS * rw / iw as f64);
    let a = own_area(&object.kind, [area[0] - g, area[1] - g, area[2] + g, area[3] + g]);
    let b = [(b[0] - g).max(a[0]), (b[1] - g).max(a[1]), (b[2] + g).min(a[2]), (b[3] + g).min(a[3])];
    if b[2] <= b[0] || b[3] <= b[1] {
        return Some(Rework::Drop);
    }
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
            // Nothing of it shows.
            return Some(Rework::Drop);
        }
        (l, t, r, bt)
    };
    // Not cutting (owner, 20 Dec: one switch for every picture): the whole
    // picture stays, the rest hidden by the shape and the sheet's edge.
    let part = if cut_pictures { part } else { (0, 0, iw, ih) };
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
    if part == (0, 0, iw, ih) && size == (cw, ch) && fill.clear.is_none() {
        return None;
    }
    // A cropped JPEG at its own pixels stays a JPEG: whole (nothing to do)
    // or cut on its grid.
    let jpeg = matches!(data.as_ref(), ImageData::Jpeg { .. }) || matches!(data.as_ref(), ImageData::InFile(f) if matches!(f.form, crate::image::InFileForm::Jpeg { .. }));
    let cut = jpeg && size == (cw, ch) && fill.clear.is_none();
    Some(Rework::Use(Use { id: object.id, key: fill.image.clone(), clear: fill.clear, part, size, cut, rect, shown: (iw, ih), tile: fill.mode == ImageMode::Tile }))
}

/// A piece to make: the picture, the part, the new size, cut as a JPEG.
type Job = (String, (u32, u32, u32, u32), (u32, u32), bool, Option<ClearColor>);

/// Every piece made, on up to 4 cores.
fn make_all(doc: &Document, jobs: &[Job], spill: Option<(&crate::spill::Spill, bool)>) -> HashMap<Job, Option<(ImageData, crate::jpeg_cut::Part)>> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 4).min(jobs.len().max(1));
    let next = AtomicUsize::new(0);
    let out = std::sync::Mutex::new(HashMap::new());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(job) = jobs.get(i) else { break };
                let made = doc.image_data.get(&job.0).and_then(|d| if job.3 { jpeg_part(d, job.1) } else { reworked(d, job.4.map(|c| (job.0.as_str(), c)), job.1, job.2).map(|r| (r, job.1)) });
                let made = match spill {
                    Some((spill, pack)) => made.map(|(data, part)| (spill.keep(data, pack), part)),
                    None => made,
                };
                if let Ok(mut out) = out.lock() {
                    out.insert(job.clone(), made);
                }
            });
        }
    });
    out.into_inner().unwrap_or_default()
}

/// The part `part` (upright pixels) of a JPEG cut without loss on its grid:
/// the new JPEG and the upright part it really holds (None when it cannot be
/// cut, or nothing would be cut away: then it stays whole).
pub fn jpeg_part(data: &ImageData, part: (u32, u32, u32, u32)) -> Option<(ImageData, (u32, u32, u32, u32))> {
    let data = data.in_memory()?;
    let ImageData::Jpeg { bytes, width, height, components, orientation } = data.as_ref() else { return None };
    let stored = crate::jpeg_cut::shown_to_stored(*orientation, (*width, *height), part);
    let (cut, kept) = crate::jpeg_cut::cut(bytes, stored, false)?;
    if kept == (0, 0, *width, *height) {
        return None;
    }
    let shown = crate::jpeg_cut::stored_to_shown(*orientation, (*width, *height), kept);
    let new = ImageData::Jpeg { bytes: cut, width: kept.2 - kept.0, height: kept.3 - kept.1, components: *components, orientation: *orientation };
    Some((new, shown))
}

/// The part `part` (upright pixels) of a picture at `size` pixels, as
/// lossless pixels: colours, bits, profile and see-through kept (a palette
/// or fewer than 8 bits become 8-bit colours or gray when made smaller:
/// averaged pixels need in-between values). `clear`: with this background
/// taken out (and the picture's key).
pub fn reworked(data: &ImageData, clear: Option<(&str, ClearColor)>, part: (u32, u32, u32, u32), size: (u32, u32)) -> Option<ImageData> {
    let gone = match &clear {
        Some((key, c)) => Some(crate::clear::mask(key, data, c)?),
        None => None,
    };
    let data = data.in_memory()?;
    let (sw, sh) = data.shown_size();
    let (l, t, r, b) = part;
    if r > sw || b > sh || r <= l || b <= t || size.0 == 0 || size.1 == 0 {
        return None;
    }
    let (look, pixels, mut alpha) = crate::picture_file::upright_pixels(&data)?;
    if let Some(gone) = gone {
        let gone = crate::picture_file::turn_upright(&gone.solid, gone.width, gone.height, 1, data.orientation());
        // (A 16-bit picture has a 16-bit channel.)
        alpha = Some(match (alpha, look.alpha_bits()) {
            (None, 16) => gone.iter().flat_map(|g| [*g, *g]).collect(),
            (None, _) => gone,
            (Some(own), 16) => own.as_chunks::<2>().0.iter().zip(&gone).flat_map(|(a, g)| ((u16::from_be_bytes(*a) as u32 * *g as u32 / 255) as u16).to_be_bytes()).collect(),
            (Some(own), _) => own.iter().zip(&gone).map(|(a, g)| (*a as u32 * *g as u32 / 255) as u8).collect(),
        });
    }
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
        let style = Style { fill: None, stroke: None, image: Some(ImageFill { image: key, mode, crop: None, tile_width: None, clear: None }) };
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
    fn a_see_through_background_becomes_part_of_the_picture() {
        use crate::model::{BoxShape, Color, ImageFill, ObjectKind, Style};
        // CMYK, so nothing may turn into screen colours on the way: paper
        // white around one full cyan pixel block.
        let mut data = Vec::new();
        for y in 0..20 {
            for x in 0..20 {
                data.extend_from_slice(if (5..15).contains(&x) && (5..15).contains(&y) { &[255, 0, 0, 0] } else { &[0, 0, 0, 0] });
            }
        }
        let mut doc = Document::new();
        doc.add_page(Length::from_mm(100.0), Length::from_mm(100.0));
        let image = doc.add_image(ImageData::Pixels { width: 20, height: 20, look: Look { colors: Colors::Cmyk, bits: 8, icc: None }, data: data.clone(), alpha: None });
        let clear = Some(ClearColor { color: Color { r: 255, g: 255, b: 255 }, near: 10, everywhere: false });
        let style = Style { fill: None, stroke: None, image: Some(ImageFill { image, mode: ImageMode::Fill, crop: None, tile_width: None, clear }) };
        let at = Length::from_mm(20.0);
        let id = doc.new_id();
        doc.pages[0].objects.push(Object::new(id, ObjectKind::Rect(BoxShape { x: at, y: at, width: at, height: at, corner: Default::default(), style, turn: Default::default() })));
        let p = prepare(&doc, &[0], None, false, false, None);
        let fill = crate::model::style_of(&p.doc.find_object(id).unwrap().kind).unwrap().image.clone().unwrap();
        assert_eq!(fill.clear, None);
        let ImageData::Pixels { look, data: made, alpha, .. } = p.doc.image_data[&fill.image].as_ref() else { panic!() };
        assert!(look.colors == Colors::Cmyk && *made == data, "its own colours, untouched");
        let alpha = alpha.as_ref().unwrap();
        assert_eq!((alpha[0], alpha[10 * 20 + 10]), (0, 255));
    }

    #[test]
    fn sharper_pictures_come_down_to_the_chosen_ppi_and_softer_ones_stay() {
        // 400 px over 2 inches (50.8 mm) = 200 ppi.
        let (doc, id) = with_picture(halves(), 50.8, 25.4, ImageMode::Fill);
        let key = crate::model::style_of(&doc.find_object(id).unwrap().kind).unwrap().image.clone().unwrap().image;
        // 150 ppi: 300 x 150 px, placed exactly where the picture was.
        let p = prepare(&doc, &[0], Some(150.0), false, false, None);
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
            let p = prepare(&doc, &[0], ppi, false, false, None);
            assert!(p.exact.is_empty(), "{ppi:?}");
            assert_eq!(crate::model::style_of(&p.doc.find_object(id).unwrap().kind).unwrap().image.as_ref().unwrap().image, key);
        }
    }

    #[test]
    fn a_cropped_picture_keeps_only_the_part_shown() {
        // A 400 x 200 picture filling a square: the box shows the middle 200 x 200,
        // kept with 2 mm (8 px) more on each side, under the box's edge.
        let (doc, id) = with_picture(halves(), 50.0, 50.0, ImageMode::Fill);
        let p = prepare(&doc, &[0], None, true, false, None);
        assert_eq!(picture_of(&p, id), (216, 200), "Original: the part shown, own pixels");
        assert!(prepare(&doc, &[0], None, false, false, None).exact.is_empty(), "not cutting: kept whole");
        let place = p.exact[&id];
        let mm = |v: f64| v / 72.0 * 25.4;
        assert!((mm(place[0]) - 8.0).abs() < 1e-9 && (mm(place[2]) - 62.0).abs() < 1e-9, "{place:?}");
        // At 100 ppi too: 101.6 ppi -> 216 x 200 px x 100/101.6.
        let p = prepare(&doc, &[0], Some(100.0), true, false, None);
        assert_eq!(picture_of(&p, id), (213, 197));
        // Only the pages printed are touched.
        let mut two = doc.clone();
        two.add_page(Length::from_mm(100.0), Length::from_mm(100.0));
        assert!(prepare(&two, &[1], Some(100.0), true, false, None).exact.is_empty());
    }

    #[test]
    fn what_lies_outside_the_sheet_is_left_out_and_pictures_are_cut_at_its_edge() {
        // 400 px over 100 mm, from x 160 mm on a 210 mm page: half of it on the page.
        let (mut doc, id) = with_picture(halves(), 100.0, 50.0, ImageMode::Fit);
        if let ObjectKind::Rect(b) = &mut doc.pages[0].objects[0].kind {
            b.x = Length::from_mm(160.0);
        }
        let mut outside = doc.pages[0].objects[0].clone();
        outside.id = doc.new_id();
        if let ObjectKind::Rect(b) = &mut outside.kind {
            b.x = Length::from_mm(300.0);
        }
        let gone = outside.id;
        doc.pages[0].objects.push(outside);
        // File > Print: the page only.
        let p = prepare(&doc, &[0], None, true, true, None);
        assert!(p.doc.find_object(gone).is_none(), "wholly outside: left out");
        // 2 mm past it too: 50 + 2 mm = 208 px.
        assert_eq!(picture_of(&p, id), (208, 200), "cut at the page's edge");
        // Export for print: up to the bleed (3 mm = 12 px more).
        doc.bleed = crate::model::Margins::all(Length::from_mm(3.0));
        let p = prepare(&doc, &[0], None, true, false, None);
        assert_eq!(picture_of(&p, id), (220, 200));
        assert!(p.doc.find_object(gone).is_none());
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
        let out = reworked(&pic, None, (0, 0, 4, 4), (1, 1)).unwrap();
        let ImageData::Pixels { data, alpha, look, .. } = out else { panic!() };
        assert_eq!(look.bits, 16);
        // The colour comes only from the solid half (white), half solid.
        assert_eq!(data, 65535u16.to_be_bytes().to_vec());
        assert_eq!(alpha.unwrap(), 32768u16.to_be_bytes().to_vec());
    }

    #[test]
    fn jpegs_stay_jpegs_whole_or_cut_on_their_grid() {
        let jpeg = crate::image::tests::jpeg(400, 200);
        let data = crate::image::import(&jpeg).unwrap().data;
        let has = |pdf: &[u8], what: &[u8]| pdf.windows(what.len()).any(|w| w == what);
        let images = |pdf: &[u8]| -> Vec<(i64, i64, bool)> {
            let back = lopdf::Document::load_mem(pdf).unwrap();
            back.objects
                .values()
                .filter_map(|o| o.as_stream().ok())
                .filter(|s| s.dict.get(b"Subtype").and_then(|v| v.as_name()).ok() == Some(b"Image".as_slice()))
                .map(|s| {
                    let n = |k: &[u8]| s.dict.get(k).unwrap().as_i64().unwrap();
                    let dct = s.dict.get(b"Filter").and_then(|v| v.as_name()).ok() == Some(b"DCTDecode".as_slice());
                    (n(b"Width"), n(b"Height"), dct)
                })
                .collect()
        };
        // Fit: the whole picture shows: the JPEG's own bytes.
        let (doc, _) = with_picture(data.clone(), 100.0, 100.0, ImageMode::Fit);
        for ppi in [None, Some(300.0)] {
            let options = crate::pdf::PrintOptions { picture_ppi: ppi, ..Default::default() };
            assert!(has(&crate::pdf::print_pdf(&doc, &[0], &options).unwrap(), &jpeg), "{ppi:?}");
        }
        // Fill in a square: the middle 200 x 200 shows. By default the whole
        // JPEG stays (the rest hidden by the shape).
        let (doc, id) = with_picture(data, 100.0, 100.0, ImageMode::Fill);
        let pdf = crate::pdf::print_pdf(&doc, &[0], &Default::default()).unwrap();
        assert!(has(&pdf, &jpeg));
        // Cut on its grid: shown 100..300 px, 2 mm (4 px) more each side,
        // a JPEG from x = 96 (on the 16-pixel grid) to 304, packed
        // again without loss; placed where that part lies.
        let p = prepare(&doc, &[0], None, true, false, None);
        assert_eq!(picture_of(&p, id), (208, 200));
        let place = p.exact[&id];
        let mm = |v: f64| v / 72.0 * 25.4;
        assert!((mm(place[0]) - (10.0 - 50.0 + 96.0 / 2.0)).abs() < 1e-9 && (mm(place[2]) - 112.0).abs() < 1e-9, "{place:?}");
        let options = crate::pdf::PrintOptions { cut_pictures: true, ..Default::default() };
        let pdf = crate::pdf::print_pdf(&doc, &[0], &options).unwrap();
        assert!(!has(&pdf, &jpeg));
        assert_eq!(images(&pdf), vec![(208, 200, true)]);
        // Made smaller: lossless pixels as before (cut or not).
        let pdf = crate::pdf::print_pdf(&doc, &[0], &crate::pdf::PrintOptions { picture_ppi: Some(30.0), cut_pictures: true, ..Default::default() }).unwrap();
        assert_eq!(images(&pdf).iter().map(|i| i.2).collect::<Vec<_>>(), vec![false]);
    }

    #[test]
    fn smaller_packing_is_lossless_and_jpeg_packing_keeps_uncut_pictures() {
        use crate::model::PicturePacking;
        let has = |pdf: &[u8], what: &[u8]| pdf.windows(what.len()).any(|w| w == what);
        // A picture held as pixels, with a gradient (so every predictor is used).
        let (w, h) = (64u32, 32u32);
        let mut data = Vec::new();
        for y in 0..h {
            for x in 0..w {
                data.extend_from_slice(&[(x * 4) as u8, (y * 8) as u8, ((x * y) % 251) as u8]);
            }
        }
        let pic = ImageData::Pixels { width: w, height: h, look: Look::plain(3), data: data.clone(), alpha: None };
        let (doc, _) = with_picture(pic, 50.0, 25.0, ImageMode::Fit);
        let images = |pdf: &[u8]| -> Vec<lopdf::Stream> {
            let back = lopdf::Document::load_mem(pdf).unwrap();
            back.objects
                .values()
                .filter_map(|o| o.as_stream().ok())
                .filter(|s| s.dict.get(b"Subtype").and_then(|v| v.as_name()).ok() == Some(b"Image".as_slice()))
                .cloned()
                .collect()
        };
        // Smaller: Flate with PNG predictors; unpacked and unfiltered it is
        // exactly the pixels.
        let options = crate::pdf::PrintOptions { picture_packing: (PicturePacking::Smaller, 90), ..Default::default() };
        let pdf = crate::pdf::print_pdf(&doc, &[0], &options).unwrap();
        let found = images(&pdf);
        assert_eq!(found.len(), 1);
        let stream = &found[0];
        assert!(has(&pdf, b"/Predictor 15"));
        let mut filtered = Vec::new();
        std::io::Read::read_to_end(&mut flate2::read::ZlibDecoder::new(stream.content.as_slice()), &mut filtered).unwrap();
        let row = w as usize * 3;
        let mut out: Vec<u8> = Vec::new();
        for y in 0..h as usize {
            let kind = filtered[y * (row + 1)];
            let line = &filtered[y * (row + 1) + 1..(y + 1) * (row + 1)];
            for i in 0..row {
                let a = if i >= 3 { out[y * row + i - 3] } else { 0 };
                let b = if y > 0 { out[(y - 1) * row + i] } else { 0 };
                let c = if y > 0 && i >= 3 { out[(y - 1) * row + i - 3] } else { 0 };
                let guess = match kind {
                    0 => 0,
                    1 => a,
                    2 => b,
                    3 => ((a as u16 + b as u16) / 2) as u8,
                    _ => {
                        let p = a as i16 + b as i16 - c as i16;
                        let (pa, pb, pc) = ((p - a as i16).abs(), (p - b as i16).abs(), (p - c as i16).abs());
                        if pa <= pb && pa <= pc { a } else if pb <= pc { b } else { c }
                    }
                };
                out.push(line[i].wrapping_add(guess));
            }
        }
        assert_eq!(out, data);
        // JPEG: the pixels become a JPEG.
        let options = crate::pdf::PrintOptions { picture_packing: (PicturePacking::Jpeg, 80), ..Default::default() };
        let pdf = crate::pdf::print_pdf(&doc, &[0], &options).unwrap();
        assert!(has(&pdf, b"DCTDecode"));
        // An uncut JPEG stays byte for byte with every packing.
        let jpeg = crate::image::tests::jpeg(400, 200);
        let (doc, _) = with_picture(crate::image::import(&jpeg).unwrap().data, 100.0, 100.0, ImageMode::Fit);
        for packing in [PicturePacking::Smaller, PicturePacking::Jpeg] {
            let options = crate::pdf::PrintOptions { picture_packing: (packing, 50), ..Default::default() };
            assert!(has(&crate::pdf::print_pdf(&doc, &[0], &options).unwrap(), &jpeg), "{packing:?}");
        }
    }

    /// Pictures waiting on the disk or in memory: the same file, byte for byte.
    #[test]
    fn an_export_is_the_same_with_and_without_the_temporary_file() {
        use crate::model::PicturePacking;
        let dir = std::env::temp_dir().join(format!("designapp-print-spill-{}", std::process::id()));
        let spill = crate::spill::Spill::new(&dir).unwrap();
        let (w, h) = (600u32, 300u32);
        let data: Vec<u8> = (0..w * h * 3).map(|i| (i.wrapping_mul(2654435761) >> 25) as u8 + (i / 9000) as u8).collect();
        let alpha = Some((0..w * h).map(|i| (i % 251) as u8).collect());
        let pixels = ImageData::Pixels { width: w, height: h, look: Look::plain(3), data, alpha };
        let jpeg = crate::image::import(&crate::image::tests::jpeg(600, 300)).unwrap().data;
        for data in [pixels, jpeg] {
            let (doc, _) = with_picture(data, 100.0, 100.0, ImageMode::Fill);
            for packing in [PicturePacking::Fast, PicturePacking::Smaller, PicturePacking::Jpeg] {
                for (picture_ppi, cut_pictures) in [(None, false), (None, true), (Some(90.0), true)] {
                    let options = crate::pdf::PrintOptions { picture_packing: (packing, 85), picture_ppi, cut_pictures, ..Default::default() };
                    let plain = crate::pdf::print_pdf(&doc, &[0], &options).unwrap();
                    let mut spilled = Vec::new();
                    crate::pdf::write_print_pdf(&doc, &[0], &options, &mut spilled, Some(&spill)).unwrap();
                    assert!(plain == spilled, "{packing:?} {picture_ppi:?} {cut_pictures}");
                }
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
