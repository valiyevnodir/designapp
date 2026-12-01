//! A working file saved once in full and then three more times by adding
//! only the changes to its end (Step 15d-1), to check that other programs
//! read the newest version.
//! Run: cargo run -p document --example incremental_sample -- out.pdf
use document::model::ObjectKind;
use document::units::Length;

fn main() {
    let out = std::path::PathBuf::from(std::env::args().nth(1).expect("an output file"));
    let mut doc = document::text::sample_document();
    let mut layout = document::file::save_whole_with_layout(&doc, &out).unwrap();
    for step in 1..=3 {
        // Move the first shape 20 mm to the right each time.
        if let Some(o) = doc.pages[0].objects.iter_mut().find(|o| matches!(o.kind, ObjectKind::Rect(_) | ObjectKind::Ellipse(_))) {
            if let ObjectKind::Rect(r) | ObjectKind::Ellipse(r) = &mut o.kind {
                r.x = r.x + Length::from_mm(20.0);
            }
        }
        let update = document::update::update_bytes(&doc, &layout).unwrap();
        document::file::append_to_path(&out, layout.len, &update.bytes).unwrap();
        layout = update.layout;
        println!("save {step}: added {} bytes", update.bytes.len());
    }
    let back = document::file::open_from_path(&out).unwrap();
    println!("reads back as the newest version: {}", back.pages == doc.pages);
}
