//! Run: cargo run --release -p document --example save_timing -- <file.pdf> <out.pdf>
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let doc = document::file::open_checked_from_path(std::path::Path::new(&a[1])).unwrap().document;
    for _ in 0..3 {
        let t = std::time::Instant::now();
        document::file::save_to_path(&doc, std::path::Path::new(&a[2])).unwrap();
        let saved = t.elapsed().as_secs_f64() * 1000.0;
        let t = std::time::Instant::now();
        let back = document::file::open_checked_from_path(std::path::Path::new(&a[2])).unwrap().document;
        let read = t.elapsed().as_secs_f64() * 1000.0;
        println!("save {saved:.0} ms, read back {read:.0} ms, same: {}", back == doc);
    }
}
