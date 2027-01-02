//! How large a file with one line of text in a font gets, and how long
//! saving takes: `cargo run -p document --example whole_fonts -- out-folder font-file...`
//! Writes a working file and a PDF for print per font.

use document::model::{Document, ObjectKind};
use document::pdf;
use std::time::Instant;

fn main() {
    let mut args = std::env::args().skip(1);
    let out = std::path::PathBuf::from(args.next().expect("a folder"));
    for (n, path) in args.enumerate() {
        let bytes = std::fs::read(&path).expect("a font file");
        let info = document::fonts::face_info(&bytes, 0).expect("a font");
        let size = bytes.len();
        let mut doc: Document = document::text::sample_document();
        doc.add_font(&path, bytes).expect("a font");
        for o in &mut doc.pages[0].objects {
            if let ObjectKind::Text(t) = &mut o.kind {
                for r in &mut t.story.runs {
                    r.style.family = info.family.clone();
                }
            }
        }
        let t = Instant::now();
        let (file, layout) = pdf::to_pdf_with_layout(&doc).expect("saved");
        let first = t.elapsed();
        let t = Instant::now();
        let again = document::update::Prepared::update(&doc, &layout).expect("prepared");
        let mut added = Vec::new();
        again.write(&mut added).expect("written");
        let second = t.elapsed();
        let print = pdf::print_pdf(&doc, &[0], &Default::default()).expect("print");
        println!("{}: font {} KB; file {} KB in {first:.2?}, next save {} KB in {second:.2?}; print {} KB", info.family, size / 1024, file.len() / 1024, added.len() / 1024, print.len() / 1024);
        std::fs::write(out.join(format!("{n}-work.pdf")), file).expect("written");
        std::fs::write(out.join(format!("{n}-print.pdf")), print).expect("written");
    }
}
