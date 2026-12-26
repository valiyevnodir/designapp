//! Placing pictures (Step 15a). A placed picture is a rectangle whose fill is
//! the picture (`Style::image`, mode Fill), named after its file, like Figma.
//!
//! Size (owner, 28 Nov 2026): the picture's own pixels per inch when its file
//! sets a meaningful one, else 300 per inch; in px documents always 72 per
//! inch (one picture pixel = 1 px). A picture bigger than the page's margins
//! is shrunk to fit inside them (proportions kept).

use document::image::{natural_size, ImageData, DEFAULT_PPI};
use document::model::{BoxShape, Document, ImageFill, ImageMode, Object, ObjectKind, Style};
use document::units::Length;


/// The pixels per inch a newly placed picture gets.
pub fn placing_ppi(doc: &Document, file_ppi: Option<f64>) -> f64 {
    if doc.unit().is_px() {
        return doc.density().ppi();
    }
    file_ppi.unwrap_or(DEFAULT_PPI)
}

/// A rectangle showing `data` on page `page`, centered on `center` (page
/// coordinates; None = the middle of the margins), its top-left rounded to
/// whole steps of the document's unit. The picture is kept in the document;
/// the returned object still has to be inserted (one undo step).
pub fn placed(doc: &mut Document, page: usize, data: ImageData, file_ppi: Option<f64>, name: Option<String>, center: Option<(Length, Length)>) -> Object {
    let ppi = placing_ppi(doc, file_ppi);
    let (mut w, mut h) = natural_size(&data, ppi);
    let area = document::aids::margin_box(doc, page);
    let p = &doc.pages[page];
    let (aw, ah) = (p.width.units().max(1) as f64, p.height.units().max(1) as f64);
    let shrink = (aw / w.units().max(1) as f64).min(ah / h.units().max(1) as f64);
    if shrink < 1.0 {
        w = Length::from_units((w.units() as f64 * shrink).round() as i64);
        h = Length::from_units((h.units() as f64 * shrink).round() as i64);
    }
    let center = center.unwrap_or((
        Length::from_units((area.left.units() + area.right.units()) / 2),
        Length::from_units((area.top.units() + area.bottom.units()) / 2),
    ));
    let step = doc.unit().nudge();
    let round = |l: i64| step.round(Length::from_units(l));
    let x = round(center.0.units() - w.units() / 2);
    let y = round(center.1.units() - h.units() / 2);
    let key = doc.add_image(data);
    let style = Style { fill: None, stroke: None, image: Some(ImageFill { image: key, mode: ImageMode::Fill, crop: None, tile_width: None, clear: None }) };
    let id = doc.new_id();
    let mut object = Object::new(id, ObjectKind::Rect(BoxShape { turn: Default::default(), x, y, width: w, height: h, corner: Default::default(), style }));
    object.name = name;
    object
}

/// A placed picture (`composite`, a rectangle from `placed`) turned into a
/// GROUP of its Photoshop layers (Step 15f-2), named after the file: bottom
/// first the whole picture itself, hidden (it holds the original file and
/// comes back when the layers are deleted), then each layer as a rectangle
/// filled with its pixels at its own place, folders as groups. Hidden layers
/// stay hidden; blend modes are only remembered (drawn as Normal).
pub fn with_layers(doc: &mut Document, mut composite: Object, layers: &document::layers::Layered) -> Object {
    let ObjectKind::Rect(r) = &composite.kind else { return composite };
    let (x0, y0) = (r.x.units() as f64, r.y.units() as f64);
    let sx = r.width.units() as f64 / layers.width.max(1) as f64;
    let sy = r.height.units() as f64 / layers.height.max(1) as f64;
    let name = composite.name.clone();
    composite.name = Some("Merged picture".into());
    composite.hidden = true;
    let mut children = vec![composite];
    children.extend(layer_objects(doc, &layers.items, (x0, y0, sx, sy)));
    let id = doc.new_id();
    let mut group = Object::new(id, ObjectKind::Group(document::model::Group { children, angle: 0, flip_x: false, flip_y: false }));
    group.name = name;
    group
}

fn layer_objects(doc: &mut Document, items: &[document::layers::LayerItem], at: (f64, f64, f64, f64)) -> Vec<Object> {
    use document::layers::LayerItem;
    let (x0, y0, sx, sy) = at;
    let blend_of = |b: &str| (!matches!(b, "norm" | "pass")).then(|| b.to_string());
    let mut out = Vec::new();
    for item in items {
        let id = doc.new_id();
        let mut object = match item {
            LayerItem::Picture { name, left, top, data, hidden, blend } => {
                let (w, h) = match data {
                    ImageData::Pixels { width, height, .. } => (*width, *height),
                    _ => continue,
                };
                let u = |v: f64| Length::from_units(v.round() as i64);
                let key = doc.add_image(data.clone());
                let style = Style { fill: None, stroke: None, image: Some(ImageFill { image: key, mode: ImageMode::Fill, crop: None, tile_width: None, clear: None }) };
                let shape = BoxShape {
                    turn: Default::default(),
                    x: u(x0 + *left as f64 * sx),
                    y: u(y0 + *top as f64 * sy),
                    width: u(w as f64 * sx),
                    height: u(h as f64 * sy),
                    corner: Default::default(),
                    style,
                };
                let mut o = Object::new(id, ObjectKind::Rect(shape));
                o.name = Some(name.clone());
                o.hidden = *hidden;
                o.blend = blend_of(blend);
                o
            }
            LayerItem::Folder { name, hidden, blend, items } => {
                let children = layer_objects(doc, items, at);
                if children.is_empty() {
                    continue;
                }
                let mut o = Object::new(id, ObjectKind::Group(document::model::Group { children, angle: 0, flip_x: false, flip_y: false }));
                o.name = Some(name.clone());
                o.hidden = *hidden;
                o.blend = blend_of(blend);
                o
            }
        };
        if object.name.as_deref() == Some("") {
            object.name = None;
        }
        out.push(object);
    }
    out
}

/// A new document made of pictures (Step 15f-1: a TIFF's pages, or one
/// picture opened as a document): one page per picture, each page exactly
/// the picture's size at its pixels per inch (kept within PDF's page sizes
/// by changing the size, never the proportions), the picture filling it.
pub fn picture_document(pictures: Vec<(document::image::Imported, Option<String>)>) -> Document {
    let mut doc = Document::new();
    for (imported, name) in pictures {
        doc.remember_import(&imported, name.as_deref());
        let ppi = placing_ppi(&doc, imported.ppi);
        let (w, h) = natural_size(&imported.data, ppi);
        let (wu, hu) = (w.units().max(1) as f64, h.units().max(1) as f64);
        let (min, max) = (crate::pagesize::MIN_SIDE.units() as f64, crate::pagesize::MAX_SIDE.units() as f64);
        let scale = if wu.max(hu) > max {
            max / wu.max(hu)
        } else if wu.min(hu) < min {
            (min / wu.min(hu)).min(max / wu.max(hu))
        } else {
            1.0
        };
        let (w, h) = (Length::from_units((wu * scale).round() as i64), Length::from_units((hu * scale).round() as i64));
        // The first page's size is the document's size (pages of the same
        // size then have no size of their own).
        if doc.pages.is_empty() {
            doc.page_size = document::model::Size { width: w, height: h };
        }
        doc.add_page(w, h);
        let page = doc.pages.len() - 1;
        let key = doc.add_image(imported.data);
        let style = Style { fill: None, stroke: None, image: Some(ImageFill { image: key, mode: ImageMode::Fill, crop: None, tile_width: None, clear: None }) };
        let id = doc.new_id();
        let mut object = Object::new(id, ObjectKind::Rect(BoxShape { turn: Default::default(), x: Length::ZERO, y: Length::ZERO, width: w, height: h, corner: Default::default(), style }));
        object.name = name;
        if let Some(layers) = &imported.layers {
            object = with_layers(&mut doc, object, layers);
        }
        doc.pages[page].objects.push(object);
    }
    doc
}

/// A picture file read.
pub enum ReadFile {
    Picture(Box<document::image::Imported>),
    /// A file with several pages: its bytes (the user chooses the page).
    SeveralPages(std::sync::Arc<Vec<u8>>),
    Problem(String),
}

/// Reads picture files, up to 4 at a time (same order as `paths`). Each one
/// read is put into `spill` at once, so many big photos never pile up in
/// memory; the next save copies them from there into the working file.
pub fn read_files(paths: &[std::path::PathBuf], spill: Option<&document::spill::Spill>) -> Vec<ReadFile> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let read = |path: &std::path::Path| -> ReadFile {
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) => return ReadFile::Problem(e.to_string()),
        };
        if document::image::page_count(&bytes) > 1 {
            return ReadFile::SeveralPages(std::sync::Arc::new(bytes));
        }
        match document::image::import(&bytes) {
            Ok(mut picture) => {
                drop(bytes);
                if let Some(spill) = spill {
                    picture.data = spill.keep(picture.data, true);
                    picture.original = picture.original.map(|o| spill.keep_original(o));
                }
                ReadFile::Picture(Box::new(picture))
            }
            Err(e) => ReadFile::Problem(e),
        }
    };
    let next = AtomicUsize::new(0);
    let done = std::sync::Mutex::new(Vec::with_capacity(paths.len()));
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 4).min(paths.len());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(path) = paths.get(i) else { break };
                let one = read(path);
                done.lock().unwrap_or_else(|e| e.into_inner()).push((i, one));
            });
        }
    });
    let mut done = done.into_inner().unwrap_or_else(|e| e.into_inner());
    done.sort_by_key(|d| d.0);
    done.into_iter().map(|d| d.1).collect()
}

/// Several pictures side by side in a row (5 mm apart), the whole row
/// centered on `center` (page coordinates; None = the middle of the
/// margins), each its own size as in `placed`; tops lined up on the
/// row's middle. Returns the objects, still to be inserted.
pub fn placed_row(doc: &mut Document, page: usize, pictures: Vec<(ImageData, Option<f64>, Option<String>)>, center: Option<(Length, Length)>) -> Vec<Object> {
    let mut objects: Vec<Object> = pictures.into_iter().map(|(data, ppi, name)| placed(doc, page, data, ppi, name, center)).collect();
    if objects.len() < 2 {
        return objects;
    }
    let area = document::aids::margin_box(doc, page);
    let (cx, cy) = center.unwrap_or((
        Length::from_units((area.left.units() + area.right.units()) / 2),
        Length::from_units((area.top.units() + area.bottom.units()) / 2),
    ));
    let gap = Length::from_mm(5.0).units();
    let sizes: Vec<(i64, i64)> = objects.iter().map(|o| match &o.kind {
        ObjectKind::Rect(r) => (r.width.units(), r.height.units()),
        _ => (0, 0),
    }).collect();
    let total: i64 = sizes.iter().map(|s| s.0).sum::<i64>() + gap * (sizes.len() as i64 - 1);
    let step = doc.unit().nudge();
    let round = |l: i64| step.round(Length::from_units(l)).units();
    let mut x = round(cx.units() - total / 2);
    for (o, (w, h)) in objects.iter_mut().zip(sizes) {
        if let ObjectKind::Rect(r) = &mut o.kind {
            r.x = Length::from_units(x);
            r.y = Length::from_units(round(cy.units() - h / 2));
        }
        x += w + gap;
    }
    objects
}

/// The shape a picture dropped at (x, y) (points) would fill: the front-most
/// object under the point, looking into groups and frames; None when that
/// object cannot hold a picture (a line, a text frame) or nothing is there.
pub fn picture_target(objects: &[Object], x: f64, y: f64, tolerance: f64) -> Option<document::model::Id> {
    let o = crate::hit::top_most(objects, x, y, tolerance)?;
    match &o.kind {
        ObjectKind::Frame(f) => picture_target(&f.children, x, y, tolerance).or(Some(o.id)),
        ObjectKind::Group(g) => picture_target(&g.children, x, y, tolerance),
        _ => can_hold_picture(o).then_some(o.id),
    }
}

/// The `file:` address of a path, with %-codes where needed (the reverse
/// of `file_uri_path`).
pub fn file_uri(path: &std::path::Path) -> String {
    #[cfg(unix)]
    let bytes = {
        use std::os::unix::ffi::OsStrExt;
        path.as_os_str().as_bytes().to_vec()
    };
    #[cfg(not(unix))]
    let bytes = path.to_string_lossy().replace('\\', "/").into_bytes();
    let mut out = String::from("file://");
    for b in bytes {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// A file name for a copied picture: the object's own name (a picture
/// file's ending replaced by .png), else `fallback`; never a path.
pub fn picture_file_name(name: Option<&str>, fallback: &str, extension: &str) -> String {
    let base = name.map(str::trim).filter(|n| !n.is_empty()).unwrap_or(fallback);
    let base = match base.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && ["png", "jpg", "jpeg", "webp", "tif", "tiff", "gif", "bmp"].contains(&ext.to_ascii_lowercase().as_str()) => stem,
        _ => base,
    };
    let clean: String = base.chars().map(|c| if c == '/' || c == '\\' || c.is_control() { '_' } else { c }).collect();
    let clean = clean.trim_start_matches('.');
    format!("{}.{extension}", if clean.is_empty() { fallback } else { clean })
}

/// The path of a `file:` address from a file list (text/uri-list), with
/// %-codes decoded ("file:///home/a/My%20photo.jpg" -> /home/a/My photo.jpg).
/// Other addresses (web links) give None.
pub fn file_uri_path(uri: &str) -> Option<std::path::PathBuf> {
    let rest = uri.trim().strip_prefix("file://")?;
    // An optional host ("localhost") before the path.
    let path = &rest[rest.find('/')?..];
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Some(v) = std::str::from_utf8(&bytes[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        Some(std::path::PathBuf::from(std::ffi::OsString::from_vec(out)))
    }
    #[cfg(not(unix))]
    Some(std::path::PathBuf::from(String::from_utf8_lossy(&out).into_owned()))
}

/// The box a picture fills: the shape without its outline (rectangles,
/// ellipses and frames).
pub fn shape_box(object: &Object) -> Option<document::bounds::Bounds> {
    match &object.kind {
        ObjectKind::Rect(_) | ObjectKind::Ellipse(_) | ObjectKind::Frame(_) => document::turn::own_box(&object.kind),
        _ => None,
    }
}

/// The picture fill of an object, if it has one.
pub fn image_fill(object: &Object) -> Option<&ImageFill> {
    document::model::style_of(&object.kind).and_then(|s| s.image.as_ref())
}

/// Where the whole picture lies on the page, in points [left, top, right,
/// bottom] (it may reach outside the shape).
pub fn picture_rect(doc: &Document, object: &Object) -> Option<[f64; 4]> {
    let fill = image_fill(object)?;
    let data = doc.image_data.get(&fill.image)?;
    let b = shape_box(object)?;
    Some(document::image::placement(fill, data.shown_size(), [b.left.to_pt(), b.top.to_pt(), b.right.to_pt(), b.bottom.to_pt()]))
}

/// The crop numbers (millionths of the box) that put the picture at
/// `picture` (points) in the box `b`.
pub fn crop_for(b: &document::bounds::Bounds, picture: [f64; 4]) -> [i64; 4] {
    let (l, t) = (b.left.to_pt(), b.top.to_pt());
    let (w, h) = (b.width().to_pt().max(1e-9), b.height().to_pt().max(1e-9));
    let m = |v: f64| (v * 1_000_000.0).round() as i64;
    [m((picture[0] - l) / w), m((picture[1] - t) / h), m((picture[2] - picture[0]) / w), m((picture[3] - picture[1]) / h)]
}

/// A copy of `object` whose box (without its outline) is `b`, with the
/// picture left where it is on the page (`picture`, points): cropping. The
/// picture is then placed by hand (mode Crop).
pub fn cropped(object: &Object, b: document::bounds::Bounds, picture: [f64; 4]) -> Option<Object> {
    let mut o = object.clone();
    let crop = crop_for(&b, picture);
    let set = |x: &mut Length, y: &mut Length, w: &mut Length, h: &mut Length| {
        (*x, *y, *w, *h) = (b.left, b.top, b.width(), b.height());
    };
    let style = match &mut o.kind {
        ObjectKind::Rect(r) | ObjectKind::Ellipse(r) => {
            set(&mut r.x, &mut r.y, &mut r.width, &mut r.height);
            &mut r.style
        }
        ObjectKind::Frame(f) => {
            set(&mut f.x, &mut f.y, &mut f.width, &mut f.height);
            &mut f.style
        }
        _ => return None,
    };
    let fill = style.image.as_mut()?;
    fill.mode = ImageMode::Crop;
    fill.crop = Some(crop);
    Some(o)
}

fn style_mut(object: &mut Object) -> Option<&mut Style> {
    match &mut object.kind {
        ObjectKind::Rect(r) | ObjectKind::Ellipse(r) => Some(&mut r.style),
        ObjectKind::Frame(f) => Some(&mut f.style),
        ObjectKind::Path(p) => Some(&mut p.style),
        _ => None,
    }
}

/// The picture's real pixels per inch at its printed size (Tile: one tile).
pub fn effective_ppi(doc: &Document, object: &Object) -> Option<f64> {
    let fill = image_fill(object)?;
    let data = doc.image_data.get(&fill.image)?;
    let r = picture_rect(doc, object)?;
    let inches = (r[2] - r[0]).abs() / 72.0;
    (inches > 0.0).then(|| data.shown_size().0 as f64 / inches)
}

/// What copying one shape with a picture gives as the picture file
/// (Step 15e-2, owner: what is seen, never losing quality).
#[derive(Debug, Clone, PartialEq)]
pub enum CopyView {
    /// The part of the upright picture seen: [left, top, right, bottom] in
    /// 0..1 of the picture (the whole picture = [0, 0, 1, 1]). Cut from the
    /// stored pixels.
    Part([f64; 4]),
    /// Seen through a turn, a mirror, an ellipse, round or cut corners or as
    /// tiles, or without its background: only a drawing of it shows it as seen.
    Drawn,
}

/// What a copy of `object` (a shape with a picture) shows of it.
pub fn copy_view(doc: &Document, object: &Object) -> Option<CopyView> {
    let fill = image_fill(object)?;
    let plain_box = match &object.kind {
        ObjectKind::Rect(b) => b.corner.is_sharp(),
        // A frame's contents are drawn over its picture: only a drawing shows that.
        ObjectKind::Frame(f) => f.corner.is_sharp() && f.children.is_empty(),
        _ => false,
    };
    if !plain_box || fill.clear.is_some() || fill.mode == ImageMode::Tile || !document::turn::turn_of(&object.kind).is_none() {
        return Some(CopyView::Drawn);
    }
    if let ObjectKind::Frame(f) = &object.kind {
        if !f.turn.is_none() {
            return Some(CopyView::Drawn);
        }
    }
    let b = shape_box(object)?;
    let r = picture_rect(doc, object)?;
    let (w, h) = ((r[2] - r[0]).max(1e-9), (r[3] - r[1]).max(1e-9));
    let f = |v: f64, from: f64, size: f64| ((v - from) / size).clamp(0.0, 1.0);
    Some(CopyView::Part([f(b.left.to_pt(), r[0], w), f(b.top.to_pt(), r[1], h), f(b.right.to_pt(), r[0], w), f(b.bottom.to_pt(), r[1], h)]))
}

/// The picture's size in pixels.
pub fn pixel_size(doc: &Document, object: &Object) -> Option<(u32, u32)> {
    Some(doc.image_data.get(&image_fill(object)?.image)?.shown_size())
}

/// A copy with another mode. Going to Crop keeps the picture where it is
/// now (its current place becomes the hand-made one).
pub fn with_mode(doc: &Document, object: &Object, mode: ImageMode) -> Option<Object> {
    let picture = picture_rect(doc, object);
    let b = shape_box(object);
    let mut o = object.clone();
    let fill = style_mut(&mut o)?.image.as_mut()?;
    if mode == ImageMode::Crop {
        if let (Some(p), Some(b)) = (picture, b) {
            fill.crop = Some(crop_for(&b, p));
        }
    }
    fill.mode = mode;
    Some(o)
}

/// A copy resized so that its picture prints at exactly `ppi` (Tile: the
/// tile size changes instead), keeping `reference` in place.
pub fn with_ppi(doc: &Document, object: &Object, ppi: f64, reference: crate::snap::RefPoint) -> Option<Object> {
    if !(ppi.is_finite() && ppi > 0.0) {
        return None;
    }
    let fill = image_fill(object)?;
    let (px_w, _) = pixel_size(doc, object)?;
    if fill.mode == ImageMode::Tile {
        let mut o = object.clone();
        let width = Length::from_units((px_w as f64 / ppi * Length::UNITS_PER_INCH as f64).round() as i64);
        style_mut(&mut o)?.image.as_mut()?.tile_width = Some(width.max(Length::from_units(1)));
        return Some(o);
    }
    let now = effective_ppi(doc, object)?;
    let factor = now / ppi;
    let g = shape_box(object)?;
    let outer = crate::hit::bounds(object)?;
    let size = |outer: Length, inner: Length| Length::from_units(outer.units() + (inner.units() as f64 * (factor - 1.0)).round() as i64);
    let w = size(outer.width(), g.width());
    let h = size(outer.height(), g.height());
    let mut objects = vec![object.clone()];
    objects = crate::props::resized(&objects, reference, true, w).ok()?;
    objects = crate::props::resized(&objects, reference, false, h).ok()?;
    objects.pop()
}

/// A copy showing another picture, with the same settings. A picture
/// placed by hand keeps its place and width (its height follows the new
/// picture's proportions).
pub fn with_picture(doc: &Document, object: &Object, key: &str) -> Option<Object> {
    let old = picture_rect(doc, object);
    let new_size = doc.image_data.get(key)?.shown_size();
    let b = shape_box(object);
    let mut o = object.clone();
    let style = style_mut(&mut o)?;
    match style.image.as_mut() {
        Some(fill) => {
            fill.image = key.to_string();
            // (Another photo has another background.)
            fill.clear = None;
            if fill.mode == ImageMode::Crop {
                if let (Some(p), Some(b)) = (old, b) {
                    let h = (p[2] - p[0]) * new_size.1 as f64 / new_size.0.max(1) as f64;
                    fill.crop = Some(crop_for(&b, [p[0], p[1], p[2], p[1] + h]));
                }
            }
        }
        None => style.image = Some(ImageFill { image: key.to_string(), mode: ImageMode::Fill, crop: None, tile_width: None, clear: None }),
    }
    Some(o)
}

/// A copy with the photo's background see-through (None: as it is again).
pub fn with_clear(object: &Object, clear: Option<document::clear::ClearColor>) -> Option<Object> {
    let mut o = object.clone();
    style_mut(&mut o)?.image.as_mut()?.clear = clear;
    Some(o)
}

/// A copy without its picture; a shape left with nothing to show gets the
/// usual light gray fill.
pub fn without_picture(object: &Object) -> Option<Object> {
    let mut o = object.clone();
    let style = style_mut(&mut o)?;
    style.image.as_ref()?;
    style.image = None;
    if style.fill.is_none() && style.stroke.is_none() {
        style.fill = Some(document::model::Color { r: 217, g: 217, b: 217 });
    }
    Some(o)
}

/// Shapes that can hold a picture (rectangles, ellipses, frames).
pub fn can_hold_picture(object: &Object) -> bool {
    shape_box(object).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_document_has_a_page_of_each_pictures_own_size() {
        let picture = |w: u32, ppi: Option<f64>| document::image::Imported {
            data: ImageData::Pixels { width: w, height: 100, look: document::image::Look::plain(1), data: vec![9; w as usize * 100], alpha: None },
            ppi,
            original: None,
            extension: "tif",
            layers: None,
        };
        let doc = picture_document(vec![(picture(300, Some(150.0)), Some("a, page 1.tif".into())), (picture(200, None), None)]);
        assert_eq!(doc.pages.len(), 2);
        // 300 px at 150 ppi = 2 in; 100 px = 2/3 in.
        assert_eq!((doc.pages[0].width, doc.pages[0].height), (Length::from_inch(2.0), Length::from_units(9_144_000 * 2 / 3)));
        // No ppi in the file: 300 ppi.
        assert_eq!(doc.pages[1].width, Length::from_units(9_144_000 * 2 / 3));
        let ObjectKind::Rect(r) = &doc.pages[0].objects[0].kind else { panic!() };
        assert_eq!((r.x, r.y, r.width, r.height), (Length::ZERO, Length::ZERO, doc.pages[0].width, doc.pages[0].height));
        assert_eq!(doc.pages[0].objects[0].name.as_deref(), Some("a, page 1.tif"));
        assert!(!doc.pages[0].own_size && doc.pages[1].own_size, "the document's size is the first page's");
    }

    fn pixels(w: u32, h: u32) -> ImageData {
        ImageData::Pixels { width: w, height: h, look: document::image::Look::plain(1), data: vec![128; (w * h) as usize], alpha: None }
    }

    #[test]
    fn a_copy_shows_the_part_of_the_picture_that_is_seen() {
        let mut doc = Document::sample_pages(1);
        doc.pages[0].objects.clear();
        let o = placed(&mut doc, 0, pixels(600, 300), None, None, None);
        assert_eq!(copy_view(&doc, &o), Some(CopyView::Part([0.0, 0.0, 1.0, 1.0])));
        // Made half as wide: the picture is never stretched, so its middle half shows.
        let mut crop = with_mode(&doc, &o, ImageMode::Crop).unwrap();
        let ObjectKind::Rect(b) = &mut crop.kind else { panic!() };
        b.width = Length::from_units(b.width.units() / 2);
        let Some(CopyView::Part(p)) = copy_view(&doc, &crop) else { panic!() };
        assert!(p.iter().zip([0.25, 0.0, 0.75, 1.0]).all(|(a, b)| (a - b).abs() < 1e-6), "{p:?}");
        // Turned, round corners or an ellipse: only a drawing shows it.
        let mut turned = o.clone();
        document::turn::turn_object(&mut turned, 30_000, (0.0, 0.0));
        assert_eq!(copy_view(&doc, &turned), Some(CopyView::Drawn));
        let ObjectKind::Rect(b) = &o.kind else { panic!() };
        let ellipse = Object::new(o.id, ObjectKind::Ellipse(b.clone()));
        assert_eq!(copy_view(&doc, &ellipse), Some(CopyView::Drawn));
    }

    #[test]
    fn typing_a_ppi_resizes_and_modes_keep_the_picture() {
        let mut doc = Document::sample_pages(1);
        doc.pages[0].objects.clear();
        // 600 x 300 px placed at 300 per inch: 2 x 1 inch.
        let o = placed(&mut doc, 0, pixels(600, 300), None, None, None);
        assert!((effective_ppi(&doc, &o).unwrap() - 300.0).abs() < 0.01);
        let big = with_ppi(&doc, &o, 150.0, crate::snap::RefPoint::TopLeft).unwrap();
        assert_eq!(shape_box(&big).unwrap().width(), Length::from_mm(101.6));
        assert!((effective_ppi(&doc, &big).unwrap() - 150.0).abs() < 0.01);
        // Crop keeps the picture where Fill had it.
        let before = picture_rect(&doc, &big).unwrap();
        let crop = with_mode(&doc, &big, ImageMode::Crop).unwrap();
        let after = picture_rect(&doc, &crop).unwrap();
        for k in 0..4 {
            assert!((before[k] - after[k]).abs() < 0.001);
        }
        // Tile: the ppi sets the tile size.
        let tile = with_mode(&doc, &o, ImageMode::Tile).unwrap();
        let tile = with_ppi(&doc, &tile, 600.0, crate::snap::RefPoint::TopLeft).unwrap();
        assert_eq!(image_fill(&tile).unwrap().tile_width, Some(Length::from_mm(25.4)));
        // Removing the picture leaves a visible shape.
        let plain = without_picture(&o).unwrap();
        assert!(image_fill(&plain).is_none());
        assert!(document::model::style_of(&plain.kind).unwrap().fill.is_some());
    }

    #[test]
    fn several_pictures_go_side_by_side_around_the_point() {
        let mut doc = Document::sample_pages(1);
        doc.pages[0].objects.clear();
        // 2 x 1 inch and 1 x 1 inch at 300 per inch, centered on (100, 100) mm.
        let row = placed_row(&mut doc, 0, vec![(pixels(600, 300), None, None), (pixels(300, 300), None, None)], Some((Length::from_mm(100.0), Length::from_mm(100.0))));
        let b: Vec<_> = row.iter().map(|o| crate::hit::bounds(o).unwrap()).collect();
        assert_eq!(b[1].left.units() - b[0].right.units(), Length::from_mm(5.0).units());
        // Whole row 50.8 + 5 + 25.4 = 81.2 mm wide, starting at 100 - 40.6 = 59.4 -> 59 mm.
        assert_eq!(b[0].left, Length::from_mm(59.0));
        assert_eq!(b[0].top, Length::from_mm(87.0));
        assert_eq!(b[1].top, Length::from_mm(87.0));
    }

    #[test]
    fn a_dropped_picture_finds_the_shape_under_it() {
        let mut doc = Document::sample_pages(1);
        doc.pages[0].objects.clear();
        let shape = placed(&mut doc, 0, pixels(300, 300), None, None, Some((Length::from_mm(50.0), Length::from_mm(50.0))));
        let id = shape.id;
        doc.pages[0].objects.push(shape);
        let (x, y) = (Length::from_mm(50.0).to_pt(), Length::from_mm(50.0).to_pt());
        assert_eq!(picture_target(&doc.pages[0].objects, x, y, 1.0), Some(id));
        assert_eq!(picture_target(&doc.pages[0].objects, 1.0, 1.0, 1.0), None);
    }

    #[test]
    fn copied_pictures_get_a_file_name_and_address() {
        assert_eq!(picture_file_name(Some("sky photo.JPG"), "Image", "png"), "sky photo.png");
        assert_eq!(picture_file_name(Some("a/b"), "Image", "png"), "a_b.png");
        assert_eq!(picture_file_name(None, "Image", "png"), "Image.png");
        assert_eq!(picture_file_name(Some("v1.2 poster"), "Image", "png"), "v1.2 poster.png");
        assert_eq!(picture_file_name(Some("scan.tif"), "Image", "tif"), "scan.tif");
        let p = std::path::Path::new("/tmp/My photo к.png");
        assert_eq!(file_uri(p), "file:///tmp/My%20photo%20%D0%BA.png");
        assert_eq!(file_uri_path(&file_uri(p)).as_deref(), Some(p));
    }

    #[test]
    fn file_addresses_become_paths() {
        assert_eq!(file_uri_path("file:///home/a/My%20photo.jpg"), Some("/home/a/My photo.jpg".into()));
        assert_eq!(file_uri_path("file://localhost/tmp/x.png"), Some("/tmp/x.png".into()));
        assert_eq!(file_uri_path("file:///tmp/%D0%BA.png"), Some("/tmp/к.png".into()));
        assert_eq!(file_uri_path("https://example.com/a.png"), None);
    }

    #[test]
    fn pictures_get_300_per_inch_and_px_documents_their_own_density() {
        let mut doc = Document::new();
        assert_eq!(placing_ppi(&doc, None), 300.0);
        assert_eq!(placing_ppi(&doc, Some(150.0)), 150.0);
        doc.display_unit = document::units::Unit::Px(document::units::Density::SCREEN);
        assert_eq!(placing_ppi(&doc, Some(150.0)), 72.0);
        doc.ppi = document::units::Density::from_ppi(96.0);
        assert_eq!(placing_ppi(&doc, Some(150.0)), 96.0);
    }

    #[test]
    fn a_picture_gets_its_print_size_or_fits_the_page() {
        let mut doc = Document::sample_pages(1);
        doc.pages[0].objects.clear();
        // 600 x 300 pixels at 300 per inch = 2 x 1 inch.
        let o = placed(&mut doc, 0, pixels(600, 300), None, Some("photo.png".into()), None);
        let ObjectKind::Rect(r) = &o.kind else { panic!() };
        assert_eq!((r.width, r.height), (Length::from_mm(50.8), Length::from_mm(25.4)));
        assert_eq!(o.name.as_deref(), Some("photo.png"));
        // A huge picture is shrunk to fit the page (A4: 210 mm wide).
        let o = placed(&mut doc, 0, pixels(30000, 3000), None, None, None);
        let ObjectKind::Rect(r) = &o.kind else { panic!() };
        assert_eq!(r.width, Length::from_mm(210.0));
        assert_eq!(r.height, Length::from_mm(21.0));
        assert_eq!(doc.image_data.len(), 2);
    }
}
