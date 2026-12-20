//! Writes a PDF for print (Steps 18b, 20d): crop marks and the page
//! information line.
//! `cargo run -p document --example print_check -- out.pdf [working.pdf [ppi [fast|smaller|jpeg [quality]]]]`
//! (the sample document, or all pages of a working file with its pictures
//! brought down to `ppi` (`original` or nothing = their own pixels), packed
//! the chosen way, cropped JPEGs cut on their grid with CUT_PICTURES=1; prints
//! how long it took).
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
    let packing = match args.next().as_deref() {
        Some("smaller") => document::model::PicturePacking::Smaller,
        Some("jpeg") => document::model::PicturePacking::Jpeg,
        _ => document::model::PicturePacking::Fast,
    };
    let quality = args.next().and_then(|v| v.parse::<u8>().ok()).unwrap_or(90);
    let options = PrintOptions {
        crop_marks: true,
        info: Some(vec!["sample.pdf   Page 1   2026-12-08 12:00".into()]),
        title: "Sample".into(),
        page_only: false,
        paper: None,
        picture_ppi,
        picture_packing: (packing, quality),
        cut_pictures: std::env::var("CUT_PICTURES").is_ok(),
    };
    let start = std::time::Instant::now();
    let all: Vec<usize> = (0..doc.pages.len()).collect();
    let pdf = print_pdf(&doc, &all, &options).expect("print PDF");
    println!("{path}: {} KB in {:.2} s", pdf.len() / 1024, start.elapsed().as_secs_f64());
    std::fs::write(&path, pdf).expect("write");
}
