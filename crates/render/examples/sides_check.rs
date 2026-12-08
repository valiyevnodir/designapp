//! Outlines on chosen sides (Step 17b): draws a test page as the window
//! shows it and writes the same page as a PDF, to compare the two (for
//! example with Ghostscript).
//! Run: cargo run -p render --example sides_check -- out.ppm out.pdf
use document::model::{BoxShape, Color, Corner, Dash, Document, Join, Object, ObjectKind, Stroke, StrokePlace, Style};
use document::units::Length;
use render::{Overlay, Renderer, View};

fn main() {
    let out = std::env::args().nth(1).expect("give an output picture");
    let pdf = std::env::args().nth(2).expect("give an output PDF");
    let mm = Length::from_mm;
    let mut doc = Document::new();
    doc.add_page(mm(210.0), mm(297.0));
    let blue = Color { r: 40, g: 90, b: 200 };
    let on = |w: f64| Some(mm(w));
    // (sides top, right, bottom, left; place; dash; corner)
    let cases: Vec<([Option<Length>; 4], StrokePlace, Dash, Join)> = vec![
        ([None, None, on(3.0), None], StrokePlace::Centre, Dash::Solid, Join::Sharp),
        ([on(1.0), None, on(4.0), on(1.0)], StrokePlace::Centre, Dash::Solid, Join::Sharp),
        ([on(1.0), on(2.0), on(3.0), on(4.0)], StrokePlace::Outside, Dash::Solid, Join::Sharp),
        ([on(2.0), None, on(2.0), None], StrokePlace::Inside, Dash::Dashed, Join::Sharp),
        ([on(2.0), on(2.0), on(4.0), None], StrokePlace::Centre, Dash::Solid, Join::Round),
        ([on(2.0), None, on(2.0), on(2.0)], StrokePlace::Centre, Dash::Dotted, Join::Round),
    ];
    for (i, (sides, place, dash, corner)) in cases.into_iter().enumerate() {
        let x = if i % 2 == 0 { 25.0 } else { 115.0 };
        let y = 20.0 + (i / 2) as f64 * 90.0;
        let mut stroke = Stroke { color: blue, width: mm(1.0), place, dash, ..Default::default() };
        stroke.set_sides(sides);
        let style = Style { fill: Some(Color { r: 235, g: 235, b: 235 }), stroke: Some(stroke), image: None };
        let shape = BoxShape { x: mm(x), y: mm(y), width: mm(70.0), height: mm(60.0), corner: Corner { kind: corner, size: mm(12.0) }, style, turn: Default::default() };
        let id = doc.new_id();
        doc.pages[0].objects.push(Object::new(id, ObjectKind::Rect(shape)));
    }
    document::layout::relayout(&mut doc);
    std::fs::write(&pdf, document::pdf::to_pdf_bytes(&doc).unwrap()).unwrap();
    let (w, h) = (1190u16, 1684u16);
    let page = &doc.pages[0];
    let half = page.width.to_pt() / 2.0;
    let view = View::fit_box(w as f64, h as f64, [-half, 0.0, half, page.height.to_pt()]);
    let mut renderer = Renderer::new();
    let px = renderer.render_document(&doc, 0, &Overlay::default(), view, 1.0, w, h).to_vec();
    let mut ppm = format!("P6 {w} {h} 255\n").into_bytes();
    for p in px.chunks(4) {
        ppm.extend_from_slice(&p[..3]);
    }
    std::fs::write(out, ppm).unwrap();
}
