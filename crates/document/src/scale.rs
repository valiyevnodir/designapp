//! Scaling the whole document (Step 20b): in a px document whose pixels stay
//! while its size on paper changes (a new ppi, or a new size on paper), every
//! length grows or shrinks by the same exact ratio: pages, margins, columns,
//! bleed, guides, objects, outlines, corners, text sizes, spacing, indents,
//! tab stops, auto layout gaps and padding, picture tiles, own dashes and the
//! named styles, master pages. Positions are page-relative, so pages scale round their
//! top-left corner. One undo step: the command swaps the whole scaled state
//! in, its reverse puts the exact old state back (no rounding on the way back).

use crate::edit::Command;
use crate::model::{Document, Guide, GridPattern, Margins, Object, ObjectKind, Page, Segment, Size, Style};
use crate::styles::{Setting, TextStyle};
use crate::text::{CharStyle, LineSpacing, ParagraphStyle};
use crate::units::{Density, Length};

/// Lengths times `num / den` (exact, rounded once to the nearest unit).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ratio {
    pub num: i64,
    pub den: i64,
}

impl Ratio {
    pub fn of(self, l: Length) -> Length {
        let (a, b) = (l.units() as i128 * self.num as i128, self.den.max(1) as i128);
        Length::from_units((a * 2 + b).div_euclid(b * 2) as i64)
    }

    /// The ratio that keeps the pixels when the density goes from `old` to
    /// `new`: lengths times old / new.
    pub fn keeping_pixels(old: Density, new: Density) -> Option<Ratio> {
        let num = old.pixels as i128 * new.per.units() as i128;
        let den = old.per.units() as i128 * new.pixels as i128;
        Ratio::reduced(num, den)
    }

    /// `num / den` in lowest terms (None when it is not positive).
    /// Exact when it fits, else the closest fraction that does (relative
    /// error far below a billionth of a unit on the largest page).
    pub fn reduced(num: i128, den: i128) -> Option<Ratio> {
        let (num, den) = crate::units::closest_fraction(num, den, 1_000_000_000_000_000)?;
        Some(Ratio { num, den })
    }
}

/// Everything a whole-document scale changes.
#[derive(Debug, Clone, PartialEq)]
pub struct Scaled {
    pub page_size: Size,
    pub margins: Margins,
    pub grid: crate::model::LayoutGrid,
    pub bleed: Margins,
    pub ppi: Option<Density>,
    pub pages: Vec<Page>,
    pub text_styles: Vec<TextStyle>,
    pub masters: Vec<crate::model::Master>,
}

impl Scaled {
    pub fn of(doc: &Document) -> Scaled {
        Scaled {
            page_size: doc.page_size,
            margins: doc.margins,
            grid: doc.grid,
            bleed: doc.bleed,
            ppi: doc.ppi,
            pages: doc.pages.clone(),
            text_styles: doc.text_styles.clone(),
            masters: doc.masters.clone(),
        }
    }

    /// Put this state into `doc`, giving back what was there.
    pub fn swap_into(self, doc: &mut Document) -> Scaled {
        let old = Scaled::of(doc);
        doc.page_size = self.page_size;
        doc.margins = self.margins;
        doc.grid = self.grid;
        doc.bleed = self.bleed;
        doc.ppi = self.ppi;
        doc.pages = self.pages;
        doc.text_styles = self.text_styles;
        doc.masters = self.masters;
        old
    }
}

/// The command that scales the whole document by `r` and sets its density
/// to `ppi`.
pub fn scale_document(doc: &Document, r: Ratio, ppi: Option<Density>) -> Command {
    let mut s = Scaled::of(doc);
    s.ppi = ppi;
    size(&mut s.page_size, r);
    margins(&mut s.margins, r);
    s.grid.column_gap = r.of(s.grid.column_gap);
    s.grid.row_gap = r.of(s.grid.row_gap);
    margins(&mut s.bleed, r);
    for p in &mut s.pages {
        page(p, r);
    }
    for m in &mut s.masters {
        page(&mut m.left, r);
        page(&mut m.right, r);
    }
    for st in &mut s.text_styles {
        for setting in &mut st.settings {
            match setting {
                Setting::Size(v) | Setting::SpaceBefore(v) | Setting::SpaceAfter(v) | Setting::IndentLeft(v) | Setting::IndentRight(v) | Setting::IndentFirst(v) => *v = r.of(*v),
                Setting::Spacing(LineSpacing::Exact(v)) => *v = r.of(*v),
                Setting::Tabs(tabs) => tabs.iter_mut().for_each(|t| t.at = r.of(t.at)),
                _ => {}
            }
        }
    }
    Command::SetScaled { state: Box::new(s) }
}

fn size(s: &mut Size, r: Ratio) {
    s.width = r.of(s.width);
    s.height = r.of(s.height);
}

fn margins(m: &mut Margins, r: Ratio) {
    m.top = r.of(m.top);
    m.bottom = r.of(m.bottom);
    m.inside = r.of(m.inside);
    m.outside = r.of(m.outside);
}

fn page(p: &mut Page, r: Ratio) {
    p.width = r.of(p.width);
    p.height = r.of(p.height);
    if let Some(m) = &mut p.margins {
        margins(m, r);
    }
    if let Some(g) = &mut p.grid {
        g.column_gap = r.of(g.column_gap);
        g.row_gap = r.of(g.row_gap);
    }
    for g in &mut p.guides {
        guide(g, r);
    }
    if let Some(GridPattern::Divide { column_gap, row_gap, .. }) = p.guide_grid.as_mut().map(|g| &mut g.pattern) {
        *column_gap = r.of(*column_gap);
        *row_gap = r.of(*row_gap);
    }
    for o in &mut p.objects {
        object(o, r);
    }
}

fn guide(g: &mut Guide, r: Ratio) {
    g.at = r.of(g.at);
    if let Some(s) = &mut g.slant {
        s.x = r.of(s.x);
        s.y = r.of(s.y);
    }
}

fn style(s: &mut Style, r: Ratio) {
    if let Some(st) = &mut s.stroke {
        st.width = r.of(st.width);
        if let crate::model::Dash::Own { dash, gap } = &mut st.dash {
            *dash = r.of(*dash);
            *gap = r.of(*gap);
        }
        if let Some(sides) = &mut st.sides {
            for w in [&mut sides.top, &mut sides.right, &mut sides.bottom, &mut sides.left].into_iter().flatten() {
                *w = r.of(*w);
            }
        }
    }
    if let Some(img) = &mut s.image {
        img.tile_width = img.tile_width.map(|w| r.of(w));
    }
}

fn chars(c: &mut CharStyle, r: Ratio) {
    c.size = r.of(c.size);
}

fn paragraph(p: &mut ParagraphStyle, r: Ratio) {
    if let LineSpacing::Exact(v) = &mut p.spacing {
        *v = r.of(*v);
    }
    for v in [&mut p.space_before, &mut p.space_after, &mut p.indent_left, &mut p.indent_right, &mut p.indent_first] {
        *v = r.of(*v);
    }
    for t in &mut p.tabs {
        t.at = r.of(t.at);
    }
}

fn object(o: &mut Object, r: Ratio) {
    if let Some(a) = &mut o.auto_number {
        a.distance = a.distance.map(|d| r.of(d));
        if let Some(p) = &mut a.placed {
            (p.x, p.y, p.width) = (r.of(p.x), r.of(p.y), r.of(p.width));
        }
    }
    if let Some(w) = &mut o.wrap {
        w.distance = w.distance.map(|d| r.of(d));
    }
    match &mut o.kind {
        ObjectKind::Group(g) => g.children.iter_mut().for_each(|c| object(c, r)),
        ObjectKind::Frame(f) => {
            (f.x, f.y, f.width, f.height) = (r.of(f.x), r.of(f.y), r.of(f.width), r.of(f.height));
            f.corner.size = r.of(f.corner.size);
            style(&mut f.style, r);
            if let Some(l) = &mut f.layout {
                l.gap = r.of(l.gap);
                l.gap_cross = r.of(l.gap_cross);
                let p = &mut l.padding;
                (p.top, p.right, p.bottom, p.left) = (r.of(p.top), r.of(p.right), r.of(p.bottom), r.of(p.left));
            }
            f.children.iter_mut().for_each(|c| object(c, r));
        }
        ObjectKind::Rect(b) | ObjectKind::Ellipse(b) => {
            (b.x, b.y, b.width, b.height) = (r.of(b.x), r.of(b.y), r.of(b.width), r.of(b.height));
            b.corner.size = r.of(b.corner.size);
            style(&mut b.style, r);
        }
        ObjectKind::Path(p) => {
            for s in &mut p.segments {
                let pts: Vec<&mut crate::model::Point> = match s {
                    Segment::Move { to } | Segment::Line { to } => vec![to],
                    Segment::Curve { c1, c2, to } => vec![c1, c2, to],
                    Segment::Close => vec![],
                };
                for pt in pts {
                    pt.x = r.of(pt.x);
                    pt.y = r.of(pt.y);
                }
            }
            style(&mut p.style, r);
        }
        ObjectKind::Text(t) => {
            (t.x, t.y, t.width, t.height) = (r.of(t.x), r.of(t.y), r.of(t.width), r.of(t.height));
            t.flow.gap = r.of(t.flow.gap);
            t.story.runs.iter_mut().for_each(|run| chars(&mut run.style, r));
            t.story.paragraphs.iter_mut().for_each(|p| paragraph(p, r));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::Unit;

    #[test]
    fn scaling_keeps_the_pixels_and_undo_is_exact() {
        let mut doc = crate::text::sample_document();
        doc.display_unit = Unit::Px(Density::SCREEN);
        doc.ppi = Some(Density::SCREEN);
        let before = doc.clone();
        let px = |d: &Document, l: Length| Unit::Px(d.density()).of(l);
        let w_px = px(&doc, doc.page_size.width);
        let first = |d: &Document| match &d.pages[0].objects.last().unwrap().kind {
            ObjectKind::Text(t) => (t.x, t.story.runs[0].style.size),
            other => panic!("{other:?}"),
        };
        let (x0, size0) = first(&doc);
        // 72 -> 144 ppi, pixels kept: everything half as big on paper.
        let new = Density::from_ppi(144.0).unwrap();
        let r = Ratio::keeping_pixels(Density::SCREEN, new).unwrap();
        assert_eq!(r, Ratio { num: 1, den: 2 });
        let back = scale_document(&doc, r, Some(new)).apply(&mut doc).unwrap();
        assert!((px(&doc, doc.page_size.width) - w_px).abs() < 1e-3);
        let (x1, size1) = first(&doc);
        assert_eq!(x1, r.of(x0));
        assert_eq!(size1, r.of(size0));
        back.apply(&mut doc).unwrap();
        assert_eq!(doc, before);
    }
}
