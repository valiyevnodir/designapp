use document::model::Document;
use document::pdf::to_pdf_bytes;

fn main() {
    let bytes = to_pdf_bytes(&Document::sample()).expect("could not build PDF");
    std::fs::write("target/sample.pdf", bytes).expect("could not write target/sample.pdf");
    println!("Wrote target/sample.pdf");
}
