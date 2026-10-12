//! Loading a Document from a PDF made by this app (reads the embedded JSON).

use crate::model::{Document, FORMAT_VERSION};
use crate::pdf::EMBEDDED_NAME;
use lopdf::{Dictionary, Document as PdfDoc, Object};
use std::fmt;

#[derive(Debug)]
pub enum LoadError {
    /// The bytes are not a readable PDF.
    NotAPdf(String),
    /// A valid PDF, but it has no editable data from this app.
    NotAppFile,
    /// Our data is present but damaged.
    BadData(String),
    /// Saved by a newer version of the app than this one.
    UnsupportedVersion(u64),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::NotAPdf(e) => write!(f, "This is not a readable PDF file ({e})."),
            LoadError::NotAppFile => write!(
                f,
                "This PDF was not created by this app, so it has no editable data. (Importing ordinary PDFs is not supported yet.)"
            ),
            LoadError::BadData(e) => write!(f, "The editable data in this file is damaged ({e})."),
            LoadError::UnsupportedVersion(v) => write!(
                f,
                "This file was saved by a newer version of the app (format {v}, this app understands up to {FORMAT_VERSION})."
            ),
        }
    }
}

impl std::error::Error for LoadError {}

/// Follow a reference if needed, then expect a dictionary.
fn dict<'a>(pdf: &'a PdfDoc, obj: &'a Object) -> Option<&'a Dictionary> {
    let (_, resolved) = pdf.dereference(obj).ok()?;
    resolved.as_dict().ok()
}

/// Find the embedded JSON bytes, or None if this PDF has none.
fn find_embedded_json(pdf: &PdfDoc) -> Option<Vec<u8>> {
    let catalog = dict(pdf, pdf.trailer.get(b"Root").ok()?)?;
    let names = dict(pdf, catalog.get(b"Names").ok()?)?;
    let embedded = dict(pdf, names.get(b"EmbeddedFiles").ok()?)?;
    let (_, list) = pdf.dereference(embedded.get(b"Names").ok()?).ok()?;
    let list = list.as_array().ok()?;

    for pair in list.chunks(2) {
        if pair.len() != 2 {
            continue;
        }
        let name_matches = pair[0]
            .as_str()
            .map(|n| n == EMBEDDED_NAME.as_bytes())
            .unwrap_or(false);
        if !name_matches {
            continue;
        }
        let filespec = dict(pdf, &pair[1])?;
        let ef = dict(pdf, filespec.get(b"EF").ok()?)?;
        let (_, file_obj) = pdf.dereference(ef.get(b"F").ok()?).ok()?;
        let stream = file_obj.as_stream().ok()?;
        return Some(
            stream
                .decompressed_content()
                .unwrap_or_else(|_| stream.content.clone()),
        );
    }
    None
}

/// Rebuild a Document from the bytes of a PDF saved by this app.
pub fn from_pdf_bytes(bytes: &[u8]) -> Result<Document, LoadError> {
    let pdf = PdfDoc::load_mem(bytes).map_err(|e| LoadError::NotAPdf(e.to_string()))?;
    let json = find_embedded_json(&pdf).ok_or(LoadError::NotAppFile)?;

    // Check the version first, so a newer file gives a clear message
    // instead of a confusing parse error.
    let value: serde_json::Value =
        serde_json::from_slice(&json).map_err(|e| LoadError::BadData(e.to_string()))?;
    let version = value
        .get("format_version")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| LoadError::BadData("missing format_version".to_string()))?;
    if version > FORMAT_VERSION as u64 {
        return Err(LoadError::UnsupportedVersion(version));
    }

    serde_json::from_value(value).map_err(|e| LoadError::BadData(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::to_pdf_bytes;
    use lopdf::dictionary;

    #[test]
    fn sample_survives_save_and_load() {
        let original = Document::sample();
        let bytes = to_pdf_bytes(&original).unwrap();
        let loaded = from_pdf_bytes(&bytes).unwrap();
        assert_eq!(original, loaded);
    }

    #[test]
    fn garbage_is_not_a_pdf() {
        let err = from_pdf_bytes(b"this is not a pdf").unwrap_err();
        assert!(matches!(err, LoadError::NotAPdf(_)), "got: {err}");
    }

    #[test]
    fn plain_pdf_is_not_an_app_file() {
        // A valid one-page PDF with no embedded data.
        let mut pdf = PdfDoc::with_version("1.7");
        let pages_id = pdf.new_object_id();
        let page_id = pdf.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 100.into(), 100.into()],
        });
        pdf.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![Object::Reference(page_id)],
                "Count" => 1,
            }),
        );
        let catalog_id = pdf.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        pdf.trailer.set("Root", catalog_id);
        let mut bytes = Vec::new();
        pdf.save_to(&mut bytes).unwrap();

        let err = from_pdf_bytes(&bytes).unwrap_err();
        assert!(matches!(err, LoadError::NotAppFile), "got: {err}");
    }

    #[test]
    fn newer_format_is_refused_clearly() {
        let mut doc = Document::sample();
        doc.format_version = 999;
        let bytes = to_pdf_bytes(&doc).unwrap();
        let err = from_pdf_bytes(&bytes).unwrap_err();
        assert!(matches!(err, LoadError::UnsupportedVersion(999)), "got: {err}");
    }
}
