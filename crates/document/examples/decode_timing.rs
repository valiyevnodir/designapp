//! Run: cargo run --release -p document --example decode_timing -- <picture>
fn main() {
    let path = std::env::args().nth(1).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let t = std::time::Instant::now();
    let imported = document::image::import(&bytes).unwrap();
    println!("import (checks by reading it): {:.0} ms", t.elapsed().as_secs_f64() * 1000.0);
    let t = std::time::Instant::now();
    let (w, h, _) = imported.data.rgba().unwrap();
    println!("read pixels {w} x {h}: {:.0} ms", t.elapsed().as_secs_f64() * 1000.0);
    let t = std::time::Instant::now();
    let _ = imported.data.key();
    println!("key: {:.0} ms", t.elapsed().as_secs_f64() * 1000.0);
}
