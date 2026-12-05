//! How long saving takes with a big picture: the first save (whole file,
//! read back in full) against later saves (only the changes added to the
//! end, Step 15d-1), and a tidy-up.
//! Run: cargo run --release -p editor --example save_timing -- <empty folder>
use document::model::ObjectKind;
use document::units::Length;
use editor::session::Session;
use std::time::Instant;

fn main() {
    let lib = std::path::PathBuf::from(std::env::args().nth(1).expect("an empty folder"));
    std::fs::create_dir_all(&lib).unwrap();
    // 6000 x 4000 pixels that do not compress: a 72 MB picture.
    let mut x: u32 = 2463534242;
    let data = (0..6000 * 4000 * 3)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        })
        .collect();
    let mut doc = document::model::Document::sample_pages(1);
    let picture = document::image::ImageData::Pixels { width: 6000, height: 4000, look: document::image::Look::plain(3), data, alpha: None };
    let object = editor::images::placed(&mut doc, 0, picture, None, None, None);
    doc.pages[0].objects.push(object);
    let mut s = Session::new(doc, Some(&lib));
    s.mark_changed();
    let t = Instant::now();
    println!("first save (whole file): {:?} in {:.0} ms", s.save_now(Some(&lib)), t.elapsed().as_secs_f64() * 1000.0);
    let file = s.file().unwrap().to_path_buf();
    println!("file: {:.1} MB", std::fs::metadata(&file).unwrap().len() as f64 / 1e6);
    for k in 0..5 {
        let last = s.doc.pages[0].objects.len() - 1;
        if let ObjectKind::Rect(r) = &mut s.doc.pages[0].objects[last].kind {
            r.x = Length::from_mm(k as f64);
        }
        s.mark_changed();
        let t = Instant::now();
        let state = s.save_now(Some(&lib)).clone();
        println!("save after a move: {:?} in {:.1} ms", state, t.elapsed().as_secs_f64() * 1000.0);
    }
    println!("file: {:.1} MB, replaced parts {} bytes", std::fs::metadata(&file).unwrap().len() as f64 / 1e6, s.dead_bytes());
    let t = Instant::now();
    s.doc.pages[0].objects.pop();
    s.mark_changed();
    s.save_now(Some(&lib));
    s.tidy_now();
    println!("picture deleted, closing tidy-up: {:.0} ms, file {:.3} MB", t.elapsed().as_secs_f64() * 1000.0, std::fs::metadata(&file).unwrap().len() as f64 / 1e6);
}
