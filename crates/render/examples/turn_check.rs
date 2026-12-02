//! Turned and mirrored shapes (Step 16): draws a test page as the window
//! shows it and writes the same page as a PDF, to compare the two (for
//! example with Ghostscript).
//! Run: cargo run -p render --example turn_check -- out.ppm out.pdf [saved.pdf]
//! (with a saved file: that file's first page is turned instead of the
//! sample text poster).
use document::model::{Object, ObjectKind};
use document::turn::{Turn, DEGREE};
use render::{Overlay, Renderer, View};

fn main() {
    let out = std::env::args().nth(1).expect("give an output picture");
    let pdf = std::env::args().nth(2).expect("give an output PDF");
    let mut doc = match std::env::args().nth(3) {
        Some(path) => document::load::from_pdf_bytes(&std::fs::read(path).unwrap()).unwrap(),
        None => document::text::sample_document(),
    };
    let turn = |degrees: i64, flip_x: bool| Turn { angle: degrees * DEGREE, flip_x, flip_y: false };
    // Turn every object of the sample: shapes 30 degrees, text -15, the
    // triangle mirrored.
    fn each(objects: &mut [Object], f: &mut impl FnMut(&mut ObjectKind)) {
        for o in objects {
            f(&mut o.kind);
            if let Some(c) = o.children_mut() {
                each(c, f);
            }
        }
    }
    let mut n = 0;
    each(&mut doc.pages[0].objects, &mut |k| {
        n += 1;
        let new = match k {
            ObjectKind::Text(_) => turn(-15, false),
            ObjectKind::Path(_) => turn(0, true),
            _ => turn(30 + n, false),
        };
        if let Some(t) = document::turn::turn_mut(k) {
            *t = new;
        }
    });
    document::layout::relayout(&mut doc);
    std::fs::write(&pdf, document::pdf::to_pdf_bytes(&doc).unwrap()).unwrap();
    let (w, h) = (1190u16, 1684u16);
    let page = &doc.pages[0];
    // Pages lie centered on the column (x = 0 in the middle).
    let half = page.width.to_pt() / 2.0;
    let view = View::fit_box(w as f64, h as f64, [-half, 0.0, half, page.height.to_pt()]);
    let mut renderer = Renderer::new();
    // Pictures are read in the background: draw once, wait, draw again.
    renderer.render_document(&doc, 0, &Overlay::default(), view, 1.0, w, h);
    std::thread::sleep(std::time::Duration::from_secs(3));
    let px = renderer.render_document(&doc, 0, &Overlay::default(), view, 1.0, w, h).to_vec();
    let mut ppm = format!("P6 {w} {h} 255\n").into_bytes();
    for p in px.chunks(4) {
        ppm.extend_from_slice(&p[..3]);
    }
    std::fs::write(out, ppm).unwrap();
}
