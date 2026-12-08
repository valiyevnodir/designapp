//! Arrowheads (Step 17c): draws a test page as the window shows it and
//! writes the same page as a PDF, to compare the two (for example with
//! Ghostscript). Every head at both ends, flat/round/square ends, a dashed
//! line, a slanted line and a curve.
//! Run: cargo run -p render --example arrow_check -- out.ppm out.pdf
use document::model::{Arrowhead, Cap, Color, Dash, Document, Head, Object, ObjectKind, PathShape, Point, Segment, Stroke, Style};
use document::units::Length;
use render::{Overlay, Renderer, View};

fn main() {
    let out = std::env::args().nth(1).expect("give an output picture");
    let pdf = std::env::args().nth(2).expect("give an output PDF");
    let mm = Length::from_mm;
    let pt = |x: f64, y: f64| Point { x: mm(x), y: mm(y) };
    let mut doc = Document::new();
    doc.add_page(mm(210.0), mm(297.0));
    let blue = Color { r: 40, g: 90, b: 200 };
    let mut add = |segments: Vec<Segment>, stroke: Stroke| {
        let style = Style { fill: None, stroke: Some(stroke), image: None };
        let id = doc.new_id();
        doc.pages[0].objects.push(Object::new(id, ObjectKind::Path(PathShape { segments, style, turn: Default::default() })));
    };
    let caps = [Cap::Flat, Cap::Round, Cap::Square];
    for (i, head) in Head::ALL.into_iter().enumerate() {
        for (j, cap) in caps.into_iter().enumerate() {
            let y = 20.0 + i as f64 * 25.0 + j as f64 * 7.0;
            let size = if j == 2 { 150 } else { 100 };
            let stroke = Stroke { color: blue, width: mm(1.0), cap, start_arrow: Some(Arrowhead::new(head)), end_arrow: Some(Arrowhead { head, size }), ..Default::default() };
            add(vec![Segment::Move { to: pt(20.0, y) }, Segment::Line { to: pt(120.0, y) }], stroke);
        }
    }
    let arrow = Some(Arrowhead::new(Head::Arrow));
    add(vec![Segment::Move { to: pt(140.0, 20.0) }, Segment::Line { to: pt(190.0, 80.0) }], Stroke { color: blue, width: mm(1.5), end_arrow: arrow, start_arrow: Some(Arrowhead::new(Head::Circle)), ..Default::default() });
    add(vec![Segment::Move { to: pt(20.0, 190.0) }, Segment::Line { to: pt(190.0, 190.0) }], Stroke { color: blue, width: mm(1.0), dash: Dash::Dashed, end_arrow: arrow, start_arrow: Some(Arrowhead::new(Head::OpenArrow)), ..Default::default() });
    add(
        vec![Segment::Move { to: pt(20.0, 260.0) }, Segment::Curve { c1: pt(60.0, 200.0), c2: pt(140.0, 290.0), to: pt(190.0, 220.0) }],
        Stroke { color: blue, width: mm(1.0), end_arrow: Some(Arrowhead::new(Head::Triangle)), start_arrow: Some(Arrowhead::new(Head::Bar)), ..Default::default() },
    );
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
