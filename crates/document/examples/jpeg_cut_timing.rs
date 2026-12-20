//! Cuts a JPEG without loss and says how long it took:
//! `cargo run --release -p document --example jpeg_cut_timing -- in.jpg out.jpg left top right bottom`
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let bytes = std::fs::read(&a[0]).expect("read");
    let n = |i: usize| a[i].parse::<u32>().expect("a number");
    let start = std::time::Instant::now();
    let (out, kept) = document::jpeg_cut::cut(&bytes, (n(2), n(3), n(4), n(5)), false).expect("this JPEG cannot be cut");
    println!("{} KB -> {} KB, kept {kept:?}, {:.2} s", bytes.len() / 1024, out.len() / 1024, start.elapsed().as_secs_f64());
    std::fs::write(&a[1], out).expect("write");
}
