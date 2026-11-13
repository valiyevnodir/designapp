//! Draws a few number labels into a picture (a quick visual check).
//! Run: cargo run -p render --example label_check -- out.ppm
use document::model::Document;
use document::units::Length;
use render::{Overlay, Renderer, View};

fn main() {
    let out = std::env::args().nth(1).expect("give an output file");
    let mut doc = Document::new();
    doc.add_page(Length::from_pt(200.0), Length::from_pt(80.0));
    let overlay = Overlay {
        labels: vec![
            (40.0, 20.0, "0123456789".into()),
            (40.0, 45.0, "12.5".into()),
            (120.0, 45.0, "-0.35".into()),
            (40.0, 65.0, "217".into()),
        ],
        ..Overlay::default()
    };
    let view = View { scale: 2.0, left: 10.0, top: 10.0 };
    let (w, h) = (440u16, 200u16);
    let px = Renderer::new().render(&doc.pages[0], &overlay, view, 1.0, w, h).to_vec();
    let mut ppm = format!("P6 {w} {h} 255\n").into_bytes();
    for p in px.chunks(4) {
        ppm.extend_from_slice(&p[..3]);
    }
    std::fs::write(out, ppm).unwrap();
}
