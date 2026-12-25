//! How a long document behaves: a different picture and a text on every
//! page; the time and the highest memory use (Linux) of adding the pages,
//! one change, the auto-save after it, the tidy-up and opening.
//! Run: cargo run --release -p editor --example many_pages -- <empty folder> [pages] [picture KB]
//! With 1000 pages of 1500 KB it writes 1.5 GB (3 GB for a moment): use a
//! folder on the real disk.
use document::edit::Command;
use document::image::{ImageData, Look};
use document::model::{Document, Object, ObjectKind};
use document::text::{CharStyle, ParagraphStyle, Story, TextFrame, TextSizing};
use document::units::Length;
use editor::session::Session;
use std::time::Instant;

/// This program's memory now and at its highest since the last call, in MB
/// (without file contents the system keeps by itself).
fn memory() -> String {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let mb = |name: &str| status.lines().find(|l| l.starts_with(name)).and_then(|l| l.split_whitespace().nth(1)?.parse::<f64>().ok()).unwrap_or(0.0) / 1024.0;
    let text = format!("memory {:.0} MB, highest {:.0} MB", mb("VmRSS"), mb("VmHWM"));
    let _ = std::fs::write("/proc/self/clear_refs", "5");
    text
}

fn main() {
    let lib = std::path::PathBuf::from(std::env::args().nth(1).expect("an empty folder"));
    let number = |n: usize, usual: usize| std::env::args().nth(n).map_or(usual, |t| t.parse().expect("a number"));
    let (pages, kb) = (number(2, 1000), number(3, 90));
    std::fs::create_dir_all(&lib).unwrap();
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1000.0;
    let mm = Length::from_mm;
    let (width, height) = (500u32, (kb * 1000 / 1500).max(1) as u32);
    // Bytes that do not compress, different on every page.
    let mut x: u64 = 88172645463325252;
    let mut noise = |n: usize| -> Vec<u8> {
        let mut out = Vec::with_capacity(n + 8);
        while out.len() < n {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            out.extend_from_slice(&x.to_le_bytes());
        }
        out.truncate(n);
        out
    };
    let size = width as usize * height as usize * 3;
    let mut s = Session::new(Document::sample_pages(pages), Some(&lib));
    println!("start: {}", memory());
    let t = Instant::now();
    for i in 0..pages {
        // Every second one as a JPEG would be: its header, then the bytes.
        let data = if i % 2 == 0 {
            ImageData::Pixels { width, height, look: Look::plain(3), data: noise(size), alpha: None }
        } else {
            let [w, h] = [(width as u16).to_be_bytes(), (height as u16).to_be_bytes()];
            let mut bytes = vec![0xFF, 0xD8, 0xFF, 0xC0, 0, 17, 8, h[0], h[1], w[0], w[1], 3, 1, 0x11, 0, 2, 0x11, 0, 3, 0x11, 0, 0xFF, 0xDA, 0, 2];
            bytes.extend(noise(size));
            ImageData::Jpeg { bytes, width, height, components: 3, orientation: 1 }
        };
        let picture = editor::images::placed(&mut s.doc, i, data, None, None, None);
        let story = Story::plain(&format!("Page {i}: {}", "some words under the picture. ".repeat(20)), CharStyle::standard(), ParagraphStyle::standard());
        let frame = TextFrame {
            flow: Default::default(), x: mm(20.0),
            y: mm(210.0),
            width: mm(170.0),
            height: mm(20.0),
            sizing: TextSizing::AutoHeight,
            valign: Default::default(),
            trim: Default::default(),
            turn: Default::default(),
            story,
        };
        let id = s.doc.new_id();
        s.doc.pages[i].objects = vec![picture, Object::new(id, ObjectKind::Text(frame))];
        if i % 100 == 99 || i + 1 == pages {
            s.mark_changed();
            s.save_now(Some(&lib));
        }
    }
    println!("{pages} pages placed 100 at a time, {:?} in {:.0} ms: {}", s.state(), ms(t), memory());
    let id = s.doc.pages[pages / 2].objects[0].id;
    for _ in 0..4 {
        let t = Instant::now();
        Command::Move { ids: vec![id], dx: mm(1.0), dy: mm(0.0) }.apply(&mut s.doc).unwrap();
        let change = ms(t);
        s.mark_changed();
        let t = Instant::now();
        let state = s.save_now(Some(&lib)).clone();
        println!("one change {change:.1} ms, auto-save {state:?} in {:.0} ms: {}", ms(t), memory());
    }
    println!("replaced parts in the file: {:.0} MB", s.dead_bytes() as f64 / 1e6);
    let t = Instant::now();
    s.tidy_now();
    println!("tidy-up when closing: {:.0} ms, {} MB left over: {}", ms(t), s.dead_bytes() / 1_000_000, memory());
    let before = s.doc.clone();
    let path = s.file().unwrap().to_path_buf();
    drop(s);
    memory();
    let t = Instant::now();
    let back = document::file::open_checked_from_path(&path).unwrap();
    println!("opening: {:.0} ms, {:?}: {}", ms(t), back.status, memory());
    assert!(back.document.pages == before.pages && back.layout.is_some(), "the same document");
}
