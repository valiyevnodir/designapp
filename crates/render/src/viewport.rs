//! What part of the document a window shows: the current page and the
//! user's zoom and scroll (or "fit the current page or spread"). Window
//! positions are in window pixels (not real screen pixels).

use crate::View;
use document::model::Document;
use document::units::Length;

/// Zoom limits, in window pixels per PDF point.
pub const MIN_SCALE: f64 = 0.05;
pub const MAX_SCALE: f64 = 60.0;

#[derive(Debug, Clone, Copy, Default)]
pub struct Viewport {
    /// The user's zoom and scroll over the whole canvas (all pages, see
    /// `document::pages::canvas_positions`); None = fit the current page.
    pub user_view: Option<View>,
    pub page: usize,
    /// The canvas size in window pixels.
    pub width: f64,
    pub height: f64,
    /// Kept free above a page fit to the window (its canvas's name).
    pub above: f64,
    /// Window pixels per point at 100% = actual size (Step 20c; set by the
    /// window from the screen's real size, or for px documents 1 document
    /// px = 1 screen pixel). 0 = not known: 1 window pixel per point.
    pub hundred: f64,
}

impl Viewport {
    /// The current page's top-left corner on the canvas, in points.
    fn page_origin(&self, doc: &Document) -> Option<(f64, f64)> {
        let (x, y) = *document::pages::canvas_positions(doc).get(self.page)?;
        Some((x.to_pt(), y.to_pt()))
    }

    /// The view of the whole canvas: the user's, or the current page (or its
    /// spread) fit to the window.
    pub fn canvas_view(&self, doc: &Document) -> Option<View> {
        if let Some(v) = self.user_view {
            return Some(v);
        }
        let positions = document::pages::canvas_positions(doc);
        let spread = document::pages::spreads(doc).into_iter().find(|s| s.contains(&self.page))?;
        let b = spread
            .iter()
            .map(|&i| {
                let (x, y) = positions[i];
                let p = &doc.pages[i];
                [x.to_pt(), y.to_pt(), (x + p.width).to_pt(), (y + p.height).to_pt()]
            })
            .reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])?;
        let v = View::fit_box(self.width, self.height - self.above, b);
        Some(View { top: v.top + self.above, ..v })
    }

    /// The view of the current page: page positions <-> window.
    pub fn view(&self, doc: &Document) -> Option<View> {
        let (x, y) = self.page_origin(doc)?;
        Some(self.canvas_view(doc)?.shifted(x, y))
    }

    fn set_page_view(&mut self, doc: &Document, v: View) {
        if let Some((x, y)) = self.page_origin(doc) {
            let v = v.shifted(-x, -y);
            // The middle of the window stays on the canvas.
            let b = document::items::canvas_limits(doc);
            let keep = |start: f64, half: f64, lo: Length, hi: Length| half - ((half - start) / v.scale).clamp(lo.to_pt(), hi.to_pt()) * v.scale;
            let (left, top) = (keep(v.left, self.width / 2.0, b.left, b.right), keep(v.top, self.height / 2.0, b.top, b.bottom));
            // (Not a rounding error's worth of movement otherwise.)
            let near = |a: f64, b: f64| if (a - b).abs() < 1e-6 { a } else { b };
            self.user_view = Some(View { left: near(v.left, left), top: near(v.top, top), ..v });
        }
    }

    /// A window position as a position on the current page (points).
    pub fn page_point(&self, doc: &Document, wx: f64, wy: f64) -> Option<(f64, f64)> {
        let (x, y) = self.view(doc)?.to_page(wx, wy);
        Some((x.to_pt(), y.to_pt()))
    }

    /// Fit the current page (or spread) into the window again.
    pub fn fit(&mut self) {
        self.user_view = None;
    }

    /// Zoom by `factor`, keeping the window point (px, py) on the same spot.
    pub fn zoom_at(&mut self, doc: &Document, factor: f64, px: f64, py: f64) {
        let Some(v) = self.view(doc) else { return };
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let scale = (v.scale * factor).clamp(MIN_SCALE, MAX_SCALE);
        let ratio = scale / v.scale;
        self.set_page_view(doc, View { scale, left: px - (px - v.left) * ratio, top: py - (py - v.top) * ratio });
    }

    /// Scroll by (dx, dy) window pixels (the picture moves that way).
    pub fn scroll_by(&mut self, doc: &Document, dx: f64, dy: f64) {
        let Some(v) = self.view(doc) else { return };
        self.set_page_view(doc, View { left: v.left + dx, top: v.top + dy, ..v });
    }

    /// Make another page current without moving the picture.
    pub fn set_page(&mut self, doc: &Document, index: usize) {
        if index == self.page || index >= doc.pages.len() {
            return;
        }
        self.user_view = self.canvas_view(doc);
        self.page = index;
    }

    /// Go to another page and fit it (Page Up / Page Down).
    pub fn go_to_page(&mut self, doc: &Document, index: usize) {
        if !doc.pages.is_empty() {
            self.page = index.min(doc.pages.len() - 1);
            self.fit();
        }
    }

    /// Window pixels per point at 100%.
    fn hundred(&self) -> f64 {
        if self.hundred > 0.0 { self.hundred } else { 1.0 }
    }

    /// The zoom in percent (100 % = actual size, see `hundred`).
    pub fn zoom_percent(&self, doc: &Document) -> Option<f64> {
        Some(self.view(doc)?.scale / self.hundred() * 100.0)
    }

    /// Zoom to `percent` around the middle of the canvas (within the zoom
    /// limits). 100 = actual size.
    pub fn zoom_to(&mut self, doc: &Document, percent: f64) {
        let Some(v) = self.view(doc) else { return };
        if !percent.is_finite() || percent <= 0.0 {
            return;
        }
        let factor = self.hundred() * percent / 100.0 / v.scale;
        self.zoom_at(doc, factor, self.width / 2.0, self.height / 2.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (Document, Viewport) {
        let doc = Document::sample_pages(3);
        let v = Viewport { width: 800.0, height: 600.0, ..Viewport::default() };
        (doc, v)
    }

    #[test]
    fn zooming_keeps_the_point_under_the_mouse() {
        let (doc, mut vp) = setup();
        let before = vp.page_point(&doc, 300.0, 200.0).unwrap();
        vp.zoom_at(&doc, 2.0, 300.0, 200.0);
        let after = vp.page_point(&doc, 300.0, 200.0).unwrap();
        assert!((before.0 - after.0).abs() < 1e-3 && (before.1 - after.1).abs() < 1e-3);
        vp.zoom_at(&doc, 1e9, 0.0, 0.0);
        assert_eq!(vp.view(&doc).unwrap().scale, MAX_SCALE);
    }

    #[test]
    fn zooming_to_a_percent_uses_actual_size() {
        let (doc, mut vp) = setup();
        vp.hundred = 2.5;
        vp.zoom_to(&doc, 100.0);
        assert!((vp.view(&doc).unwrap().scale - 2.5).abs() < 1e-12);
        assert!((vp.zoom_percent(&doc).unwrap() - 100.0).abs() < 1e-9);
        vp.zoom_to(&doc, 400.0);
        assert!((vp.view(&doc).unwrap().scale - 10.0).abs() < 1e-12);
    }

    #[test]
    fn pages_fit_and_keep_their_place() {
        let (doc, mut vp) = setup();
        let fit = vp.view(&doc).unwrap();
        vp.scroll_by(&doc, 10.0, -5.0);
        let moved = vp.view(&doc).unwrap();
        assert_eq!((moved.left - fit.left, moved.top - fit.top), (10.0, -5.0));
        // Another page becomes current: the picture stays where it is.
        let canvas = vp.canvas_view(&doc).unwrap();
        vp.set_page(&doc, 1);
        assert_eq!(vp.canvas_view(&doc).unwrap(), canvas);
        // Page Down: the next page fit to the window.
        vp.go_to_page(&doc, 2);
        assert_eq!(vp.page, 2);
        assert!(vp.user_view.is_none());
    }
}
