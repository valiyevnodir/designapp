//! Writes the sample document as a PDF for print (Step 18b): crop marks and
//! the page information line. `cargo run -p document --example print_check -- out.pdf`
use document::model::Document;
use document::pdf::{print_pdf, PrintOptions};

fn main() {
    let path = std::env::args().nth(1).expect("usage: print_check <out.pdf>");
    let doc = Document::sample();
    let options = PrintOptions {
        crop_marks: true,
        info: Some(vec!["sample.pdf   Page 1   2026-12-08 12:00".into()]),
        title: "Sample".into(),
        page_only: false,
        paper: None,
    };
    std::fs::write(&path, print_pdf(&doc, &[0], &options).expect("print PDF")).expect("write");
    println!("{path}");
}
