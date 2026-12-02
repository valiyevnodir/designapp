use document::model::{BoxShape, Color, Document, Object, ObjectKind, Style};
use document::pdf::to_pdf_bytes;
use document::units::Length;

#[test]
fn model_y_is_measured_from_the_top_and_flipped_for_pdf() {
    let mut doc = Document::new();
    let id = doc.new_id();
    doc.add_page(Length::from_pt(100.0), Length::from_pt(200.0))
        .objects
        .push(Object::new(
            id,
            ObjectKind::Rect(BoxShape { turn: Default::default(),
                x: Length::from_pt(5.0),
                y: Length::from_pt(10.0),
                width: Length::from_pt(30.0),
                height: Length::from_pt(20.0),
                corner: document::model::Corner::default(),
                style: Style::fill(Color { r: 0, g: 0, b: 0 }),
            }),
        ));
    let bytes = to_pdf_bytes(&doc).unwrap();

    let pdf = lopdf::Document::load_mem(&bytes).unwrap();
    let page_id = *pdf.get_pages().values().next().unwrap();
    let content = pdf.get_page_content(page_id);
    let text = String::from_utf8_lossy(&content);

    // 10 pt from the top of a 200 pt page, 20 pt tall => bottom edge at 170 pt in PDF.
    assert!(
        text.contains("5 170 30 20 re"),
        "page content was: {text}"
    );
}
