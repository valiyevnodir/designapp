//! How long one redraw takes. Run: cargo run --release -p render --example timing
use document::model::{BoxShape, Color, Document, Object, ObjectKind, Style};
use document::units::Length;
use render::{Overlay, Renderer, View};
use std::time::Instant;

fn main() {
    // The sample page, plus 300 small rectangles, so the page is busy.
    let mut doc = Document::sample();
    for i in 0..300 {
        let id = doc.new_id();
        doc.pages[0].objects.push(Object::new(
            id,
            ObjectKind::Rect(BoxShape { turn: Default::default(),
                x: Length::from_mm(10.0 + (i % 20) as f64 * 9.5),
                y: Length::from_mm(150.0 + (i / 20) as f64 * 8.0),
                width: Length::from_mm(8.0),
                height: Length::from_mm(6.0),
                corner: document::model::Corner::default(),
                style: Style::fill(Color { r: (i * 7 % 255) as u8, g: 120, b: 80 }),
            }),
        ));
    }
    let page = &doc.pages[0];
    let mut renderer = Renderer::new();
    for (w, h) in [(1200u16, 800u16), (2400, 1600)] {
        let view = View::fit(w as f64, h as f64, page);
        renderer.render(page, &Overlay::default(), view, 1.0, w, h); // first frame sets things up
        let frames = 50;
        let start = Instant::now();
        for _ in 0..frames {
            renderer.render(page, &Overlay::default(), view, 1.0, w, h);
        }
        let ms = start.elapsed().as_secs_f64() * 1000.0 / frames as f64;
        println!("{w} x {h} pixels, {} objects: {ms:.1} ms per redraw", page.objects.len());
    }
}
