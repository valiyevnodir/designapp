//! Saving a Document as a valid PDF. The editable data is embedded as a standard
//! PDF "Associated File" (relationship: Source), so the PDF carries its own source.

use crate::model::{Document, Object as DocObject, Page};
use crate::units::Length;
use lopdf::{dictionary, Document as PdfDoc, Object, Stream};

/// Name of the embedded file that holds our editable data.
pub const EMBEDDED_NAME: &str = "designapp-document.json";

/// Simple error type for now: any underlying error, boxed.
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// The one place where we turn a number into a PDF real number.
fn real(pt: f64) -> Object {
    Object::Real(pt as f32)
}

/// Format a length as points with 3 decimals (exact, since we store 1/1000 pt).
fn fmt_pt(l: Length) -> String {
    format!("{:.3}", l.to_pt())
}

/// The drawing instructions of one page (what any PDF viewer shows).
/// The model measures y from the top; PDF measures from the bottom. The flip
/// happens here, in one place: pdf_y = page_height - y - object_height.
pub(crate) fn page_content(page: &Page) -> String {
    let mut content = String::new();
    for obj in &page.objects {
        match obj {
            DocObject::Rect(r) => {
                content.push_str(&format!(
                    "q\n{:.4} {:.4} {:.4} rg\n{} {} {} {} re\nf\nQ\n",
                    r.fill.r as f64 / 255.0,
                    r.fill.g as f64 / 255.0,
                    r.fill.b as f64 / 255.0,
                    fmt_pt(r.x),
                    fmt_pt(Length::from_units(
                        page.height.units() - r.y.units() - r.height.units()
                    )),
                    fmt_pt(r.width),
                    fmt_pt(r.height),
                ));
            }
        }
    }
    content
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
    for page in &doc.pages {
        let content = page_content(page).into_bytes();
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

    let catalog_id = pdf.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
        "AF" => vec![Object::Reference(filespec_id)],
        "Names" => dictionary! {
            "EmbeddedFiles" => dictionary! {
                "Names" => vec![
                    Object::string_literal(EMBEDDED_NAME),
                    Object::Reference(filespec_id),
                ],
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
}
