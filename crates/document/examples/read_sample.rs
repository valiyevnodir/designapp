use document::load::from_pdf_bytes;

fn main() {
    let bytes = std::fs::read("target/sample.pdf")
        .expect("target/sample.pdf not found; run make_sample first");
    match from_pdf_bytes(&bytes) {
        Ok(doc) => {
            println!("Loaded OK: {} page(s)", doc.pages.len());
            println!("{doc:#?}");
        }
        Err(e) => println!("Could not load: {e}"),
    }
}
