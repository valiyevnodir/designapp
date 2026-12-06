//! Prints the layers DesignApp finds in a layered TIFF or a .psd file.
//! `cargo run --release -p document --example layers_info -- <file>...`
use document::layers::{read, LayerItem};

fn show(items: &[LayerItem], depth: usize) {
    for item in items.iter().rev() {
        match item {
            LayerItem::Picture { name, left, top, data, hidden, blend } => {
                let (w, h) = data.raw_size();
                println!("{}{name}  {w} x {h} at {left},{top}{}{}", "  ".repeat(depth), if *hidden { "  (hidden)" } else { "" }, if blend != "norm" { format!("  [{blend}]") } else { String::new() });
            }
            LayerItem::Folder { name, items, hidden, .. } => {
                println!("{}▸ {name}{}", "  ".repeat(depth), if *hidden { "  (hidden)" } else { "" });
                show(items, depth + 1);
            }
        }
    }
}

fn main() {
    for path in std::env::args().skip(1) {
        let bytes = std::fs::read(&path).unwrap();
        let t = std::time::Instant::now();
        match read(&bytes) {
            Some(l) => {
                println!("{path}: {} x {} ({:?})", l.width, l.height, t.elapsed());
                show(&l.items, 1);
            }
            None => println!("{path}: no layers found"),
        }
        if bytes.starts_with(b"8BPS") {
            println!("  merged picture: {}", document::layers::psd_picture(&bytes).map_or("cannot be read".into(), |(d, ppi)| format!("{:?} ppi {ppi:?}", d.raw_size())));
        }
    }
}
