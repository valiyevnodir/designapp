//! How long pasting, bold, typing and dragging a photo take in a long text
//! (Step 22). Every paragraph is different, as in a real book.
//! Run: cargo run -p editor --example long_story [-- pages [frame]]
//! (`frame`: all of it in one ordinary frame; a third word: write it to this
//! PDF; a fourth: with this photo over the text.)
use document::model::{BoxShape, Color, Document, Object, ObjectKind, Style};
use document::text::{Caret, CharStyle, ParagraphStyle, Story, TextFrame, TextSizing};
use document::units::Length;
use document::wrap::{Wrap, WrapKind};
use editor::text_edit::TextEdit;
use editor::text_style::{change_frames, toggle_bold, toggle_italic, FrameChange};
use std::time::Instant;

fn main() {
    let pages: usize = std::env::args().nth(1).and_then(|v| v.parse().ok()).unwrap_or(250);
    let one = std::env::args().nth(2).is_some_and(|a| a == "frame");
    let mut doc = Document::new();
    let size = doc.page_size;
    doc.add_page(size.width, size.height);
    let mut history = document::history::History::default();
    let mm = Length::from_mm;
    let id = if one {
        let id = doc.new_id();
        let story = Story::plain("", CharStyle::standard(), ParagraphStyle::standard());
        let frame = TextFrame { x: mm(10.0), y: mm(10.0), width: mm(190.0), height: mm(277.0), sizing: TextSizing::Fixed, valign: Default::default(), trim: Default::default(), story, flow: Default::default(), turn: Default::default() };
        doc.pages[0].objects.push(Object::new(id, ObjectKind::Text(frame)));
        id
    } else {
        let (command, id) = editor::flow::fill_pages(&mut doc, 0).expect("a frame");
        history.execute(&mut doc, command).unwrap();
        id
    };
    let words = ["paper", "light", "window", "garden", "evening", "letters", "press", "river", "small", "quiet", "stone", "ink", "page", "margin", "book", "reader"];
    let mut seed = 5u64;
    let mut random = move |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    let mut text = String::new();
    while text.len() < pages * 4300 {
        let n = 5 + random(130);
        for _ in 0..n {
            text.push_str(words[random(words.len())]);
            text.push(' ');
        }
        text.push('\n');
    }
    let time = |name: &str, f: &mut dyn FnMut()| {
        let t = Instant::now();
        f();
        println!("{name}: {:.0} ms", t.elapsed().as_secs_f64() * 1000.0);
    };
    let mut edit = TextEdit::new(&doc, id, 0, false).expect("typing");
    println!("{} letters, {} paragraphs", text.len(), text.lines().count());
    time("paste", &mut || assert!(edit.paste_text(&mut doc, &mut history, &text)));
    println!("  {} pages", doc.pages.len());
    if let Some(path) = std::env::args().nth(3) {
        if let Some(photo) = std::env::args().nth(4) {
            let data = document::image::import(&std::fs::read(photo).unwrap()).unwrap().data;
            let fill = document::model::ImageFill { image: doc.add_image(data), mode: document::model::ImageMode::Fit, crop: None, tile_width: None, clear: None };
            let style = Style { fill: None, stroke: None, image: Some(fill) };
            let id = doc.new_id();
            let mut o = Object::new(id, ObjectKind::Rect(BoxShape { x: mm(60.0), y: mm(60.0), width: mm(80.0), height: mm(80.0), corner: Default::default(), style, turn: Default::default() }));
            o.wrap = Some(Wrap::new(WrapKind::Shape));
            doc.pages[0].objects.push(o);
            document::layout::relayout(&mut doc);
        }
        std::fs::write(path, document::pdf::to_pdf_bytes(&doc).unwrap()).unwrap();
        return;
    }
    edit.select_all(&doc);
    time("bold", &mut || assert!(toggle_bold(&mut doc, &mut history, &[id], Some(&mut edit))));
    time("italic", &mut || assert!(toggle_italic(&mut doc, &mut history, &[id], Some(&mut edit))));
    time("undo", &mut || drop(history.undo(&mut doc)));
    edit.anchor = text.len() / 3;
    edit.caret = Caret::at(text.len() / 3);
    time("20 letters", &mut || (0..20).for_each(|_| assert!(edit.insert(&mut doc, &mut history, "a"))));
    time("10 steps of dragging the column gap on all pages", &mut || {
        change_frames(&mut doc, &mut history, &[id], None, FrameChange::Columns(2), true);
        document::text::keep_shaped(true);
        for i in 0..10 {
            change_frames(&mut doc, &mut history, &[id], None, FrameChange::Gap(mm(5.0 + i as f64)), true);
        }
        document::text::keep_shaped(false);
    });
    time("undo them", &mut || (0..11).for_each(|_| drop(history.undo(&mut doc))));
    // The auto-save after a letter at the start and one at the end.
    let lib = std::env::temp_dir().join(format!("long_story_{}", std::process::id()));
    std::fs::create_dir_all(&lib).unwrap();
    let mut session = editor::session::Session::new(doc, Some(&lib));
    session.mark_changed();
    time("first save", &mut || assert_eq!(*session.save_now(Some(&lib)), editor::session::SaveState::Saved));
    for (name, at) in [("start", 50), ("end", text.len() - 50)] {
        edit.anchor = at;
        edit.caret = Caret::at(at);
        edit.insert(&mut session.doc, &mut history, "b");
        session.mark_changed();
        time(&format!("save after a letter at the {name}"), &mut || assert_eq!(*session.save_now(Some(&lib)), editor::session::SaveState::Saved));
    }
    let mut doc = session.doc.clone();
    std::fs::remove_dir_all(&lib).unwrap();
    let photo = doc.new_id();
    let style = Style { fill: Some(Color { r: 9, g: 9, b: 9 }), stroke: None, image: None };
    let mut o = Object::new(photo, ObjectKind::Ellipse(BoxShape { x: mm(60.0), y: mm(60.0), width: mm(70.0), height: mm(70.0), corner: Default::default(), style, turn: Default::default() }));
    o.wrap = Some(Wrap::new(WrapKind::Shape));
    doc.pages[0].objects.push(o);
    document::layout::relayout(&mut doc);
    time("20 steps of dragging a shape over the text", &mut || {
        for i in 0..20 {
            document::edit::translate_object(doc.find_object_mut(photo).unwrap(), mm(1.3), mm(0.7 + i as f64 * 0.1));
            document::layout::relayout(&mut doc);
            // (What the window draws next.)
            document::text::layout(&doc, document::flow::text_frame(&doc, id).unwrap());
        }
    });
}
