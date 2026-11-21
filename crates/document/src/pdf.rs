//! Saving a Document as a valid PDF. The editable data is embedded as a standard
//! PDF "Associated File" (relationship: Source), so the PDF carries its own source.

use crate::bounds::{bounds, Bounds};
use crate::geometry::{ellipse_segments, rect_segments};
use crate::pages;
use crate::model::{Color, Document, Join, Object as DocObject, ObjectKind, Page, Point, Segment, Style};
use crate::units::Length;
use lopdf::{dictionary, Document as PdfDoc, Object, Stream};

/// Name of the embedded file that holds our editable data.
pub const EMBEDDED_NAME: &str = "designapp-document.json";

/// Stored fonts are embedded files named this, then their key and extension.
pub const FONT_FILE_PREFIX: &str = "designapp-font-";

/// TrueType (glyf) or OpenType with CFF outlines, for the file's name and type.
fn font_extension(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"OTTO") { "otf" } else if bytes.starts_with(b"ttcf") { "ttc" } else { "ttf" }
}

fn font_mime(bytes: &[u8]) -> &'static str {
    match font_extension(bytes) {
        "otf" => "font/otf",
        "ttc" => "font/collection",
        _ => "font/ttf",
    }
}

/// Simple error type for now: any underlying error, boxed.
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// The one place where we turn a number into a PDF real number.
fn real(pt: f64) -> Object {
    Object::Real(pt as f32)
}

/// Format a length as PDF points with up to 5 decimals (trailing zeros dropped).
/// A point is 127,000 units, so most values have endless decimals: this is the one
/// place where they are cut, at most 0.000005 pt (0.0000018 mm) from the exact value.
/// Whole-number arithmetic, so the same length always gives the same text.
fn fmt_pt(l: Length) -> String {
    // Hundred-thousandths of a point, rounded half away from zero.
    let scaled = l.units().abs() as i128 * 100_000;
    let per = Length::UNITS_PER_POINT as i128;
    let rounded = (scaled * 2 + per) / (per * 2);
    let sign = if l.units() < 0 && rounded != 0 { "-" } else { "" };
    let whole = rounded / 100_000;
    let fraction = rounded % 100_000;
    if fraction == 0 {
        return format!("{sign}{whole}");
    }
    let digits = format!("{fraction:05}");
    format!("{sign}{whole}.{}", digits.trim_end_matches('0'))
}

/// Writes one page's drawing instructions. The model measures y from the top;
/// PDF measures from the bottom. The flip happens here, in one place (`y`).
struct PageWriter<'a> {
    page: &'a Page,
    out: String,
}

impl PageWriter<'_> {
    /// A model y (from the top) as a PDF y (from the bottom).
    fn y(&self, y: Length) -> Length {
        Length::from_units(self.page.height.units() - y.units())
    }

    fn point(&mut self, p: Point, op: &str) {
        let y = self.y(p.y);
        self.out.push_str(&format!("{} {} {op}\n", fmt_pt(p.x), fmt_pt(y)));
    }

    fn color(&mut self, c: Color, op: &str) {
        self.out.push_str(&format!(
            "{:.4} {:.4} {:.4} {op}\n",
            c.r as f64 / 255.0,
            c.g as f64 / 255.0,
            c.b as f64 / 255.0,
        ));
    }

    /// Set the colors, let `shape` write the outline, then fill and/or stroke it.
    fn painted(&mut self, style: &Style, shape: impl FnOnce(&mut Self)) {
        let op = match (style.fill.is_some(), style.stroke.is_some()) {
            (true, true) => "B",
            (true, false) => "f",
            (false, true) => "S",
            (false, false) => return, // invisible: write nothing
        };
        self.out.push_str("q\n");
        if let Some(fill) = style.fill {
            self.color(fill, "rg");
        }
        if let Some(stroke) = style.stroke {
            self.color(stroke.color, "RG");
            self.out.push_str(&format!("{} w\n", fmt_pt(stroke.width)));
            // Sharp corners are PDF's default, so they need no instruction.
            match stroke.join {
                Join::Sharp => {}
                Join::Round => self.out.push_str("1 j\n"),
                Join::Cut => self.out.push_str("2 j\n"),
            }
        }
        shape(self);
        self.out.push_str(op);
        self.out.push_str("\nQ\n");
    }

    fn objects(&mut self, objects: &[DocObject]) {
        for object in objects {
            match &object.kind {
                ObjectKind::Group(g) => self.objects(&g.children),
                // A frame: its box first, then its contents on top.
                ObjectKind::Frame(f) => {
                    let b = f.as_box();
                    self.painted(&b.style, |w| w.segments(&rect_segments(&b)));
                    self.objects(&f.children);
                }
                ObjectKind::Rect(r) if !r.corner.is_sharp() => {
                    self.painted(&r.style, |w| w.segments(&rect_segments(r)))
                }
                ObjectKind::Rect(r) => self.painted(&r.style, |w| {
                    let bottom = w.y(Length::from_units(r.y.units() + r.height.units()));
                    w.out.push_str(&format!(
                        "{} {} {} {} re\n",
                        fmt_pt(r.x),
                        fmt_pt(bottom),
                        fmt_pt(r.width),
                        fmt_pt(r.height),
                    ));
                }),
                ObjectKind::Ellipse(e) => {
                    self.painted(&e.style, |w| w.segments(&ellipse_segments(e)))
                }
                ObjectKind::Path(p) => self.painted(&p.style, |w| w.segments(&p.segments)),
                // Text arrives in the PDF in Step 12c (fonts embedded).
                ObjectKind::Text(_) => {}
            }
        }
    }

    fn segments(&mut self, segments: &[Segment]) {
        for segment in segments {
            match *segment {
                Segment::Move { to } => self.point(to, "m"),
                Segment::Line { to } => self.point(to, "l"),
                Segment::Curve { c1, c2, to } => self.curve(c1, c2, to),
                Segment::Close => self.out.push_str("h\n"),
            }
        }
    }

    fn curve(&mut self, c1: Point, c2: Point, to: Point) {
        let (y1, y2, y3) = (self.y(c1.y), self.y(c2.y), self.y(to.y));
        self.out.push_str(&format!(
            "{} {} {} {} {} {} c\n",
            fmt_pt(c1.x),
            fmt_pt(y1),
            fmt_pt(c2.x),
            fmt_pt(y2),
            fmt_pt(to.x),
            fmt_pt(y3),
        ));
    }
}

/// The drawing instructions of one page's own objects.
/// Objects are written back to front; groups are written as their children.
fn objects_content(page: &Page) -> String {
    let mut writer = PageWriter {
        page,
        out: String::new(),
    };
    writer.objects(&page.objects);
    writer.out
}

/// Everything an object paints, also contents sticking out of a frame.
fn painted_extent(object: &DocObject) -> Option<Bounds> {
    let own = bounds(object);
    let inner = object
        .children()
        .iter()
        .filter_map(painted_extent)
        .reduce(Bounds::union);
    match (own, inner) {
        (Some(a), Some(b)) => Some(a.union(b)),
        (a, b) => a.or(b),
    }
}

/// Overlap with some area (only touching at an edge does not count).
fn overlaps(a: &Bounds, b: &Bounds) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

/// The drawing instructions of the page at `index` (what any PDF viewer
/// shows). With facing pages, the objects of the other page of the spread
/// that reach onto this page are printed too (moved by the page offset;
/// the page edge cuts them off). The left page's objects lie below the right
/// page's, as on screen.
pub(crate) fn page_content(doc: &Document, index: usize) -> String {
    let page = &doc.pages[index];
    let own = objects_content(page);
    let Some((other, dx)) = pages::partner(doc, index) else {
        return own;
    };
    let other_page = &doc.pages[other];
    let this_box = Bounds {
        left: -dx,
        top: Length::from_units(0),
        right: page.width - dx,
        bottom: page.height,
    };
    let reaching: Vec<DocObject> = other_page
        .objects
        .iter()
        .filter(|o| painted_extent(o).is_some_and(|b| overlaps(&b, &this_box)))
        .cloned()
        .collect();
    if reaching.is_empty() {
        return own;
    }
    // Written with this page's height, so the y flip matches (tops line up).
    let borrowed = Page {
        objects: reaching,
        ..page.clone()
    };
    let shifted = format!("q\n1 0 0 1 {} 0 cm\n{}Q\n", fmt_pt(dx), objects_content(&borrowed));
    if pages::side(doc, index) == pages::Side::Left {
        own + &shifted
    } else {
        shifted + &own
    }
}

fn fnv1a(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Collapse every run of whitespace to one space and trim both ends, so that
/// harmless reformatting by another program does not count as a change.
fn normalize(content: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(content.len());
    let mut pending_space = false;
    for &b in content {
        if b.is_ascii_whitespace() || b == 0 {
            pending_space = true;
        } else {
            if pending_space && !out.is_empty() {
                out.push(b' ');
            }
            pending_space = false;
            out.push(b);
        }
    }
    out
}

/// A short fingerprint of the drawing instructions of all pages.
/// Not a security feature: it only detects that another program changed the pages.
/// The prefix names the algorithm, so it can be replaced later.
pub(crate) fn fingerprint(page_contents: &[Vec<u8>]) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    hash = fnv1a(hash, &(page_contents.len() as u64).to_le_bytes());
    for content in page_contents {
        let normalized = normalize(content);
        hash = fnv1a(hash, &(normalized.len() as u64).to_le_bytes());
        hash = fnv1a(hash, &normalized);
    }
    format!("fnv1a64:{hash:016x}")
}

/// Build the PDF file for a document and return its bytes.
pub fn to_pdf_bytes(doc: &Document) -> Result<Vec<u8>> {
    let mut pdf = PdfDoc::with_version("1.7");
    let pages_id = pdf.new_object_id();

    // One PDF page per document page; rectangles are drawn so any viewer shows them.
    let mut kids: Vec<Object> = Vec::new();
    let mut contents: Vec<Vec<u8>> = Vec::new();
    for (index, page) in doc.pages.iter().enumerate() {
        let content = page_content(doc, index).into_bytes();
        contents.push(content.clone());
        let content_id = pdf.add_object(Stream::new(dictionary! {}, content));
        let page_id = pdf.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![
                Object::Integer(0),
                Object::Integer(0),
                real(page.width.to_pt()),
                real(page.height.to_pt()),
            ],
            "Contents" => content_id,
            "Resources" => dictionary! {},
        });
        kids.push(Object::Reference(page_id));
    }

    let count = kids.len() as i64;
    pdf.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kids,
            "Count" => count,
        }),
    );

    // The editable data, wrapped with the fingerprint of the pages as saved.
    let envelope = serde_json::json!({
        "generator": "DesignApp",
        "fingerprint": fingerprint(&contents),
        "document": doc,
    });
    let json = serde_json::to_vec_pretty(&envelope)?;

    let mut data = Stream::new(
        dictionary! {
            "Type" => "EmbeddedFile",
            "Subtype" => "application/json",
        },
        json,
    );
    let _ = data.compress();
    let data_id = pdf.add_object(data);

    // Declared as the Source of this PDF (PDF 2.0 / PDF/A-3 Associated Files).
    let filespec_id = pdf.add_object(dictionary! {
        "Type" => "Filespec",
        "F" => Object::string_literal(EMBEDDED_NAME),
        "UF" => Object::string_literal(EMBEDDED_NAME),
        "Desc" => Object::string_literal("DesignApp editable source data"),
        "AFRelationship" => "Source",
        "EF" => dictionary! { "F" => data_id, "UF" => data_id },
    });

    // The document's stored fonts: each its own embedded file, a Supplement
    // to the source data (any PDF reader can list and save them).
    let mut files: Vec<(String, lopdf::ObjectId)> = vec![(EMBEDDED_NAME.to_string(), filespec_id)];
    for font in &doc.fonts {
        let Some(bytes) = doc.font_data.get(&font.key) else { continue };
        let mut stream = Stream::new(
            dictionary! { "Type" => "EmbeddedFile", "Subtype" => font_mime(bytes) },
            bytes.as_ref().clone(),
        );
        let _ = stream.compress();
        let stream_id = pdf.add_object(stream);
        let name = format!("{FONT_FILE_PREFIX}{}.{}", font.key, font_extension(bytes));
        let spec = pdf.add_object(dictionary! {
            "Type" => "Filespec",
            "F" => Object::string_literal(name.as_str()),
            "UF" => Object::string_literal(name.as_str()),
            "Desc" => Object::string_literal(format!("Font {} {} ({})", font.family, font.style, font.file_name)),
            "AFRelationship" => "Supplement",
            "EF" => dictionary! { "F" => stream_id, "UF" => stream_id },
        });
        files.push((name, spec));
    }
    // A name tree's names must be in order.
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let names: Vec<Object> = files
        .iter()
        .flat_map(|(n, id)| [Object::string_literal(n.as_str()), Object::Reference(*id)])
        .collect();
    let af: Vec<Object> = files.iter().map(|(_, id)| Object::Reference(*id)).collect();

    let catalog_id = pdf.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
        "AF" => af,
        "Names" => dictionary! {
            "EmbeddedFiles" => dictionary! {
                "Names" => names,
            },
        },
    });
    pdf.trailer.set("Root", catalog_id);

    let mut out = Vec::new();
    pdf.save_to(&mut out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_is_a_pdf_with_one_page() {
        let bytes = to_pdf_bytes(&Document::sample()).unwrap();
        assert!(bytes.starts_with(b"%PDF-"));
        let reread = PdfDoc::load_mem(&bytes).unwrap();
        assert_eq!(reread.get_pages().len(), 1);
    }

    #[test]
    fn data_is_an_associated_source_file() {
        let bytes = to_pdf_bytes(&Document::sample()).unwrap();
        let pdf = PdfDoc::load_mem(&bytes).unwrap();
        let catalog = pdf.catalog().unwrap();
        let af = catalog.get(b"AF").unwrap().as_array().unwrap();
        assert_eq!(af.len(), 1);
        let (_, spec) = pdf.dereference(&af[0]).unwrap();
        let spec = spec.as_dict().unwrap();
        assert!(matches!(
            spec.get(b"AFRelationship").unwrap(),
            Object::Name(n) if n.as_slice() == &b"Source"[..]
        ));
        assert!(catalog.get(b"PieceInfo").is_err());
    }

    #[test]
    fn fingerprint_ignores_whitespace_differences() {
        let a = fingerprint(&[b"q\n1 0 0 rg\n  0 0 5 5 re\nf\nQ\n".to_vec()]);
        let b = fingerprint(&[b"q 1 0 0 rg 0 0 5 5 re f Q".to_vec()]);
        let c = fingerprint(&[b"q 1 0 0 rg 0 0 6 5 re f Q".to_vec()]);
        assert_eq!(a, b);
        assert_ne!(a, c);
    }

    use crate::model::{BoxShape, Group, Join, ObjectKind, PathShape, Stroke};

    fn page_with(doc: &mut Document, kinds: Vec<ObjectKind>) -> Page {
        let mut page = Page {
            id: doc.new_id(),
            width: Length::from_pt(100.0),
            height: Length::from_pt(200.0),
            own_size: true,
            margins: None,
            grid: None,
            guides: Vec::new(),
            guide_grid: None,
            objects: Vec::new(),
        };
        for kind in kinds {
            page.objects.push(DocObject::new(doc.new_id(), kind));
        }
        page
    }

    fn rect(x: f64, color: Color) -> ObjectKind {
        ObjectKind::Rect(BoxShape {
            x: Length::from_pt(x),
            y: Length::from_pt(0.0),
            width: Length::from_pt(10.0),
            height: Length::from_pt(10.0),
            corner: crate::model::Corner::default(),
            style: Style::fill(color),
        })
    }

    const RED: Color = Color { r: 255, g: 0, b: 0 };
    const BLUE: Color = Color { r: 0, g: 0, b: 255 };

    #[test]
    fn groups_are_written_as_their_children_back_to_front() {
        let mut doc = Document::new();
        let inner = vec![
            DocObject::new(doc.new_id(), rect(1.0, RED)),
            DocObject::new(doc.new_id(), rect(2.0, BLUE)),
        ];
        let page = page_with(
            &mut doc,
            vec![
                ObjectKind::Group(Group { children: inner }),
                rect(3.0, RED),
            ],
        );
        let text = objects_content(&page);
        let a = text.find("\n1 190 10 10 re").unwrap();
        let b = text.find("\n2 190 10 10 re").unwrap();
        let c = text.find("\n3 190 10 10 re").unwrap();
        assert!(a < b && b < c, "page content was: {text}");
    }

    #[test]
    fn ellipse_is_four_curves_touching_its_box() {
        let mut doc = Document::new();
        let page = page_with(
            &mut doc,
            vec![ObjectKind::Ellipse(BoxShape {
                x: Length::from_pt(10.0),
                y: Length::from_pt(20.0),
                width: Length::from_pt(40.0),
                height: Length::from_pt(20.0),
                corner: crate::model::Corner::default(),
                style: Style::fill(RED),
            })],
        );
        let text = objects_content(&page);
        // Box: x 10..50, model y 20..40, so PDF y 160..180; centre (30, 170).
        assert!(text.contains("50 170 m\n"), "page content was: {text}");
        assert_eq!(text.matches(" c\n").count(), 4, "page content was: {text}");
        // Radii 20 and 10 pt, times kappa: 11.04569 and 5.52285 pt. The model's
        // bottom edge (y 40) is the lowest PDF y (160).
        assert!(text.contains("50 164.47715 41.04569 160 30 160 c"), "page content was: {text}");
        assert!(text.contains("h\nf\n"), "page content was: {text}");
    }

    #[test]
    fn path_with_fill_and_stroke() {
        let mut doc = Document::new();
        let p = |x: f64, y: f64| Point { x: Length::from_pt(x), y: Length::from_pt(y) };
        let page = page_with(
            &mut doc,
            vec![ObjectKind::Path(PathShape {
                segments: vec![
                    Segment::Move { to: p(0.0, 0.0) },
                    Segment::Line { to: p(10.0, 0.0) },
                    Segment::Curve { c1: p(10.0, 5.0), c2: p(5.0, 10.0), to: p(0.0, 10.0) },
                    Segment::Close,
                ],
                style: Style {
                    fill: Some(RED),
                    stroke: Some(Stroke { color: BLUE, width: Length::from_pt(0.5), join: Join::Sharp }),
                },
            })],
        );
        let text = objects_content(&page);
        let expected = "q\n1.0000 0.0000 0.0000 rg\n0.0000 0.0000 1.0000 RG\n0.5 w\n\
            0 200 m\n10 200 l\n\
            10 195 5 190 0 190 c\nh\nB\nQ\n";
        assert_eq!(text, expected);
    }

    #[test]
    fn shapes_without_fill_or_stroke_write_nothing() {
        let mut doc = Document::new();
        let page = page_with(
            &mut doc,
            vec![ObjectKind::Rect(BoxShape {
                x: Length::from_pt(0.0),
                y: Length::from_pt(0.0),
                width: Length::from_pt(10.0),
                height: Length::from_pt(10.0),
                corner: crate::model::Corner::default(),
                style: Style { fill: None, stroke: None },
            })],
        );
        assert_eq!(objects_content(&page), "");
    }

    #[test]
    fn points_are_written_with_up_to_five_decimals() {
        assert_eq!(fmt_pt(Length::from_pt(12.0)), "12");
        assert_eq!(fmt_pt(Length::from_pt(-0.5)), "-0.5");
        assert_eq!(fmt_pt(Length::from_mm(210.0)), "595.27559");
        assert_eq!(fmt_pt(Length::from_mm(297.0)), "841.88976");
        assert_eq!(fmt_pt(Length::from_mm(1.0)), "2.83465");
        assert_eq!(fmt_pt(Length::from_units(1)), "0.00001");
        assert_eq!(fmt_pt(Length::from_units(-1)), "-0.00001");
        assert_eq!(fmt_pt(Length::from_units(0)), "0");
    }

    #[test]
    fn corner_styles_are_written_only_when_not_sharp() {
        let mut doc = Document::new();
        let stroke = |join| Style {
            fill: None,
            stroke: Some(Stroke { color: BLUE, width: Length::from_pt(1.0), join }),
        };
        let rect = |style| ObjectKind::Rect(BoxShape {
            corner: crate::model::Corner::default(),
            x: Length::from_pt(0.0),
            y: Length::from_pt(0.0),
            width: Length::from_pt(10.0),
            height: Length::from_pt(10.0),
            style,
        });
        let page = page_with(&mut doc, vec![rect(stroke(Join::Sharp)), rect(stroke(Join::Round)), rect(stroke(Join::Cut))]);
        let text = objects_content(&page);
        assert_eq!(text.matches(" j\n").count(), 2, "page content was: {text}");
        assert!(text.contains("1 j\n") && text.contains("2 j\n"));
    }

    /// Three A4 pages (page 2 left of page 3 with facing pages), and a
    /// 20 mm wide rectangle on page 2 at x.
    fn spread_doc(x_mm: f64) -> Document {
        let mut doc = Document::new();
        for _ in 0..3 {
            doc.add_page(Length::from_mm(210.0), Length::from_mm(297.0));
        }
        let id = doc.new_id();
        doc.pages[1].objects.push(DocObject::new(
            id,
            ObjectKind::Rect(BoxShape {
                x: Length::from_mm(x_mm),
                y: Length::from_mm(10.0),
                width: Length::from_mm(20.0),
                height: Length::from_mm(10.0),
                corner: crate::model::Corner::default(),
                style: Style::fill(Color { r: 255, g: 0, b: 0 }),
            }),
        ));
        doc.facing_pages = true;
        doc
    }

    #[test]
    fn an_object_across_the_spine_prints_on_both_pages() {
        let doc = spread_doc(200.0); // 10 mm on page 2, 10 mm on page 3
        assert!(page_content(&doc, 1).contains(" re\n"));
        let right = page_content(&doc, 2);
        // Moved left by page 2's width (210 mm = 595.27559 pt).
        assert!(right.starts_with("q\n1 0 0 1 -595.27559 0 cm\n"), "{right}");
        assert!(right.contains(" re\n"));
        assert_eq!(page_content(&doc, 0), "");
    }

    #[test]
    fn objects_inside_their_page_print_only_there() {
        let doc = spread_doc(190.0); // ends exactly at the spine
        assert_eq!(page_content(&doc, 2), "");
    }

    #[test]
    fn without_facing_pages_nothing_prints_on_the_neighbour() {
        let mut doc = spread_doc(200.0);
        doc.facing_pages = false;
        assert_eq!(page_content(&doc, 2), "");
    }

    #[test]
    fn the_right_pages_objects_lie_above_the_left_pages() {
        let mut doc = spread_doc(200.0);
        let id = doc.new_id();
        doc.pages[2].objects.push(DocObject::new(id, rect(-5.0, Color { r: 0, g: 0, b: 255 }))); // crosses the spine
        // On page 2 (left) the borrowed blue rectangle comes after its own red one.
        let left = page_content(&doc, 1);
        assert!(left.find("1.0000 0.0000 0.0000 rg").unwrap() < left.find("0.0000 0.0000 1.0000 rg").unwrap());
        // On page 3 (right) the borrowed red one comes first.
        let right = page_content(&doc, 2);
        assert!(right.find("1.0000 0.0000 0.0000 rg").unwrap() < right.find("0.0000 0.0000 1.0000 rg").unwrap());
    }
}
