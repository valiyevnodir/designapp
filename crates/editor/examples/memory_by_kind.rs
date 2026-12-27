//! What each kind of thing takes in memory, and how long getting it takes
//! from memory and from the disk (Linux only: reads /proc).
//! Run: cargo run --release -p editor --example memory_by_kind -- <empty folder on the real disk>
use document::model::{BoxShape, Document, Object, ObjectKind, Style};
use document::text::{CharStyle, ParagraphStyle, Story, TextFrame, TextSizing};
use document::units::Length;
use std::hint::black_box;
use std::io::{Read, Seek, SeekFrom, Write};
use std::time::Instant;

/// Memory of this program now, in KB.
fn used() -> f64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap();
    s.lines().find(|l| l.starts_with("RssAnon")).and_then(|l| l.split_whitespace().nth(1)).unwrap().parse().unwrap()
}

fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).expect("an empty folder"));
    let mm = Length::from_mm;
    const SHAPES: usize = 100_000;
    const TEXTS: usize = 2_000;
    let mut doc = Document::sample_pages(1000);
    for p in &mut doc.pages {
        p.objects.clear();
    }
    let start = used();
    for i in 0..SHAPES {
        let shape = BoxShape { turn: Default::default(), x: mm(1.0), y: mm(1.0), width: mm(9.0), height: mm(9.0), corner: Default::default(), style: Style { image: None, fill: None, stroke: None } };
        let id = doc.new_id();
        doc.pages[i % 1000].objects.push(Object::new(id, ObjectKind::Rect(shape)));
    }
    let shapes = used();
    for i in 0..TEXTS {
        let story = Story::plain(&format!("{i} {}", "some words in a paragraph of text. ".repeat(57)), CharStyle::standard(), ParagraphStyle::standard());
        let frame = TextFrame { flow: Default::default(), x: mm(20.0), y: mm(20.0), width: mm(170.0), height: mm(20.0), sizing: TextSizing::AutoHeight, valign: Default::default(), trim: Default::default(), turn: Default::default(), story };
        let id = doc.new_id();
        doc.pages[i % 1000].objects.push(Object::new(id, ObjectKind::Text(frame)));
    }
    let texts = used();
    let t = Instant::now();
    document::layout::relayout(&mut doc);
    let laying = t.elapsed().as_secs_f64() * 1e6 / TEXTS as f64;
    let layouts = used();
    println!("shape:              {:.2} KB each, {:.0} MB for {SHAPES}", (shapes - start) / SHAPES as f64, (shapes - start) / 1024.0);
    println!("text (2,000 letters): {:.1} KB each, {:.0} MB for {TEXTS}", (texts - shapes) / TEXTS as f64, (texts - shapes) / 1024.0);
    println!("its letter places:  {:.1} KB each, {:.0} MB for {TEXTS}; working them out {laying:.0} us", (layouts - texts) / TEXTS as f64, (layouts - texts) / 1024.0);

    // Reading: every shape in memory, against small and photo-sized reads
    // spread over a file that is not in the system's own cache.
    let t = Instant::now();
    for p in &doc.pages {
        for o in &p.objects {
            black_box(o.id);
        }
    }
    println!("one object from memory: {:.4} us", t.elapsed().as_secs_f64() * 1e6 / (SHAPES + TEXTS) as f64);
    let path = dir.join("read-test");
    let mut f = std::fs::File::create(&path).unwrap();
    let mut x = 88172645463325252u64;
    let block: Vec<u8> = (0..1 << 20).map(|_| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x as u8 }).collect();
    for _ in 0..1024 {
        f.write_all(&block).unwrap();
    }
    f.sync_all().unwrap();
    drop(f);
    for (what, size, count) in [("small object (4 KB)", 4096usize, 2000u64), ("photo (1.5 MB)", 1_500_000, 200)] {
        let ok = std::process::Command::new("dd").arg(format!("of={}", path.display())).args(["oflag=nocache", "conv=notrunc,fdatasync", "count=0", "status=none"]).status().unwrap();
        assert!(ok.success());
        let mut f = std::fs::File::open(&path).unwrap();
        let mut buf = vec![0u8; size];
        let t = Instant::now();
        for i in 0..count {
            f.seek(SeekFrom::Start((i * 7919 * 65536) % ((1 << 30) - size as u64))).unwrap();
            f.read_exact(&mut buf).unwrap();
        }
        println!("{what} from the disk: {:.0} us", t.elapsed().as_secs_f64() * 1e6 / count as f64);
    }
    let _ = std::fs::remove_file(&path);
}
