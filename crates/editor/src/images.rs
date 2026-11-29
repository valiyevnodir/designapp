//! Placing pictures (Step 15a). A placed picture is a rectangle whose fill is
//! the picture (`Style::image`, mode Fill), named after its file, like Figma.
//!
//! Size (owner, 28 Nov 2026): the picture's own pixels per inch when its file
//! sets a meaningful one, else 300 per inch; in px documents always 72 per
//! inch (one picture pixel = 1 px). A picture bigger than the page's margins
//! is shrunk to fit inside them (proportions kept).

use document::image::{natural_size, ImageData, DEFAULT_PPI};
use document::model::{BoxShape, Document, ImageFill, ImageMode, Object, ObjectKind, Style};
use document::units::{Length, Unit};


/// The pixels per inch a newly placed picture gets.
pub fn placing_ppi(doc: &Document, file_ppi: Option<f64>) -> f64 {
    if doc.display_unit == Unit::Px {
        return document::units::PIXELS_PER_INCH as f64;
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
    let step = doc.display_unit.nudges().1.units().max(1);
    let round = |l: i64| Length::from_units((l as f64 / step as f64).round() as i64 * step);
    let x = round(center.0.units() - w.units() / 2);
    let y = round(center.1.units() - h.units() / 2);
    let key = doc.add_image(data);
    let style = Style { fill: None, stroke: None, image: Some(ImageFill { image: key, mode: ImageMode::Fill, crop: None, tile_width: None }) };
    let id = doc.new_id();
    let mut object = Object::new(id, ObjectKind::Rect(BoxShape { x, y, width: w, height: h, corner: Default::default(), style }));
    object.name = name;
    object
}

/// The box a picture fills: the shape without its outline (rectangles,
/// ellipses and frames).
pub fn shape_box(object: &Object) -> Option<document::bounds::Bounds> {
    match &object.kind {
        ObjectKind::Rect(_) | ObjectKind::Ellipse(_) | ObjectKind::Frame(_) => document::bounds::geometry_bounds(&object.kind),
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
            if fill.mode == ImageMode::Crop {
                if let (Some(p), Some(b)) = (old, b) {
                    let h = (p[2] - p[0]) * new_size.1 as f64 / new_size.0.max(1) as f64;
                    fill.crop = Some(crop_for(&b, [p[0], p[1], p[2], p[1] + h]));
                }
            }
        }
        None => style.image = Some(ImageFill { image: key.to_string(), mode: ImageMode::Fill, crop: None, tile_width: None }),
    }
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

    fn pixels(w: u32, h: u32) -> ImageData {
        ImageData::Pixels { width: w, height: h, channels: 1, data: vec![128; (w * h) as usize], alpha: None }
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
    fn pictures_get_300_per_inch_and_px_documents_72() {
        let mut doc = Document::new();
        assert_eq!(placing_ppi(&doc, None), 300.0);
        assert_eq!(placing_ppi(&doc, Some(150.0)), 150.0);
        doc.display_unit = Unit::Px;
        assert_eq!(placing_ppi(&doc, Some(150.0)), 72.0);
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
