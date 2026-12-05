fn main() {
    let path = std::env::args().nth(1).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let imported = document::image::import(&bytes).unwrap();
    let mut doc = document::model::Document::new();
    doc.remember_import(&imported, None);
    let key = doc.add_image(imported.data);
    let t = std::time::Instant::now();
    let (w, _w) = document::picture_file::part_file(&doc, &key, [0.0, 0.0, 1.0, 1.0], 300.0).unwrap();
    println!("whole {} bytes in {:?}", w.len(), t.elapsed());
    let t = std::time::Instant::now();
    let (file, ext) = document::picture_file::part_file(&doc, &key, [0.1, 0.1, 0.9, 0.9], 300.0).unwrap();
    println!("{ext} {} bytes in {:?}", file.len(), t.elapsed());
}
