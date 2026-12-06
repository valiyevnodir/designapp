//! Opens a layered picture file (layered TIFF or .psd) as a document, saves
//! it and reports how long that took (Step 15f-2).
//! Run: cargo run --release -p editor --example layered_save -- <picture> <empty folder>
use editor::session::Session;
use std::time::Instant;

fn main() {
    let mut args = std::env::args().skip(1);
    let path = std::path::PathBuf::from(args.next().expect("a picture file"));
    let lib = std::path::PathBuf::from(args.next().expect("an empty folder"));
    std::fs::create_dir_all(&lib).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let t = Instant::now();
    let imported = document::image::import(&bytes).unwrap();
    println!("read in {:.0} ms, layers: {}", t.elapsed().as_secs_f64() * 1000.0, imported.layers.is_some());
    let name = path.file_name().map(|n| n.to_string_lossy().to_string());
    let doc = editor::images::picture_document(vec![(imported, name)]);
    let mut s = Session::new(doc, Some(&lib));
    s.mark_changed();
    let t = Instant::now();
    println!("first save: {:?} in {:.0} ms", s.save_now(Some(&lib)), t.elapsed().as_secs_f64() * 1000.0);
}
