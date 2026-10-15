//! Saving a Document as a valid PDF with the editable data embedded as a JSON attachment.

use crate::model::{Document, Object as DocObject};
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

/// Build the PDF file for a document and return its bytes.
pub fn to_pdf_bytes(doc: &Document) -> Result<Vec<u8>> {
    let json = serde_json::to_vec_pretty(doc)?;

    let mut pdf = PdfDoc::with_version("1.7");
    let pages_id = pdf.new_object_id();

    // The model measures y from the top; PDF measures from the bottom. The flip happens
    // here, in one place: pdf_y = page_height - y - object_height.
    // One PDF page per document page; rectangles are drawn so any viewer shows them.
    let mut kids: Vec<Object> = Vec::new();
    for page in &doc.pages {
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
        let content_id = pdf.add_object(Stream::new(dictionary! {}, content.into_bytes()));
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

    // The embedded JSON, stored as a standard PDF file attachment.
    let mut embedded = Stream::new(
        dictionary! { "Type" => "EmbeddedFile" },
        json,
    );
    let _ = embedded.compress();
    let embedded_id = pdf.add_object(embedded);
    let filespec_id = pdf.add_object(dictionary! {
        "Type" => "Filespec",
        "F" => Object::string_literal(EMBEDDED_NAME),
        "UF" => Object::string_literal(EMBEDDED_NAME),
        "AFRelationship" => "Data",
        "EF" => dictionary! { "F" => embedded_id },
    });

    let catalog_id = pdf.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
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
    fn embedded_file_name_is_present() {
        let bytes = to_pdf_bytes(&Document::sample()).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains(EMBEDDED_NAME));
    }
}
