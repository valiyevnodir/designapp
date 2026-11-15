//! How pages pair up into spreads when facing pages are on (like a book):
//! page 1 stands alone on the right, then 2-3, 4-5, ... Pages in a spread
//! touch (no gap) and their top edges line up.

use crate::model::{Document, Page};
use crate::units::Length;

/// A new empty page with the same size as the page at `index` (its own size,
/// or following the document size), ready for `Command::InsertPage`.
pub fn blank_like(doc: &mut Document, index: usize) -> Page {
    let model = &doc.pages[index];
    let (width, height, own_size) = (model.width, model.height, model.own_size);
    Page {
        id: doc.new_id(),
        width,
        height,
        own_size,
        objects: Vec::new(),
    }
}

/// A copy of the page at `index` with all its objects, with new IDs.
pub fn duplicate(doc: &mut Document, index: usize) -> Page {
    let mut page = doc.pages[index].clone();
    page.id = doc.new_id();
    for object in &mut page.objects {
        doc.renumber(object);
    }
    page
}

/// Where a page sits in its spread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// Facing pages are off: every page stands on its own.
    Single,
    Left,
    Right,
}

/// The side of the page at `index` (0 = first page).
pub fn side(doc: &Document, index: usize) -> Side {
    if !doc.facing_pages {
        Side::Single
    } else if index.is_multiple_of(2) {
        Side::Right
    } else {
        Side::Left
    }
}

/// The spreads, top to bottom, each as its page indices from left to right
/// (one page each when facing pages are off).
pub fn spreads(doc: &Document) -> Vec<Vec<usize>> {
    let count = doc.pages.len();
    if !doc.facing_pages {
        return (0..count).map(|i| vec![i]).collect();
    }
    let mut result = Vec::new();
    if count > 0 {
        result.push(vec![0]);
    }
    let mut i = 1;
    while i < count {
        if i + 1 < count {
            result.push(vec![i, i + 1]);
        } else {
            result.push(vec![i]);
        }
        i += 2;
    }
    result
}

/// The other page of the spread of the page at `index`, and how far to the
/// right that page's positions move when measured on this page (positions on
/// the partner plus `dx` = positions on this page; tops line up, so y stays).
pub fn partner(doc: &Document, index: usize) -> Option<(usize, Length)> {
    match side(doc, index) {
        Side::Single => None,
        Side::Left => {
            let other = index + 1;
            (other < doc.pages.len()).then(|| (other, doc.pages[index].width))
        }
        Side::Right => {
            let other = index.checked_sub(1)?;
            Some((other, -doc.pages[other].width))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Document;

    fn doc(pages: usize, facing: bool) -> Document {
        let mut doc = Document::sample_pages(pages);
        doc.facing_pages = facing;
        doc
    }

    #[test]
    fn without_facing_pages_every_page_stands_alone() {
        let d = doc(3, false);
        assert_eq!(spreads(&d), vec![vec![0], vec![1], vec![2]]);
        assert_eq!(side(&d, 1), Side::Single);
        assert_eq!(partner(&d, 1), None);
    }

    #[test]
    fn first_page_is_alone_on_the_right_then_pairs() {
        let d = doc(5, true);
        assert_eq!(spreads(&d), vec![vec![0], vec![1, 2], vec![3, 4]]);
        assert_eq!(side(&d, 0), Side::Right);
        assert_eq!(side(&d, 1), Side::Left);
        assert_eq!(side(&d, 2), Side::Right);
        assert_eq!(partner(&d, 0), None);
    }

    #[test]
    fn an_even_page_count_ends_with_a_lone_left_page() {
        let d = doc(4, true);
        assert_eq!(spreads(&d), vec![vec![0], vec![1, 2], vec![3]]);
        assert_eq!(side(&d, 3), Side::Left);
        assert_eq!(partner(&d, 3), None);
    }

    #[test]
    fn partner_offsets_use_the_left_page_width() {
        let mut d = doc(3, true);
        d.pages[1].width = Length::from_mm(150.0);
        d.pages[1].own_size = true;
        // Page 2 (index 1) is left of page 3 (index 2).
        assert_eq!(partner(&d, 1), Some((2, Length::from_mm(150.0))));
        assert_eq!(partner(&d, 2), Some((1, Length::from_mm(-150.0))));
    }
}
