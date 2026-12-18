//! Writes a PDF for print (Steps 18b, 20d): crop marks and the page
//! information line.
//! `cargo run -p document --example print_check -- out.pdf [working.pdf [ppi]]`
//! (the sample document, or a working file's first page with its pictures
//! brought down to `ppi`; without it: Original).
use document::model::Document;
use document::pdf::{print_pdf, PrintOptions};

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("usage: print_check <out.pdf> [working.pdf [ppi]]");
    let doc = match args.next() {
        Some(working) => document::load::from_pdf_bytes(&std::fs::read(&working).expect("read")).expect("a DesignApp file"),
        None => Document::sample(),
    };
    let picture_ppi = args.next().and_then(|v| v.parse::<f64>().ok());
    let options = PrintOptions {
        crop_marks: true,
        info: Some(vec!["sample.pdf   Page 1   2026-12-08 12:00".into()]),
        title: "Sample".into(),
        page_only: false,
        paper: None,
        picture_ppi,
    };
    std::fs::write(&path, print_pdf(&doc, &[0], &options).expect("print PDF")).expect("write");
    println!("{path}");
}
