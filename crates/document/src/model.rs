//! The document model: a document has pages, a page has objects.
//! Origin is the top-left corner of the page, y increases downward (like most design apps).

use crate::units::Length;
use serde::{Deserialize, Serialize};

/// Version of the saved data layout. Increase it when the format changes.
pub const FORMAT_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Document {
    pub format_version: u32,
    pub pages: Vec<Page>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Page {
    pub width: Length,
    pub height: Length,
    pub objects: Vec<Object>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Object {
    Rect(RectObject),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RectObject {
    pub x: Length,
    pub y: Length,
    pub width: Length,
    pub height: Length,
    pub fill: Color,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Document {
    /// An empty document with no pages.
    pub fn new() -> Self {
        Document {
            format_version: FORMAT_VERSION,
            pages: Vec::new(),
        }
    }

    /// A small example: one A4 page with one blue rectangle.
    pub fn sample() -> Self {
        let mut doc = Document::new();
        doc.pages.push(Page {
            width: Length::from_mm(210.0),
            height: Length::from_mm(297.0),
            objects: vec![Object::Rect(RectObject {
                x: Length::from_mm(20.0),
                y: Length::from_mm(217.0),
                width: Length::from_mm(100.0),
                height: Length::from_mm(50.0),
                fill: Color { r: 40, g: 90, b: 200 },
            })],
        });
        doc
    }
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_has_one_page_and_one_object() {
        let doc = Document::sample();
        assert_eq!(doc.pages.len(), 1);
        assert_eq!(doc.pages[0].objects.len(), 1);
        assert_eq!(doc.format_version, FORMAT_VERSION);
    }

    #[test]
    fn json_round_trip_is_identical() {
        let doc = Document::sample();
        let json = serde_json::to_string_pretty(&doc).unwrap();
        let back: Document = serde_json::from_str(&json).unwrap();
        assert_eq!(doc, back);
    }

    #[test]
    fn lengths_are_saved_as_plain_whole_numbers() {
        let json = serde_json::to_string(&Document::sample()).unwrap();
        assert!(json.contains("\"width\":595276"), "got: {json}");
    }
}

impl Document {
    /// A test document with `count` A4 pages (at least 1). On each page the blue
    /// rectangle sits lower than on the page before, so the pages can be told apart.
    pub fn sample_pages(count: usize) -> Self {
        let mut doc = Document::new();
        for k in 0..count.max(1) {
            doc.pages.push(Page {
                width: Length::from_mm(210.0),
                height: Length::from_mm(297.0),
                objects: vec![Object::Rect(RectObject {
                    x: Length::from_mm(20.0),
                    y: Length::from_mm(20.0 + (k as f64 * 30.0) % 220.0),
                    width: Length::from_mm(100.0),
                    height: Length::from_mm(50.0),
                    fill: Color { r: 40, g: 90, b: 200 },
                })],
            });
        }
        doc
    }
}

#[cfg(test)]
mod sample_pages_tests {
    use super::*;

    #[test]
    fn sample_pages_makes_the_requested_number_of_pages() {
        assert_eq!(Document::sample_pages(3).pages.len(), 3);
        assert_eq!(Document::sample_pages(0).pages.len(), 1);
    }
}
