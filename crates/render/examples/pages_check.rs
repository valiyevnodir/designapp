//! Draws a 4-page facing-pages document as the window shows it (a quick
//! visual check): page 1 alone on the right, then 2-3, and page 4. A
//! rectangle crosses the spine of 2-3; another hangs from page 1 into the gap
//! and onto page 3 (hidden behind it). Rulers, margins, bleed and a spread
//! guide are shown.
//! Run: cargo run -p render --example pages_check -- out.ppm
use document::model::{BoxShape, Color, Corner, Document, Object, ObjectKind, Style};
use document::units::Length;
use render::{Overlay, Renderer, View};

fn rect(doc: &mut Document, page: usize, x: f64, y: f64, w: f64, h: f64, c: Color) {
    let id = doc.new_id();
    doc.pages[page].objects.push(Object::new(
        id,
        ObjectKind::Rect(BoxShape { turn: Default::default(),
            x: Length::from_mm(x),
            y: Length::from_mm(y),
            width: Length::from_mm(w),
            height: Length::from_mm(h),
            corner: Corner::default(),
            style: Style::fill(c),
        }),
    ));
}

fn main() {
    let out = std::env::args().nth(1).expect("give an output file");
    let mut doc = Document::new();
    for _ in 0..4 {
        doc.add_page(Length::from_mm(210.0), Length::from_mm(297.0));
    }
    doc.facing_pages = true;
    doc.pages[1].guides = vec![
        document::model::Guide { vertical: false, at: Length::from_mm(100.0), spread: true, slant: None },
        document::model::Guide::at_angle(Length::from_mm(105.0), Length::from_mm(148.5), 30.0, true),
    ];
    rect(&mut doc, 1, 150.0, 50.0, 120.0, 80.0, Color { r: 40, g: 90, b: 200 });
    rect(&mut doc, 0, 20.0, 250.0, 40.0, 200.0, Color { r: 240, g: 140, b: 30 });
    let (w, h) = (600u16, 900u16);
    let view = View::fit_box(w as f64, h as f64, [-595.0, 0.0, 595.0, 2400.0]);
    let px = Renderer::new()
        .render_document(&doc, 1, &Overlay { rulers: true, pointer: Some((300.0, 400.0)), aids: render::AidsShown { margins: true, bleed: true, guides: true }, ..Overlay::default() }, view, 1.0, w, h)
        .to_vec();
    let mut ppm = format!("P6 {w} {h} 255\n").into_bytes();
    for p in px.chunks(4) {
        ppm.extend_from_slice(&p[..3]);
    }
    std::fs::write(out, ppm).unwrap();
}
