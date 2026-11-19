//! Guides (lines that help placing things; they never print): finding one
//! under the mouse, placing one with snapping, and the commands to add, move
//! and delete them (each one undo step). No UI code.

use crate::snap::{self, AidSnap};
use document::edit::Command;
use document::model::{Document, Guide, GuideGrid};
use document::units::Length;

/// Give a page a guide grid (replacing its previous grid; hand-made guides
/// stay), or remove it (None). One undo step; None if nothing changes.
pub fn set_grid(doc: &Document, page: usize, grid: Option<GuideGrid>) -> Option<Command> {
    let p = doc.pages.get(page)?;
    (p.guide_grid != grid).then_some(Command::SetGuideGrid { page: p.id, grid })
}

/// Remove a page's hand-made guides (one undo step); None if it has none.
pub fn clear(doc: &Document, page: usize) -> Option<Command> {
    let p = doc.pages.get(page)?;
    (!p.guides.is_empty()).then_some(Command::SetGuides { page: p.id, guides: Vec::new() })
}

/// A guide found under the mouse: the page it belongs to (its index), its
/// place in that page's list, and the guide itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoundGuide {
    pub page: usize,
    pub index: usize,
    pub guide: Guide,
}

/// The guide nearest to `at` (a position on page `page`, in points) within
/// `tol` points: the page's own guides and the spread guides of the other
/// page of its spread.
pub fn guide_at(doc: &Document, page: usize, at: (f64, f64), tol: f64) -> Option<FoundGuide> {
    let p = doc.pages.get(page)?;
    let inside_x = at.0 >= -tol && at.0 <= p.width.to_pt() + tol;
    let inside_y = at.1 >= -tol && at.1 <= p.height.to_pt() + tol;
    let mut best: Option<(f64, FoundGuide)> = None;
    let mut consider = |owner: usize, index: usize, g: Guide, dx: Length| {
        let d = if g.vertical {
            if !inside_y {
                return;
            }
            (at.0 - (g.at + dx).to_pt()).abs()
        } else {
            if !inside_x && !g.spread {
                return;
            }
            (at.1 - g.at.to_pt()).abs()
        };
        if d <= tol && best.is_none_or(|(b, _)| d < b) {
            best = Some((d, FoundGuide { page: owner, index, guide: g }));
        }
    };
    for (i, g) in p.guides.iter().enumerate() {
        consider(page, i, *g, Length::from_units(0));
    }
    if let Some((other, dx)) = document::pages::partner(doc, page) {
        for (i, g) in doc.pages[other].guides.iter().enumerate().filter(|(_, g)| g.spread) {
            consider(other, i, *g, dx);
        }
    }
    best.map(|(_, f)| f)
}

/// Where a guide dragged to `raw` on page `page` lands: on a page edge,
/// margin, column, bleed edge, other guide or object edge within
/// `distance`, otherwise on a whole `step` of the unit. `except`: the guide
/// being moved (it must not snap to itself).
#[allow(clippy::too_many_arguments)]
pub fn place(
    doc: &Document,
    page: usize,
    vertical: bool,
    raw: Length,
    distance: Length,
    step: Length,
    aids: AidSnap,
    except: Option<(usize, usize)>,
) -> Length {
    let mut d = doc.clone();
    if let Some((p, i)) = except {
        if p < d.pages.len() && i < d.pages[p].guides.len() {
            d.pages[p].guides.remove(i);
        }
    }
    let targets = snap::targets_with(&d, page, &[], aids);
    let lines = if vertical { &targets.xs } else { &targets.ys };
    snap::snap_value(raw, lines, distance, true, step)
}

/// A new guide on a page (one undo step).
pub fn add(doc: &Document, page: usize, guide: Guide) -> Option<Command> {
    let p = doc.pages.get(page)?;
    let mut guides = p.guides.clone();
    guides.push(guide);
    Some(Command::SetGuides { page: p.id, guides })
}

/// A guide moved to a new place (one undo step). None if unchanged.
pub fn moved(doc: &Document, page: usize, index: usize, at: Length) -> Option<Command> {
    let p = doc.pages.get(page)?;
    let mut guides = p.guides.clone();
    let g = guides.get_mut(index)?;
    if g.at == at {
        return None;
    }
    g.at = at;
    Some(Command::SetGuides { page: p.id, guides })
}

/// A guide moved onto another page (it becomes that page's guide), at `at`
/// on that page. One undo step. On the same page this is `moved`.
pub fn moved_to_page(doc: &Document, from: usize, index: usize, to: usize, at: Length) -> Option<Command> {
    if from == to {
        return moved(doc, from, index, at);
    }
    let source = doc.pages.get(from)?;
    let target = doc.pages.get(to)?;
    let mut old = source.guides.clone();
    let mut guide = (index < old.len()).then(|| old.remove(index))?;
    guide.at = at;
    let mut new = target.guides.clone();
    new.push(guide);
    Some(Command::Batch(vec![
        Command::SetGuides { page: source.id, guides: old },
        Command::SetGuides { page: target.id, guides: new },
    ]))
}

/// A guide set to `at` on its page (for example a typed position): if that
/// place lies over another page (nearest on the canvas), it becomes that
/// page's guide at the same canvas place, so it can always be picked up.
pub fn set_position(doc: &Document, page: usize, index: usize, at: Length) -> Option<Command> {
    let p = doc.pages.get(page)?;
    let g = p.guides.get(index)?;
    let positions = document::pages::canvas_positions(doc);
    let (px, py) = positions[page];
    let half = |l: Length| Length::from_units(l.units() / 2);
    let (cx, cy) = if g.vertical { (px + at, py + half(p.height)) } else { (px + half(p.width), py + at) };
    let to = document::pages::nearest_page(doc, cx, cy).unwrap_or(page);
    let (tx, ty) = positions[to];
    let at_there = if g.vertical { cx - tx } else { cy - ty };
    moved_to_page(doc, page, index, to, at_there)
}

/// A guide deleted (one undo step).
pub fn removed(doc: &Document, page: usize, index: usize) -> Option<Command> {
    let p = doc.pages.get(page)?;
    let mut guides = p.guides.clone();
    (index < guides.len()).then(|| guides.remove(index))?;
    Some(Command::SetGuides { page: p.id, guides })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mm(v: f64) -> Length {
        Length::from_mm(v)
    }

    fn doc_with_guide() -> Document {
        let mut doc = Document::sample_pages(3);
        doc.pages[0].guides = vec![Guide { vertical: true, at: mm(50.0), spread: false }];
        doc
    }

    #[test]
    fn a_guide_is_found_near_the_mouse() {
        let doc = doc_with_guide();
        let x = mm(50.0).to_pt();
        let found = guide_at(&doc, 0, (x + 2.0, 100.0), 3.0).unwrap();
        assert_eq!((found.page, found.index), (0, 0));
        assert!(guide_at(&doc, 0, (x + 5.0, 100.0), 3.0).is_none(), "too far");
        assert!(guide_at(&doc, 1, (x, 100.0), 3.0).is_none(), "another page");
    }

    #[test]
    fn spread_guides_are_found_on_the_other_page() {
        let mut doc = Document::sample_pages(3);
        doc.facing_pages = true;
        doc.pages[1].guides = vec![Guide { vertical: false, at: mm(80.0), spread: true }];
        let found = guide_at(&doc, 2, (100.0, mm(80.0).to_pt()), 3.0).unwrap();
        assert_eq!((found.page, found.index), (1, 0));
    }

    #[test]
    fn guides_snap_or_land_on_whole_steps() {
        let doc = doc_with_guide();
        let step = mm(1.0);
        let all = AidSnap::default();
        // Near the left margin (10 mm): snaps to it.
        assert_eq!(place(&doc, 0, true, mm(10.6), mm(1.0), step, all, None), mm(10.0));
        // Free: whole millimetres.
        assert_eq!(place(&doc, 0, true, mm(33.4), mm(1.0), step, all, None), mm(33.0));
        // Moving the guide itself: it does not snap to where it was.
        assert_eq!(place(&doc, 0, true, mm(50.4), mm(1.0), step, all, Some((0, 0))), mm(50.0));
        assert_eq!(place(&doc, 0, true, mm(50.6), mm(0.1), mm(0.1), all, Some((0, 0))), mm(50.6));
    }

    #[test]
    fn adding_moving_and_deleting_are_undo_steps() {
        let doc = doc_with_guide();
        let mut d = doc.clone();
        let undo = add(&d, 0, Guide { vertical: false, at: mm(20.0), spread: false }).unwrap().apply(&mut d).unwrap();
        assert_eq!(d.pages[0].guides.len(), 2);
        undo.apply(&mut d).unwrap();
        assert_eq!(d, doc);
        moved(&d, 0, 0, mm(60.0)).unwrap().apply(&mut d).unwrap();
        assert_eq!(d.pages[0].guides[0].at, mm(60.0));
        assert!(moved(&d, 0, 0, mm(60.0)).is_none());
        removed(&d, 0, 0).unwrap().apply(&mut d).unwrap();
        assert!(d.pages[0].guides.is_empty());
        assert!(removed(&d, 0, 0).is_none());
    }

    #[test]
    fn a_guide_moved_onto_another_page_becomes_its_guide() {
        let doc = doc_with_guide();
        let mut d = doc.clone();
        let undo = moved_to_page(&d, 0, 0, 2, mm(70.0)).unwrap().apply(&mut d).unwrap();
        assert!(d.pages[0].guides.is_empty());
        assert_eq!(d.pages[2].guides, vec![Guide { vertical: true, at: mm(70.0), spread: false }]);
        undo.apply(&mut d).unwrap();
        assert_eq!(d, doc, "one undo step");
    }

    #[test]
    fn a_typed_position_over_another_page_moves_the_guide_there() {
        let mut doc = Document::sample_pages(3);
        doc.pages[0].guides = vec![Guide { vertical: false, at: mm(50.0), spread: false }];
        // 500 mm down from page 1's top: page 2 starts at 297 + 50 = 347 mm.
        set_position(&doc, 0, 0, mm(500.0)).unwrap().apply(&mut doc).unwrap();
        assert!(doc.pages[0].guides.is_empty());
        assert_eq!(doc.pages[1].guides[0].at, mm(153.0));
        // Within its own page it simply moves.
        set_position(&doc, 1, 0, mm(20.0)).unwrap().apply(&mut doc).unwrap();
        assert_eq!(doc.pages[1].guides[0].at, mm(20.0));
    }







    #[test]
    fn a_new_grid_replaces_the_old_one_and_hand_made_guides_stay() {
        use document::model::{GridFit, GridPattern};
        let mut doc = doc_with_guide();
        let thirds = GuideGrid { pattern: GridPattern::Thirds, fit: GridFit::Margins };
        set_grid(&doc, 0, Some(thirds)).unwrap().apply(&mut doc).unwrap();
        let golden = GuideGrid { pattern: GridPattern::Golden, fit: GridFit::Page };
        set_grid(&doc, 0, Some(golden)).unwrap().apply(&mut doc).unwrap();
        assert_eq!(doc.pages[0].guide_grid, Some(golden));
        assert_eq!(doc.pages[0].guides.len(), 1, "the hand-made guide stays");
        assert!(set_grid(&doc, 0, Some(golden)).is_none());
        clear(&doc, 0).unwrap().apply(&mut doc).unwrap();
        assert!(doc.pages[0].guides.is_empty());
        assert_eq!(doc.pages[0].guide_grid, Some(golden), "clearing hand-made guides keeps the grid");
    }
}
