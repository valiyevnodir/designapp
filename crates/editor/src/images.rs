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

#[cfg(test)]
mod tests {
    use super::*;

    fn pixels(w: u32, h: u32) -> ImageData {
        ImageData::Pixels { width: w, height: h, channels: 1, data: vec![128; (w * h) as usize], alpha: None }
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
