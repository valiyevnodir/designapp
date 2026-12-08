//! Dashed outlines (Step 17b): draws a test page as the window shows it and
//! writes the same page as a PDF, to compare the two (for example with
//! Ghostscript). Left column: dashes fitted to the corners; right column:
//! the same with exact lengths.
//! Run: cargo run -p render --example dash_check -- out.ppm out.pdf
use document::model::{BoxShape, Cap, Color, Corner, Dash, Document, Join, Object, ObjectKind, PathShape, Point, Segment, Stroke, StrokePlace, Style};
use document::units::Length;
use render::{Overlay, Renderer, View};

fn main() {
    let out = std::env::args().nth(1).expect("give an output picture");
    let pdf = std::env::args().nth(2).expect("give an output PDF");
    let mm = Length::from_mm;
    let mut doc = Document::new();
    doc.add_page(mm(210.0), mm(297.0));
    let blue = Color { r: 40, g: 90, b: 200 };
    let rows: [(Dash, Cap, StrokePlace, f64, Join); 5] = [
        // "4 gaps on a square": dash + gap = one side.
        (Dash::Own { dash: mm(30.0), gap: mm(20.0) }, Cap::Flat, StrokePlace::Centre, 2.0, Join::Sharp),
        (Dash::Dashed, Cap::Flat, StrokePlace::Centre, 1.5, Join::Round),
        (Dash::Dotted, Cap::Round, StrokePlace::Outside, 2.0, Join::Sharp),
        (Dash::DashDot, Cap::Square, StrokePlace::Inside, 1.0, Join::Cut),
        (Dash::Dashed, Cap::Round, StrokePlace::Centre, 1.0, Join::Sharp),
    ];
    for (i, (dash, cap, place, width, corner)) in rows.into_iter().enumerate() {
        for exact in [false, true] {
            let x = if exact { 115.0 } else { 15.0 };
            let y = 10.0 + i as f64 * 57.0;
            let mut stroke = Stroke { color: blue, width: mm(width), dash, cap, place, dash_exact: exact, join: corner, sides: None, start_arrow: None, end_arrow: None };
            if exact {
                // Exact lengths are for own lengths: the pattern as its own.
                if let [on, off] = stroke.dash_pattern()[..] {
                    stroke.dash = Dash::Own { dash: Length::from_pt(on), gap: Length::from_pt(off) };
                }
            }
            let style = Style { fill: Some(Color { r: 235, g: 235, b: 235 }), stroke: Some(stroke), image: None };
            let shape = BoxShape { x: mm(x), y: mm(y), width: mm(50.0), height: mm(if i == 4 { 30.0 } else { 50.0 }), corner: Corner { kind: corner, size: mm(8.0) }, style, turn: Default::default() };
            let kind = match i {
                4 => ObjectKind::Ellipse(shape),
                _ => ObjectKind::Rect(shape),
            };
            let id = doc.new_id();
            doc.pages[0].objects.push(Object::new(id, kind));
            if i == 4 {
                // A line beside the ellipse.
                let p = |a: f64, b: f64| Point { x: mm(a), y: mm(b) };
                let segments = vec![Segment::Move { to: p(x + 60.0, y + 5.0) }, Segment::Line { to: p(x + 90.0, y + 45.0) }];
                let id = doc.new_id();
                doc.pages[0].objects.push(Object::new(id, ObjectKind::Path(PathShape { segments, style: Style { fill: None, stroke: Some(Stroke { join: Join::Sharp, ..stroke }), image: None }, turn: Default::default() })));
            }
        }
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
