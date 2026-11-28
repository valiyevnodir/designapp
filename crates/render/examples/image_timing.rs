//! How long redraws with pictures take, and how soon pictures are ready.
//! Run: cargo run --release -p render --example image_timing -- <file.pdf>
use render::{Overlay, Renderer, View};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

static READY: AtomicUsize = AtomicUsize::new(0);

fn main() {
    let path = std::env::args().nth(1).expect("give a DesignApp PDF");
    render::on_pictures_ready(|| {
        READY.fetch_add(1, Ordering::SeqCst);
    });
    let doc = document::file::open_checked_from_path(std::path::Path::new(&path)).unwrap().document;
    let page = &doc.pages[0];
    let mut renderer = Renderer::new();
    for (w, h, zoom) in [(1200u16, 800u16, 1.0), (1200, 800, 8.0), (1200, 800, 1.0), (1200, 800, 2.0)] {
        let mut view = View::fit(w as f64, h as f64, page);
        view.scale *= zoom;
        let before = READY.load(Ordering::SeqCst);
        let t = Instant::now();
        renderer.render_document(&doc, 0, &Overlay::default(), view, 1.0, w, h);
        let first = t.elapsed().as_secs_f64() * 1000.0;
        // Wait (up to 5 s) for pictures asked for by this frame.
        while READY.load(Ordering::SeqCst) == before && t.elapsed().as_secs() < 5 {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let ready = t.elapsed().as_secs_f64() * 1000.0;
        let frames = 20;
        let t = Instant::now();
        for _ in 0..frames {
            renderer.render_document(&doc, 0, &Overlay::default(), view, 1.0, w, h);
        }
        println!("zoom x{zoom}: first frame {first:.0} ms, picture ready after {ready:.0} ms, then {:.1} ms per redraw", t.elapsed().as_secs_f64() * 1000.0 / frames as f64);
    }
}
