use document::model::{Color, Document, Object, Page, RectObject};
use document::pdf::to_pdf_bytes;
use document::units::Length;

#[test]
fn model_y_is_measured_from_the_top_and_flipped_for_pdf() {
    let mut doc = Document::new();
    doc.pages.push(Page {
        width: Length::from_pt(100.0),
        height: Length::from_pt(200.0),
        objects: vec![Object::Rect(RectObject {
            x: Length::from_pt(5.0),
            y: Length::from_pt(10.0),
            width: Length::from_pt(30.0),
            height: Length::from_pt(20.0),
            fill: Color { r: 0, g: 0, b: 0 },
        })],
    });
    let bytes = to_pdf_bytes(&doc).unwrap();

    let pdf = lopdf::Document::load_mem(&bytes).unwrap();
    let page_id = *pdf.get_pages().values().next().unwrap();
    let content = pdf.get_page_content(page_id).unwrap();
    let text = String::from_utf8_lossy(&content);

    // 10 pt from the top of a 200 pt page, 20 pt tall => bottom edge at 170 pt in PDF.
    assert!(
        text.contains("5.000 170.000 30.000 20.000 re"),
        "page content was: {text}"
    );
}
