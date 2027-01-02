//! How much room the version history takes: a document's first version, then
//! small changes (an object moved, some words typed), each its own version.
//! Only reads the file. Run:
//! cargo run --release -p document --example history_size -- file.pdf ...
use document::edit::Command;
use document::history::History;
use document::model::{for_each_object, ObjectKind};
use document::units::Length;
use document::versions::{Head, PackBytes};
use std::sync::Arc;
use std::time::Instant;

fn main() {
    for path in std::env::args().skip(1) {
        let Ok(mut doc) = document::file::open_from_path(std::path::Path::new(&path)) else {
            println!("{path}: not opened");
            continue;
        };
        let size = std::fs::metadata(&path).map_or(0, |m| m.len());
        let mut history = History::new();
        history.work_in(doc.item.id);
        let mut packs = Vec::new();
        let mut save = |history: &mut History, doc: &document::model::Document| {
            let t = Instant::now();
            let done = history.unstored(doc).map(|u| u.store(&history.pieces, None)).unwrap_or_default();
            history.now_stored(done, history.changes);
            let versions = history.to_write();
            let pieces = history.pieces.clone();
            let mut p = pieces.lock().unwrap();
            let pack = p.new_pack(&Head { at: history.here(), versions: versions.clone(), gone: Vec::new() });
            packs.push(pack.len());
            assert!(p.written(PackBytes::Memory(Arc::new(pack))));
            history.written(&versions, &[]);
            t.elapsed().as_secs_f64() * 1000.0
        };
        let first = save(&mut history, &doc);
        let mut ids = Vec::new();
        for list in doc.every_list() {
            for_each_object(list, &mut |o| ids.push((o.id, matches!(o.kind, ObjectKind::Text(_)))));
        }
        let texts: Vec<_> = ids.iter().filter(|i| i.1).map(|i| i.0).collect();
        let (mut slowest, mut steps) = (0f64, 0);
        for k in 0..60usize {
            let command = if k % 2 == 1 && !texts.is_empty() {
                let Some(mut object) = doc.find_object(texts[k * 7 % texts.len()]).cloned() else { continue };
                if let ObjectKind::Text(t) = &mut object.kind {
                    let at = t.story.text.char_indices().map(|c| c.0).nth(t.story.text.chars().count() * k / 60).unwrap_or(0);
                    let style = t.story.runs[0].style.clone();
                    t.story = t.story.replace(at..at, " some more words", &style);
                }
                Command::Replace { object }
            } else {
                if ids.is_empty() {
                    break;
                }
                Command::Move { ids: vec![ids[k * 13 % ids.len()].0], dx: Length::from_mm(1.0 + k as f64), dy: Length::from_mm(0.5) }
            };
            if history.execute(&mut doc, command).is_ok() {
                slowest = slowest.max(save(&mut history, &doc));
                steps += 1;
            }
        }
        let later: usize = packs[1..].iter().sum();
        println!(
            "{}: {:.1} MB, {} pages, {} objects | first version {:.1} KB in {first:.0} ms | {steps} steps: {:.2} KB each, slowest {slowest:.0} ms",
            path.rsplit('/').next().unwrap_or(""),
            size as f64 / 1e6,
            doc.page_total(),
            ids.len(),
            packs[0] as f64 / 1024.0,
            later as f64 / 1024.0 / (steps as f64).max(1.0),
        );
    }
}
