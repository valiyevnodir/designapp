//! How long one typed letter takes in a long linked book (Step 22).
//! Run: cargo run --release -p editor --example long_story [-- pages]
use document::model::Document;
use document::text::{Caret, CharStyle, ParagraphStyle, Story};
use editor::story_view::StoryView;
use editor::text_edit::TextEdit;
use std::time::Instant;

fn main() {
    let pages: usize = std::env::args().nth(1).and_then(|v| v.parse().ok()).unwrap_or(300);
    let mut doc = Document::new();
    let size = doc.page_size;
    doc.add_page(size.width, size.height);
    let mut history = document::history::History::default();
    let (command, id) = editor::flow::fill_pages(&mut doc, 0).expect("a frame");
    history.execute(&mut doc, command).unwrap();
    let paragraph = format!("{}\n", "The quick brown fox jumps over the lazy dog while the press prints another page. ".repeat(6));
    let story = Story::plain(&paragraph.repeat(pages * 9), CharStyle::standard(), ParagraphStyle::standard());
    let mut edit = TextEdit::new(&doc, id, 0, false).expect("typing");
    let t = Instant::now();
    edit.paste_story(&mut doc, &mut history, &serde_json::to_string(&story).unwrap());
    println!("{} letters, {} pages: pasted in {:?}", story.text.len(), doc.pages.len(), t.elapsed());
    let mut view = StoryView::default();
    for (name, at) in [("start", 40), ("middle", story.text.len() / 2), ("end", story.text.len() - 40)] {
        edit.anchor = at;
        edit.caret = Caret::at(at);
        let (mut slowest, mut all, mut side) = (0.0f64, 0.0, 0.0);
        for _ in 0..20 {
            let t = Instant::now();
            edit.insert(&mut doc, &mut history, "a");
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            slowest = slowest.max(ms);
            all += ms;
            let t = Instant::now();
            let story = &document::flow::text_frame(&doc, id).unwrap().story;
            view.update(story, 300.0, 16.0);
            view.caret_line(&doc, id, story, edit.caret);
            side += t.elapsed().as_secs_f64() * 1000.0;
        }
        println!("{name}: {:.1} ms a letter (slowest {slowest:.1}), story editor {:.1} ms", all / 20.0, side / 20.0);
    }
}
