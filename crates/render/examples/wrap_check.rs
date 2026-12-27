//! Linked frames, columns and text wrap (Step 22): draws two test pages as
//! the window shows them and writes the same pages as a PDF, to compare.
//! Run: cargo run -p render --example wrap_check -- out.ppm out.pdf cut-out.png on-white.png
//! (writes out.ppm and out.ppm.2; the photos: one with see-through parts,
//! one on white).
use document::flow::{Links, TextFlow};
use document::model::{BoxShape, Color, Corner, Document, ImageFill, ImageMode, Object, ObjectKind, Style};
use document::text::{CharStyle, ParagraphStyle, Story, TextFrame, TextSizing};
use document::units::Length;
use document::wrap::{Wrap, WrapKind, WrapSide};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [out, pdf, cut_out, on_white] = &args[..] else { panic!("give: out.ppm out.pdf cut-out.png on-white.png") };
    let mm = Length::from_mm;
    let mut doc = Document::new();
    doc.add_page(mm(210.0), mm(297.0));
    doc.add_page(mm(210.0), mm(297.0));
    let words = "The quick brown fox jumps over the lazy dog while the press prints another quiet page of the book. ";
    let paragraph = format!("{}\n", words.repeat(5));
    let story = Story::plain(paragraph.repeat(19).trim_end(), CharStyle { size: Length::from_pt(10.0), ..CharStyle::standard() }, ParagraphStyle::standard());
    let frame = |x: f64, y: f64, w: f64, h: f64, story: Story, flow: TextFlow| {
        ObjectKind::Text(TextFrame { x: mm(x), y: mm(y), width: mm(w), height: mm(h), sizing: TextSizing::Fixed, valign: Default::default(), trim: Default::default(), story, flow, turn: Default::default() })
    };
    let (a, b, c) = (doc.new_id(), doc.new_id(), doc.new_id());
    let empty = || Story::plain("", CharStyle::standard(), ParagraphStyle::standard());
    let columns = |n: u32| {
        let mut flow = TextFlow::default();
        flow.columns = n;
        flow
    };
    let mut first = columns(2);
    first.links = Some(Links { frames: vec![b, c], add_pages: false });
    doc.pages[0].objects.push(Object::new(a, frame(15.0, 15.0, 180.0, 160.0, story, first)));
    doc.pages[0].objects.push(Object::new(b, frame(15.0, 185.0, 180.0, 97.0, empty(), columns(3))));
    doc.pages[1].objects.push(Object::new(c, frame(15.0, 15.0, 180.0, 267.0, empty(), TextFlow::default())));
    let add = |doc: &mut Document, page: usize, r: [f64; 4], turn: f64, photo: Option<&String>, round: bool, wrap: Wrap| {
        let image = photo.map(|p| {
            let data = document::image::import(&std::fs::read(p).unwrap()).unwrap().data;
            ImageFill { image: doc.add_image(data), mode: ImageMode::Fit, crop: None, tile_width: None, clear: (p == on_white).then(|| { let d = document::image::import(&std::fs::read(p).unwrap()).unwrap().data; document::clear::ClearColor { color: document::clear::edge_color(&d).unwrap(), near: document::clear::NEAR, everywhere: false } }) }
        });
        let fill = image.is_none().then_some(Color { r: 240, g: 190, b: 120 });
        let shape = BoxShape { x: mm(r[0]), y: mm(r[1]), width: mm(r[2]), height: mm(r[3]), corner: Corner::default(), style: Style { fill, stroke: None, image }, turn: document::turn::Turn::default().with_degrees(turn) };
        let id = doc.new_id();
        let mut o = Object::new(id, if round { ObjectKind::Ellipse(shape) } else { ObjectKind::Rect(shape) });
        o.wrap = Some(wrap);
        doc.pages[page].objects.push(o);
    };
    let shape = || Wrap::new(WrapKind::Shape);
    add(&mut doc, 0, [70.0, 50.0, 70.0, 70.0], 0.0, None, true, shape());
    add(&mut doc, 0, [150.0, 195.0, 30.0, 40.0], 30.0, None, false, shape());
    add(&mut doc, 0, [20.0, 220.0, 30.0, 15.0], 0.0, None, false, Wrap::new(WrapKind::Jump));
    add(&mut doc, 1, [70.0, 25.0, 60.0, 60.0], 0.0, Some(cut_out), false, shape());
    add(&mut doc, 1, [120.0, 100.0, 60.0, 60.0], 20.0, Some(on_white), false, {
        let mut wrap = shape();
        wrap.side = WrapSide::Wider;
        wrap
    });
    document::layout::relayout(&mut doc);
    std::fs::write(pdf, document::pdf::to_pdf_bytes(&doc).unwrap()).unwrap();
    // Each page at 144 dpi, on white.
    for (index, page) in doc.pages.iter().enumerate() {
        let (w, h, px) = render::render_objects(&doc, &page.objects, [0.0, 0.0, page.width.to_pt(), page.height.to_pt()], 2.0);
        let mut ppm = format!("P6 {w} {h} 255\n").into_bytes();
        for p in px.chunks(4) {
            ppm.extend(p[..3].iter().map(|c| (*c as u32 * p[3] as u32 / 255 + 255 - p[3] as u32) as u8));
        }
        std::fs::write(if index == 0 { out.clone() } else { format!("{out}.2") }, ppm).unwrap();
    }
}
