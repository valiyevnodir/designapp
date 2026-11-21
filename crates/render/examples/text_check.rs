//! Draws the sample text poster (`document::text::sample_document`) as the
//! window shows it, top half of the page, for a quick visual check.
//! Run: cargo run -p render --example text_check -- out.ppm [saved.pdf]
//! (with a saved file: draws that file instead).
use render::{Overlay, Renderer, View};

fn main() {
    let out = std::env::args().nth(1).expect("give an output file");
    let doc = match std::env::args().nth(2) {
        Some(path) => document::load::from_pdf_bytes(&std::fs::read(path).unwrap()).unwrap(),
        None => document::text::sample_document(),
    };
    let (w, h) = (1400u16, 1000u16);
    // The page's top 170 mm (in points), centered on the column.
    let view = View::fit_box(w as f64, h as f64, [-297.6, 0.0, 297.6, 481.9]);
    let px = Renderer::new().render_document(&doc, 0, &Overlay::default(), view, 1.0, w, h).to_vec();
    let mut ppm = format!("P6 {w} {h} 255\n").into_bytes();
    for p in px.chunks(4) {
        ppm.extend_from_slice(&p[..3]);
    }
    std::fs::write(out, ppm).unwrap();
}
