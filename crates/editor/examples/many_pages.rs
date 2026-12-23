//! How a long document behaves: a different picture and a text on every
//! page; the time of one change, of the auto-save after it, and of the
//! tidy-up when closing.
//! Run: cargo run --release -p editor --example many_pages -- <empty folder> [pages]
use document::edit::Command;
use document::image::{ImageData, Look};
use document::model::{Document, Object, ObjectKind};
use document::text::{CharStyle, ParagraphStyle, Story, TextFrame, TextSizing};
use document::units::Length;
use editor::session::Session;
use std::time::Instant;

fn main() {
    let lib = std::path::PathBuf::from(std::env::args().nth(1).expect("an empty folder"));
    let pages: usize = std::env::args().nth(2).map_or(1000, |n| n.parse().expect("a number of pages"));
    std::fs::create_dir_all(&lib).unwrap();
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1000.0;
    let mm = Length::from_mm;
    let mut doc = Document::sample_pages(pages);
    // 200 x 150 pixels that do not compress, different on every page.
    let mut x: u32 = 2463534242;
    for i in 0..pages {
        let data = (0..200 * 150 * 3)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x as u8
            })
            .collect();
        let picture = ImageData::Pixels { width: 200, height: 150, look: Look::plain(3), data, alpha: None };
        let picture = editor::images::placed(&mut doc, i, picture, None, None, None);
        let story = Story::plain(&format!("Page {i}: {}", "some words under the picture. ".repeat(20)), CharStyle::standard(), ParagraphStyle::standard());
        let frame = TextFrame {
            x: mm(20.0),
            y: mm(210.0),
            width: mm(170.0),
            height: mm(20.0),
            sizing: TextSizing::AutoHeight,
            valign: Default::default(),
            trim: Default::default(),
            turn: Default::default(),
            story,
        };
        let id = doc.new_id();
        doc.pages[i].objects = vec![picture, Object::new(id, ObjectKind::Text(frame))];
    }
    let id = doc.pages[pages / 2].objects[0].id;
    let mut s = Session::new(doc, Some(&lib));
    s.mark_changed();
    let t = Instant::now();
    println!("{pages} pages, first save: {:?} in {:.0} ms", s.save_now(Some(&lib)).clone(), ms(t));
    for _ in 0..4 {
        let t = Instant::now();
        Command::Move { ids: vec![id], dx: mm(1.0), dy: mm(0.0) }.apply(&mut s.doc).unwrap();
        let change = ms(t);
        s.mark_changed();
        let t = Instant::now();
        let state = s.save_now(Some(&lib)).clone();
        println!("one change {change:.1} ms, auto-save {state:?} in {:.0} ms", ms(t));
    }
    let t = Instant::now();
    s.tidy_now();
    println!("tidy-up when closing: {:.0} ms", ms(t));
}
