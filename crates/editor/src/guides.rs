//! Guides (lines that help placing things; they never print): finding one
//! under the mouse, placing one with snapping, and the commands to add, move
//! and delete them (each one undo step). No UI code.

use document::units::Step;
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
        let d = if let Some(s) = g.slant {
            // A diagonal guide: the distance to its line, on its page (or spread).
            if !(inside_y && (inside_x || g.spread)) {
                return;
            }
            let moved = document::model::Slant { x: s.x + dx, ..s };
            document::aids::slant_distance(&moved, at)
        } else if g.vertical {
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
    step: Step,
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

/// Where the point of a guide held by the mouse lands (point 6): its x on a
/// vertical line and its y on a horizontal line nearby (page edges, margins,
/// grids, other guides, object edges and centers), each on its own, so at a
/// crossing it lands exactly on the crossing; otherwise whole `step`s.
#[allow(clippy::too_many_arguments)]
pub fn place_point(
    doc: &Document,
    page: usize,
    x: Length,
    y: Length,
    distance: Length,
    step: Step,
    aids: AidSnap,
    except: Option<(usize, usize)>,
) -> (Length, Length) {
    let mut d = doc.clone();
    if let Some((p, i)) = except {
        if p < d.pages.len() && i < d.pages[p].guides.len() {
            d.pages[p].guides.remove(i);
        }
    }
    let targets = snap::targets_with(&d, page, &[], aids);
    (
        snap::snap_value(x, &targets.xs, distance, true, step),
        snap::snap_value(y, &targets.ys, distance, true, step),
    )
}

/// A guide replaced by `new` on page `to` (the same page or another one,
/// where it becomes that page's guide). One undo step; None if unchanged.
pub fn replace(doc: &Document, from: usize, index: usize, to: usize, new: Guide) -> Option<Command> {
    let source = doc.pages.get(from)?;
    let old = *source.guides.get(index)?;
    if from == to {
        if old == new {
            return None;
        }
        let mut guides = source.guides.clone();
        guides[index] = new;
        return Some(Command::SetGuides { page: source.id, guides });
    }
    let target = doc.pages.get(to)?;
    let mut left = source.guides.clone();
    left.remove(index);
    let mut there = target.guides.clone();
    there.push(new);
    Some(Command::Batch(vec![
        Command::SetGuides { page: source.id, guides: left },
        Command::SetGuides { page: target.id, guides: there },
    ]))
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
    let guide = Guide { at, ..*doc.pages.get(from)?.guides.get(index)? };
    replace(doc, from, index, to, guide)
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

// --- Guides across the whole canvas, and on the pages of any item -----------

/// Where a guide belongs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Home {
    /// The canvas itself: the guide runs across the whole file.
    Canvas,
    /// A page of an item (by their places).
    Page { item: usize, page: usize },
}

/// Where a guide dropped at a canvas point goes: the page there, or outside
/// every page the canvas.
pub fn home_at(doc: &Document, x: Length, y: Length) -> Home {
    if doc.editing.is_some() {
        return document::pages::page_at(doc, x, y).map_or(Home::Canvas, |page| Home::Page { item: doc.place, page });
    }
    document::items::page_at(doc, x, y).map_or(Home::Canvas, |f| Home::Page { item: f.item, page: f.page })
}

/// The canvas guide nearest to a canvas point within `tol` points.
pub fn canvas_guide_at(doc: &Document, x: Length, y: Length, tol: f64) -> Option<usize> {
    let off = |g: &Guide| ((if g.vertical { x } else { y }) - g.at).to_pt().abs();
    let (i, d) = doc.canvas_guides.iter().enumerate().map(|(i, g)| (i, off(g))).min_by(|a, b| a.1.total_cmp(&b.1))?;
    (d <= tol).then_some(i)
}

/// Where a guide dragged to `raw` (a canvas position) lands on the canvas:
/// on an edge or the middle of a page of any item, another canvas guide, or
/// a loose object within `distance`; otherwise whole steps from `origin`.
pub fn place_on_canvas(doc: &Document, vertical: bool, raw: Length, distance: Length, step: Step, origin: Length, except: Option<usize>) -> Length {
    let mut targets = snap::canvas_targets(doc, None);
    for (_, g) in doc.canvas_guides.iter().enumerate().filter(|(i, _)| Some(*i) != except) {
        let line = snap::Line { at: g.at, from: raw, to: raw };
        if g.vertical { targets.xs.push(line) } else { targets.ys.push(line) }
    }
    let lines = if vertical { &targets.xs } else { &targets.ys };
    let near = lines.iter().map(|l| l.at).filter(|at| (*at - raw).units().abs() <= distance.units()).min_by_key(|at| (*at - raw).units().abs());
    near.unwrap_or_else(|| origin + crate::select::round_to_step(raw - origin, step))
}

/// A guide taken from its place (`from`: where it belongs and its place in
/// the list), put at `to` (positions there), moved, or placed new: one undo
/// step; None when nothing changes.
pub fn put(doc: &Document, from: Option<(Home, usize)>, to: Option<(Home, Guide)>) -> Option<Command> {
    let list = |home: Home| -> Option<Vec<Guide>> {
        Some(match home {
            Home::Canvas => doc.canvas_guides.clone(),
            Home::Page { item, page } if item == doc.place => doc.pages.get(page)?.guides.clone(),
            Home::Page { item, page } => doc.items().nth(item)?.1.get(page)?.guides.clone(),
        })
    };
    let set = |home: Home, guides: Vec<Guide>| -> Option<Command> {
        Some(match home {
            Home::Canvas => Command::SetCanvasGuides { guides },
            Home::Page { item, page } if item == doc.place => Command::SetGuides { page: doc.pages.get(page)?.id, guides },
            Home::Page { item, page } => {
                let (info, pages, _) = doc.items().nth(item)?;
                Command::InItem { item: info.id, command: Box::new(Command::SetGuides { page: pages.get(page)?.id, guides }) }
            }
        })
    };
    // (A diagonal guide has no place on the canvas: it keeps to pages.)
    if let Some((Home::Canvas, Guide { slant: Some(_), .. })) = to {
        return None;
    }
    let mut commands = Vec::new();
    match (from, to) {
        (Some((a, index)), Some((b, guide))) if a == b => {
            let mut guides = list(a)?;
            if *guides.get(index)? == guide {
                return None;
            }
            guides[index] = guide;
            commands.push(set(a, guides)?);
        }
        _ => {
            if let Some((home, index)) = from {
                let mut guides = list(home)?;
                (index < guides.len()).then(|| guides.remove(index))?;
                commands.push(set(home, guides)?);
            }
            if let Some((home, guide)) = to {
                let mut guides = list(home)?;
                guides.push(guide);
                commands.push(set(home, guides)?);
            }
        }
    }
    (!commands.is_empty()).then_some(Command::Batch(commands))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mm(v: f64) -> Length {
        Length::from_mm(v)
    }

    fn doc_with_guide() -> Document {
        let mut doc = Document::sample_pages(3);
        doc.pages[0].guides = vec![Guide { vertical: true, at: mm(50.0), spread: false, slant: None }];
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
        doc.pages[1].guides = vec![Guide { vertical: false, at: mm(80.0), spread: true, slant: None }];
        let found = guide_at(&doc, 2, (100.0, mm(80.0).to_pt()), 3.0).unwrap();
        assert_eq!((found.page, found.index), (1, 0));
    }

    #[test]
    fn guides_snap_or_land_on_whole_steps() {
        let doc = doc_with_guide();
        let step: Step = mm(1.0).into();
        let all = AidSnap::default();
        // Near the left margin (10 mm): snaps to it.
        assert_eq!(place(&doc, 0, true, mm(10.6), mm(1.0), step, all, None), mm(10.0));
        // Free: whole millimetres.
        assert_eq!(place(&doc, 0, true, mm(33.4), mm(1.0), step, all, None), mm(33.0));
        // Moving the guide itself: it does not snap to where it was.
        assert_eq!(place(&doc, 0, true, mm(50.4), mm(1.0), step, all, Some((0, 0))), mm(50.0));
        assert_eq!(place(&doc, 0, true, mm(50.6), mm(0.1), mm(0.1).into(), all, Some((0, 0))), mm(50.6));
    }

    #[test]
    fn adding_moving_and_deleting_are_undo_steps() {
        let doc = doc_with_guide();
        let mut d = doc.clone();
        let undo = add(&d, 0, Guide { vertical: false, at: mm(20.0), spread: false, slant: None }).unwrap().apply(&mut d).unwrap();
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
        assert_eq!(d.pages[2].guides, vec![Guide { vertical: true, at: mm(70.0), spread: false, slant: None }]);
        undo.apply(&mut d).unwrap();
        assert_eq!(d, doc, "one undo step");
    }

    #[test]
    fn a_typed_position_over_another_page_moves_the_guide_there() {
        let mut doc = Document::sample_pages(3);
        doc.pages[0].guides = vec![Guide { vertical: false, at: mm(50.0), spread: false, slant: None }];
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

    #[test]
    fn diagonal_guides_are_found_and_the_held_point_snaps_to_crossings() {
        use document::model::{GridFit, GridPattern, GuideGrid};
        let mut doc = Document::sample_pages(1);
        let diagonal = Guide::at_angle(mm(105.0), mm(148.5), 30.0, false);
        doc.pages[0].guides = vec![diagonal];
        let on_line = |d: f64| (mm(105.0).to_pt() + d * 30f64.to_radians().cos(), mm(148.5).to_pt() - d * 30f64.to_radians().sin());
        assert!(guide_at(&doc, 0, on_line(100.0), 3.0).is_some());
        let off = on_line(100.0);
        assert!(guide_at(&doc, 0, (off.0, off.1 + 10.0), 3.0).is_none());
        // A halves grid in the margins crosses at (105, 148.5): the held point
        // lands exactly there from nearby.
        doc.pages[0].guide_grid = Some(GuideGrid { pattern: GridPattern::Halves, fit: GridFit::Margins });
        let (x, y) = place_point(&doc, 0, mm(105.4), mm(148.9), mm(1.0), mm(1.0).into(), AidSnap::default(), Some((0, 0)));
        assert_eq!((x, y), (mm(105.0), mm(148.5)));
        // Replacing it on the same page keeps one guide.
        let moved = Guide::at_angle(x, y, 30.0, false);
        let mut d = doc.clone();
        replace(&d, 0, 0, 0, Guide::at_angle(mm(50.0), mm(50.0), 30.0, false)).unwrap().apply(&mut d).unwrap();
        assert_eq!(d.pages[0].guides.len(), 1);
        assert!(replace(&doc, 0, 0, 0, moved).is_none(), "unchanged");
    }

    #[test]
    fn guides_go_between_the_canvas_and_pages_of_any_item() {
        let mut doc = doc_with_guide();
        let (c, _) = document::items::new_item(&mut doc);
        c.apply(&mut doc).unwrap();
        // Page 1 lies from x -105 to 105; between the items is only canvas.
        assert_eq!(home_at(&doc, mm(0.0), mm(10.0)), Home::Page { item: 0, page: 0 });
        assert_eq!(home_at(&doc, mm(130.0), mm(10.0)), Home::Canvas);
        let from = (Home::Page { item: 0, page: 0 }, 0);
        let back = put(&doc, Some(from), Some((Home::Canvas, Guide::straight(true, mm(130.0))))).unwrap().apply(&mut doc).unwrap();
        assert_eq!((doc.pages[0].guides.len(), doc.canvas_guides.len()), (0, 1));
        assert_eq!(canvas_guide_at(&doc, mm(130.1), mm(9999.0), 1.0), Some(0), "it runs across everything");
        // Objects on a page snap to it (a horizontal one crosses the page).
        doc.canvas_guides.push(Guide::straight(false, mm(33.0)));
        assert!(snap::targets(&doc, 0, &[]).ys.iter().any(|l| l.at == mm(33.0)));
        doc.canvas_guides.pop();
        // Onto the other item's page, and saved with the file.
        put(&doc, Some((Home::Canvas, 0)), Some((Home::Page { item: 1, page: 0 }, Guide::straight(true, mm(5.0))))).unwrap().apply(&mut doc).unwrap();
        assert_eq!((doc.waiting[0].pages[0].guides.len(), doc.canvas_guides.len()), (1, 0));
        let _ = back;
        doc.canvas_guides = vec![Guide::straight(false, mm(-20.0))];
        let bytes = document::pdf::to_pdf_bytes(&doc).unwrap();
        assert_eq!(document::load::from_pdf_bytes_checked(&bytes).unwrap().document.canvas_guides, doc.canvas_guides);
        // Placing: the item's edge at 155 catches it, else whole steps.
        let place = |raw: f64| place_on_canvas(&doc, true, mm(raw), mm(1.0), mm(1.0).into(), mm(0.0), None);
        assert_eq!((place(154.4), place(140.3)), (mm(155.0), mm(140.0)));
    }
}
