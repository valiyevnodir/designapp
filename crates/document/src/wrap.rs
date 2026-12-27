//! Text wrap (Step 22): text moves out of the way of an object. Here: the
//! settings, the area an object keeps free of text (its box, or its real
//! outline, with the distance around it), and which objects push the text of
//! a page. `text::flow` puts the lines around these areas.
//!
//! An area answers one question: which stretch does it take between two
//! heights? For an outline it is kept as thin rows, each with its leftmost
//! and rightmost point, so text never runs into holes or bays of a shape.
//! Positions here are points on the page, y down.

use crate::bounds;
use crate::model::{Document, ImageMode, Object, ObjectKind, Segment};
use crate::units::Length;
use kurbo::{Affine, BezPath, PathEl, Point};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

/// How text goes round an object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wrap {
    pub kind: WrapKind,
    #[serde(default, skip_serializing_if = "WrapSide::is_both")]
    pub side: WrapSide,
    /// The space kept free: top, right, bottom, left (a shape's outline uses
    /// the first one all round).
    pub distance: [Length; 4],
    /// Photos with see-through parts: how solid a spot must be to count, in
    /// percent (soft shadows are fainter and do not push the text).
    #[serde(default = "Wrap::standard_solid", skip_serializing_if = "Wrap::is_standard_solid")]
    pub solid: u8,
    /// Only read: files of 24-26 Dec 2026 had "Skip white background" here
    /// (now the photo's own setting, `clear`; see `take_over_white`).
    #[serde(default, skip_serializing)]
    pub(crate) skip_white: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WrapKind {
    /// Around the object's box.
    Box,
    /// Along its real outline.
    Shape,
    /// No text beside it: the lines go on below.
    Jump,
}

/// Where the text goes beside the object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum WrapSide {
    #[default]
    Both,
    Left,
    Right,
    /// The side with more room (one side for the whole object).
    Wider,
}

impl WrapSide {
    fn is_both(&self) -> bool {
        *self == WrapSide::Both
    }
}

impl Wrap {
    pub const STANDARD_SOLID: u8 = 50;

    /// 3 mm all round, text on both sides.
    pub fn new(kind: WrapKind) -> Wrap {
        Wrap { kind, side: WrapSide::Both, distance: [Length::from_mm(3.0); 4], solid: Self::STANDARD_SOLID, skip_white: false }
    }

    fn standard_solid() -> u8 {
        Self::STANDARD_SOLID
    }

    fn is_standard_solid(v: &u8) -> bool {
        *v == Self::STANDARD_SOLID
    }
}

/// The area an object keeps free of text, the distance included.
#[derive(Debug, Clone, PartialEq)]
pub enum Area {
    /// Left, top, right, bottom.
    Box([f64; 4]),
    Rows(Rows),
}

/// An outline as thin rows from `top` down, `step` high each: the leftmost
/// and rightmost point in each; and how far around it stays free.
#[derive(Debug, Clone, PartialEq)]
pub struct Rows {
    top: f64,
    step: f64,
    rows: Vec<Option<(f64, f64)>>,
    reach: f64,
}

impl Rows {
    /// Empty rows between two heights.
    fn between(top: f64, bottom: f64) -> Rows {
        let height = (bottom - top).max(0.0);
        let step = (height / 3000.0).max(0.5);
        Rows { top, step, rows: vec![None; (height / step).ceil() as usize + 1], reach: 0.0 }
    }

    fn add(&mut self, y0: f64, y1: f64, x0: f64, x1: f64) {
        let last = self.rows.len() as i64 - 1;
        let row = |y: f64| (((y - self.top) / self.step).floor() as i64).clamp(0, last) as usize;
        let (a, b) = (row(y0.min(y1)), row(y0.max(y1)));
        for r in &mut self.rows[a..=b] {
            let (l, h) = (x0.min(x1), x0.max(x1));
            *r = Some(r.map_or((l, h), |(p, q)| (p.min(l), q.max(h))));
        }
    }

    /// A straight edge: every row it passes reaches as far as it does there.
    fn add_edge(&mut self, a: Point, b: Point) {
        let (a, b) = if a.y <= b.y { (a, b) } else { (b, a) };
        let at = |y: f64| if b.y - a.y < 1e-9 { b.x } else { a.x + (b.x - a.x) * (y - a.y) / (b.y - a.y) };
        // Counted in whole rows: going on from height to height could stay
        // on one spot for ever through rounding (it froze the window, 26 Dec).
        let last = self.rows.len() - 1;
        let row = |y: f64| (((y - self.top) / self.step).floor().max(0.0) as usize).min(last);
        let (first, end) = (row(a.y), row(b.y));
        for i in first..=end {
            let from = if i == first { a.x } else { at((self.top + i as f64 * self.step).clamp(a.y, b.y)) };
            let to = if i == end { b.x } else { at((self.top + (i + 1) as f64 * self.step).clamp(a.y, b.y)) };
            let (l, h) = (from.min(to), from.max(to));
            let r = &mut self.rows[i];
            *r = Some(r.map_or((l, h), |(p, q)| (p.min(l), q.max(h))));
        }
    }

    fn of_paths(paths: &[BezPath]) -> Option<Rows> {
        let boxes = paths.iter().filter(|p| !p.elements().is_empty()).map(kurbo::Shape::bounding_box);
        let all = boxes.reduce(|a, b| a.union(b))?;
        let mut rows = Rows::between(all.y0, all.y1);
        for path in paths {
            let (mut at, mut start) = (Point::ZERO, Point::ZERO);
            kurbo::flatten(path.iter(), 0.05, |el| match el {
                PathEl::MoveTo(p) => (at, start) = (p, p),
                PathEl::LineTo(p) => {
                    rows.add_edge(at, p);
                    at = p;
                }
                PathEl::ClosePath => {
                    rows.add_edge(at, start);
                    at = start;
                }
                _ => {}
            });
        }
        Some(rows)
    }

    /// Both together.
    fn join(self, other: Rows) -> Rows {
        let bottom = |r: &Rows| r.top + r.step * r.rows.len() as f64;
        let mut out = Rows::between(self.top.min(other.top), bottom(&self).max(bottom(&other)));
        for r in [&self, &other] {
            for (i, row) in r.rows.iter().enumerate() {
                if let Some((l, h)) = row {
                    let y = r.top + i as f64 * r.step;
                    out.add(y + 1e-6, y + r.step - 1e-6, *l, *h);
                }
            }
        }
        out
    }

    /// Only what lies inside `other` too.
    fn cut_to(mut self, other: &Rows) -> Rows {
        let (top, step) = (self.top, self.step);
        for (i, row) in self.rows.iter_mut().enumerate() {
            let y = top + i as f64 * step;
            *row = row.and_then(|(l, h)| {
                let (a, b) = other.across(y + 1e-6, y + step - 1e-6)?;
                let (l, h) = (l.max(a), h.min(b));
                (l <= h).then_some((l, h))
            });
        }
        self
    }

    fn across(&self, y0: f64, y1: f64) -> Option<(f64, f64)> {
        let row = |y: f64| ((y - self.top) / self.step).floor();
        let (a, b) = (row(y0 - self.reach).max(0.0), row(y1 + self.reach).min(self.rows.len() as f64 - 1.0));
        if b < a {
            return None;
        }
        let mut out: Option<(f64, f64)> = None;
        for i in a as usize..=b as usize {
            let Some((l, h)) = self.rows[i] else { continue };
            // How far this row is above or below the stretch asked about:
            // the free space is round the outline like a pen going along it.
            let (t, bt) = (self.top + i as f64 * self.step, self.top + (i + 1) as f64 * self.step);
            let away = (y0 - bt).max(t - y1).max(0.0);
            if away >= self.reach && (away > 0.0 || bt <= y0 || t >= y1) {
                continue;
            }
            let reach = (self.reach * self.reach - away * away).max(0.0).sqrt();
            out = Some(out.map_or((l - reach, h + reach), |(p, q): (f64, f64)| (p.min(l - reach), q.max(h + reach))));
        }
        out
    }
}

impl Area {
    /// The stretch the area takes between two heights (None: it is not there).
    pub fn across(&self, y0: f64, y1: f64) -> Option<(f64, f64)> {
        match self {
            Area::Box(b) => (y1 > b[1] + 1e-3 && y0 < b[3] - 1e-3).then_some((b[0], b[2])),
            Area::Rows(r) => r.across(y0, y1),
        }
    }

    /// Left, top, right, bottom.
    pub fn bounds(&self) -> [f64; 4] {
        match self {
            Area::Box(b) => *b,
            Area::Rows(r) => {
                let mut out = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
                for (i, row) in r.rows.iter().enumerate() {
                    if let Some((l, h)) = row {
                        let y = r.top + i as f64 * r.step;
                        out = [out[0].min(l - r.reach), out[1].min(y - r.reach), out[2].max(h + r.reach), out[3].max(y + r.step + r.reach)];
                    }
                }
                out
            }
        }
    }

    /// The area's edge, to show it round the object.
    pub fn outline(&self) -> Vec<(f64, f64)> {
        let b = self.bounds();
        if let Area::Box(_) = self {
            return vec![(b[0], b[1]), (b[2], b[1]), (b[2], b[3]), (b[0], b[3])];
        }
        let step = ((b[3] - b[1]) / 400.0).max(0.5);
        let (mut left, mut right) = (Vec::new(), Vec::new());
        let mut y = b[1];
        while y < b[3] {
            if let Some((l, r)) = self.across(y, y + 1e-3) {
                left.push((l, y));
                right.push((r, y));
            }
            y += step;
        }
        right.reverse();
        left.extend(right);
        left
    }

    pub fn moved(&self, dx: f64, dy: f64) -> Area {
        match self {
            Area::Box(b) => Area::Box([b[0] + dx, b[1] + dy, b[2] + dx, b[3] + dy]),
            Area::Rows(r) => Area::Rows(Rows {
                top: r.top + dy,
                rows: r.rows.iter().map(|x| x.map(|(l, h)| (l + dx, h + dx))).collect(),
                ..r.clone()
            }),
        }
    }

    /// The area seen from a turned text frame.
    pub fn through(&self, m: Affine) -> Option<Area> {
        let mut path = BezPath::new();
        for (i, p) in self.outline().into_iter().enumerate() {
            let p = m * Point::new(p.0, p.1);
            if i == 0 { path.move_to(p) } else { path.line_to(p) }
        }
        if path.elements().is_empty() {
            return None;
        }
        path.close_path();
        Rows::of_paths(&[path]).map(Area::Rows)
    }
}

/// The area `object` keeps free of text with these settings.
pub fn area(doc: &Document, object: &Object, wrap: &Wrap) -> Option<Area> {
    if object.hidden {
        return None;
    }
    let d = wrap.distance.map(|l| l.to_pt().max(0.0));
    if wrap.kind == WrapKind::Shape {
        let mut rows = rows_of(doc, object, wrap)?;
        rows.reach = d[0];
        return rows.rows.iter().any(Option::is_some).then_some(Area::Rows(rows));
    }
    let b = bounds::bounds(object)?;
    Some(Area::Box([b.left.to_pt() - d[3], b.top.to_pt() - d[0], b.right.to_pt() + d[1], b.bottom.to_pt() + d[2]]))
}

/// Has the object a photo whose outline can be followed?
pub fn has_picture(object: &Object) -> bool {
    match &object.kind {
        ObjectKind::Group(g) => g.children.iter().any(has_picture),
        kind => crate::model::style_of(kind).is_some_and(|s| s.image.is_some()),
    }
}

const PT: f64 = 1.0 / Length::UNITS_PER_POINT as f64;

fn path_of(segments: &[Segment]) -> BezPath {
    let p = |p: crate::model::Point| Point::new(p.x.to_pt(), p.y.to_pt());
    let mut path = BezPath::new();
    for s in segments {
        match *s {
            Segment::Move { to } => path.move_to(p(to)),
            Segment::Line { to } => path.line_to(p(to)),
            Segment::Curve { c1, c2, to } => path.curve_to(p(c1), p(c2), p(to)),
            Segment::Close => path.close_path(),
        }
    }
    path
}

fn rows_of(doc: &Document, object: &Object, wrap: &Wrap) -> Option<Rows> {
    if object.hidden {
        return None;
    }
    let kind = match &object.kind {
        ObjectKind::Group(g) => return g.children.iter().filter_map(|c| rows_of(doc, c, wrap)).reduce(Rows::join),
        ObjectKind::Text(t) => {
            let b = crate::turn::own_box(&object.kind)?;
            let corners = crate::turn::turned_corners(&ObjectKind::Text(t.clone()), &b);
            let mut path = BezPath::new();
            for (i, (x, y)) in corners.into_iter().enumerate() {
                let p = Point::new(x * PT, y * PT);
                if i == 0 { path.move_to(p) } else { path.line_to(p) }
            }
            path.close_path();
            return Rows::of_paths(&[path]);
        }
        ObjectKind::Frame(f) => std::borrow::Cow::Owned(ObjectKind::Rect(f.as_box())),
        kind => std::borrow::Cow::Borrowed(kind),
    };
    let (segments, style) = bounds::outline_of(&kind)?;
    let mut paths = vec![path_of(&segments)];
    let stroke = style.stroke.filter(|s| s.width.units() > 0);
    if let Some(stroke) = stroke {
        if stroke.sides.is_some() && crate::model::box_corner(&kind).is_some() {
            // Only some sides drawn: the box they reach.
            let b = bounds::kind_bounds(&kind)?;
            paths.push(kurbo::Shape::to_path(&kurbo::Rect::new(b.left.to_pt(), b.top.to_pt(), b.right.to_pt(), b.bottom.to_pt()), 0.1));
        } else if stroke.place_on(&segments) != crate::model::StrokePlace::Inside {
            paths.extend(bounds::stroke_paths(&segments, &stroke).into_iter().map(|p| Affine::scale(PT) * p));
        }
    }
    let rows = Rows::of_paths(&paths)?;
    // A photo alone (no colour or outline of the shape behind it): what can
    // be seen of it.
    let Some(fill) = style.image.as_ref().filter(|i| style.fill.is_none() && stroke.is_none() && i.mode != ImageMode::Tile) else {
        return Some(rows);
    };
    let Some(data) = doc.image_data.get(&fill.image) else { return Some(rows) };
    if !data.has_alpha() && fill.clear.is_none() {
        return Some(rows);
    }
    let own = crate::turn::own_box(&kind)?;
    let own = [own.left.to_pt(), own.top.to_pt(), own.right.to_pt(), own.bottom.to_pt()];
    let place = crate::image::placement(fill, data.shown_size(), own);
    let turn = crate::turn::matrix_pt(&kind).unwrap_or(Affine::IDENTITY);
    let to_own = Affine::new(crate::image::raw_matrix(data.orientation(), place));
    // Worked out as if it stood at the page's corner: a photo being dragged
    // keeps its outline.
    let (x, y) = (own[0], own[1]);
    let (there, back) = (Affine::translate((x, y)), Affine::translate((-x, -y)));
    match photo_rows(&fill.image, data, back * to_own, [0.0, 0.0, own[2] - x, own[3] - y], back * turn * there, wrap, fill.clear) {
        Some(mut seen) => {
            seen.top += y;
            seen.rows.iter_mut().flatten().for_each(|r| *r = (r.0 + x, r.1 + x));
            Some(seen.cut_to(&rows))
        }
        None => Some(rows),
    }
}

/// "Skip white background" of older files becomes the photo's see-through
/// background, white.
pub(crate) fn take_over_white(doc: &mut Document) {
    fn give(o: &mut Object) {
        let style = match &mut o.kind {
            ObjectKind::Rect(b) | ObjectKind::Ellipse(b) => Some(&mut b.style),
            ObjectKind::Frame(f) => Some(&mut f.style),
            ObjectKind::Path(p) => Some(&mut p.style),
            _ => None,
        };
        if let Some(fill) = style.and_then(|s| s.image.as_mut()) {
            fill.clear = Some(crate::clear::ClearColor { color: crate::model::Color { r: 255, g: 255, b: 255 }, near: 6, everywhere: false });
        }
        o.children_mut().into_iter().flatten().for_each(give);
    }
    fn walk(list: &mut [Object]) {
        for o in list {
            if o.wrap.as_mut().is_some_and(|w| std::mem::take(&mut w.skip_white)) {
                give(o);
            }
            if let Some(children) = o.children_mut() {
                walk(children);
            }
        }
    }
    doc.object_lists_mut().for_each(|l| walk(l));
}

/// A photo made small: for each spot how solid it is, and its colour.
struct Small {
    width: usize,
    height: usize,
    solid: Vec<u8>,
    /// Red, green, blue.
    colors: Vec<u8>,
}

const SMALL_SIDE: usize = 800;
const SMALL_KEPT: usize = 24;
/// Shared by all threads: whoever reads a photo first makes its small copy
/// too (`remember_small`). The latest used last.
static SMALL: std::sync::Mutex<Vec<(String, Arc<Small>)>> = std::sync::Mutex::new(Vec::new());
const ROWS_KEPT: usize = 256;

thread_local! {
    static PHOTO_ROWS: RefCell<HashMap<String, Rows>> = RefCell::new(HashMap::new());
}

fn known_small(key: &str) -> Option<Arc<Small>> {
    let mut all = SMALL.lock().unwrap_or_else(|e| e.into_inner());
    let i = all.iter().position(|e| e.0 == key)?;
    let found = all.remove(i);
    all.push(found);
    all.last().map(|e| e.1.clone())
}

/// Makes a photo's small copy from its pixels just read for the screen
/// (`channels` values each; 4: with their see-through value), so that text wrap and the see-through
/// background need not read a big photo again while the window waits.
pub fn remember_small(key: &str, width: u32, height: u32, channels: usize, pixels: &[u8], alpha: Option<&[u8]>) {
    if known_small(key).is_some() {
        return;
    }
    let own = (channels == 4).then(|| pixels.iter().skip(3).step_by(4).copied().collect::<Vec<u8>>());
    if let Some(made) = make_small(width as usize, height as usize, channels, pixels, alpha.or(own.as_deref())) {
        keep_small(key, Arc::new(made));
    }
}

fn keep_small(key: &str, small: Arc<Small>) {
    let mut all = SMALL.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|e| e.0 != key);
    if all.len() >= SMALL_KEPT {
        all.remove(0);
    }
    all.push((key.to_string(), small));
}

fn small(key: &str, data: &crate::image::ImageData) -> Option<Arc<Small>> {
    if let Some(found) = known_small(key) {
        return Some(found);
    }
    let data = data.in_memory()?;
    let (w, h) = data.raw_size();
    let (channels, pixels, alpha) = data.pixels()?;
    let out = Arc::new(make_small(w as usize, h as usize, channels as usize, &pixels, alpha.as_deref())?);
    keep_small(key, out.clone());
    Some(out)
}

/// The likely background colour of a photo (`clear::edge_color`), from its
/// small copy.
pub fn edge_color(key: &str, data: &crate::image::ImageData) -> Option<crate::model::Color> {
    let s = small(key, data)?;
    crate::clear::edge_color_of(s.width, s.height, 3, &s.colors, Some(&s.solid))
}

fn make_small(w: usize, h: usize, channels: usize, pixels: &[u8], alpha: Option<&[u8]>) -> Option<Small> {
    if w == 0 || h == 0 || pixels.len() < w * h * channels {
        return None;
    }
    let cell = w.max(h).div_ceil(SMALL_SIDE).max(1);
    let (sw, sh) = (w.div_ceil(cell), h.div_ceil(cell));
    let mut out = Small { width: sw, height: sh, solid: Vec::with_capacity(sw * sh), colors: Vec::with_capacity(sw * sh * 3) };
    for cy in 0..sh {
        for cx in 0..sw {
            let (mut solid, mut sum, mut n) = (0u64, [0u64; 3], 0u64);
            for y in cy * cell..((cy + 1) * cell).min(h) {
                for x in cx * cell..((cx + 1) * cell).min(w) {
                    let i = y * w + x;
                    solid += alpha.map_or(255, |a| a[i]) as u64;
                    (0..3).for_each(|c| sum[c] += pixels[i * channels + if channels == 1 { 0 } else { c }] as u64);
                    n += 1;
                }
            }
            out.solid.push((solid / n.max(1)) as u8);
            out.colors.extend(sum.map(|s| (s / n.max(1)) as u8));
        }
    }
    Some(out)
}

/// What can be seen of a photo inside its shape's box, as rows on the page.
/// `to_own` puts the stored picture (0..1) into the shape's upright space,
/// `turn` puts that on the page. None: the photo cannot be read.
fn photo_rows(key: &str, data: &crate::image::ImageData, to_own: Affine, own: [f64; 4], turn: Affine, wrap: &Wrap, clear: Option<crate::clear::ClearColor>) -> Option<Rows> {
    // (Rounded far below what can be seen: every position differs a hair.)
    let near = |a: Affine| a.as_coeffs().map(|v| (v * 1e6).round() as i64);
    let name = format!("{key}|{:?}|{:?}|{:?}|{}|{:?}", near(to_own), own.map(|v| (v * 1e6).round() as i64), near(turn), wrap.solid, clear);
    if let Some(found) = PHOTO_ROWS.with(|r| r.borrow().get(&name).cloned()) {
        return Some(found);
    }
    let small = small(key, data)?;
    let corners = [(own[0], own[1]), (own[2], own[1]), (own[2], own[3]), (own[0], own[3])].map(|(x, y)| turn * Point::new(x, y));
    let top = corners.iter().map(|p| p.y).fold(f64::MAX, f64::min);
    let bottom = corners.iter().map(|p| p.y).fold(f64::MIN, f64::max);
    let mut rows = Rows::between(top, bottom);
    let (sw, sh) = (small.width as f64, small.height as f64);
    let limit = (wrap.solid.min(99) as u32 * 255 / 100) as u8;
    // (On the small copy: quick enough while the slider moves.)
    let background = clear.map(|c| crate::clear::solid_of(small.width, small.height, 3, &small.colors, Some(&small.solid), &c));
    for cy in 0..small.height {
        for cx in 0..small.width {
            let i = cy * small.width + cx;
            if small.solid[i] <= limit || background.as_ref().is_some_and(|b| (b[i] as u32 * small.solid[i] as u32 / 255) as u8 <= limit) {
                continue;
            }
            let a = to_own * Point::new(cx as f64 / sw, cy as f64 / sh);
            let b = to_own * Point::new((cx + 1) as f64 / sw, (cy + 1) as f64 / sh);
            let (x0, x1) = (a.x.min(b.x).max(own[0]), a.x.max(b.x).min(own[2]));
            let (y0, y1) = (a.y.min(b.y).max(own[1]), a.y.max(b.y).min(own[3]));
            if x0 >= x1 || y0 >= y1 {
                continue;
            }
            let c = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| turn * Point::new(x, y));
            let min = |f: fn(&Point) -> f64| c.iter().map(f).fold(f64::MAX, f64::min);
            let max = |f: fn(&Point) -> f64| c.iter().map(f).fold(f64::MIN, f64::max);
            rows.add(min(|p| p.y) + 1e-6, max(|p| p.y) - 1e-6, min(|p| p.x), max(|p| p.x));
        }
    }
    PHOTO_ROWS.with(|r| {
        let mut r = r.borrow_mut();
        if r.len() >= ROWS_KEPT {
            r.clear();
        }
        r.insert(name, rows.clone());
    });
    Some(rows)
}

/// An object that pushes the text of a page.
#[derive(Debug, Clone)]
pub struct Obstacle {
    /// Its place in the page's drawing order: it pushes only text below it.
    /// (Objects of the master and of the facing page: always.)
    pub order: usize,
    pub side: WrapSide,
    pub jump: bool,
    pub area: Area,
}

fn collect(doc: &Document, objects: &[Object], order: &mut usize, fixed: Option<usize>, dx: f64, out: &mut Vec<Obstacle>) {
    for o in objects {
        if o.hidden {
            // (Its contents still count, so the order stays the same.)
            crate::model::for_each_object(std::slice::from_ref(o), &mut |_| *order += 1);
            continue;
        }
        let place = fixed.unwrap_or(*order);
        *order += 1;
        if let Some(wrap) = &o.wrap {
            if let Some(area) = area(doc, o, wrap) {
                let area = if dx == 0.0 { area } else { area.moved(dx, 0.0) };
                out.push(Obstacle { order: place, side: wrap.side, jump: wrap.kind == WrapKind::Jump, area });
            }
        }
        collect(doc, o.children(), order, fixed, dx, out);
    }
}

/// The objects of a list that push text in the same list.
pub fn obstacles_in(doc: &Document, objects: &[Object]) -> Vec<Obstacle> {
    let mut out = Vec::new();
    collect(doc, objects, &mut 0, None, 0.0, &mut out);
    out
}

/// Everything that pushes text on the page at `index`: its own objects, its
/// master's, and what reaches over from the facing page.
pub fn obstacles_on(doc: &Document, index: usize) -> Vec<Obstacle> {
    let mut out = obstacles_in(doc, &doc.pages[index].objects);
    collect(doc, &doc.master_objects(index), &mut 0, Some(usize::MAX), 0.0, &mut out);
    if let Some((other, dx)) = crate::pages::partner(doc, index) {
        let mut over = Vec::new();
        collect(doc, &doc.pages[other].objects, &mut 0, Some(usize::MAX), dx.to_pt(), &mut over);
        collect(doc, &doc.master_objects(other), &mut 0, Some(usize::MAX), dx.to_pt(), &mut over);
        let width = doc.pages[index].width.to_pt();
        out.extend(over.into_iter().filter(|o| {
            let b = o.area.bounds();
            b[2] > 0.0 && b[0] < width
        }));
    }
    out
}

/// Does any object of the document push text?
pub fn any(doc: &Document) -> bool {
    let mut found = false;
    for list in doc.object_lists() {
        crate::model::for_each_object(list, &mut |o| found |= o.wrap.is_some());
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BoxShape, Color, ImageFill, Style};

    fn shape(kind: fn(BoxShape) -> ObjectKind, style: Style) -> Object {
        let mm = Length::from_mm;
        let b = BoxShape { x: mm(50.0), y: mm(50.0), width: mm(40.0), height: mm(40.0), corner: Default::default(), style, turn: Default::default() };
        Object::new(Document::sample().new_id(), kind(b))
    }

    fn mm(v: f64) -> f64 {
        Length::from_mm(v).to_pt()
    }

    #[test]
    fn the_small_copy_made_for_the_screen_is_the_same() {
        let data = photo(true);
        let (w, h, rgba) = data.rgba().unwrap();
        remember_small("made for the screen", w, h, 4, &rgba, None);
        let (a, b) = (known_small("made for the screen").unwrap(), small("made alone", &data).unwrap());
        assert!((a.width, a.height, &a.solid, &a.colors) == (b.width, b.height, &b.solid, &b.colors));
    }

    #[test]
    fn skip_white_of_older_files_becomes_the_photos_setting() {
        let mut doc = Document::new();
        let key = doc.add_image(photo(false));
        let style = Style { fill: None, stroke: None, image: Some(ImageFill { image: key, mode: ImageMode::Fill, crop: None, tile_width: None, clear: None }) };
        let mut o = shape(ObjectKind::Rect, style);
        let old = r#"{"kind":"Shape","distance":[0,0,0,0],"skip_white":true}"#;
        o.wrap = Some(serde_json::from_str(old).unwrap());
        doc.add_page(Length::from_mm(50.0), Length::from_mm(50.0));
        doc.pages[0].objects.push(o);
        take_over_white(&mut doc);
        let o = &doc.pages[0].objects[0];
        let clear = crate::model::style_of(&o.kind).unwrap().image.as_ref().unwrap().clear.unwrap();
        assert_eq!((clear.color.r, clear.near), (255, 6));
        assert!(!serde_json::to_string(&o.wrap).unwrap().contains("skip_white"));
    }

    /// Runs `f` on a thread of its own; fails when it does not end.
    fn ends(f: impl FnOnce() + Send + 'static) {
        let (done, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            f();
            let _ = done.send(());
        });
        assert!(wait.recv_timeout(std::time::Duration::from_secs(60)).is_ok(), "failed, or never ended");
    }

    #[test]
    fn any_place_and_size_has_an_outline() {
        // 26 Dec 2026: at some heights the outline was walked for ever.
        ends(|| {
            let mut seed = 7u64;
            let mut random = move |max: f64| {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                (seed >> 33) as f64 / (1u64 << 31) as f64 * max
            };
            for n in 0..20_000 {
                let (x, y) = (random(900.0) - 100.0, random(3000.0) - 300.0);
                let (w, h) = (random(400.0), if n % 50 == 0 { 0.0 } else { random(if n % 7 == 0 { 4000.0 } else { 300.0 }) });
                let mut path = BezPath::new();
                path.move_to((x, y));
                path.line_to((x + w, y + random(h)));
                path.line_to((x + random(w), y + h));
                path.close_path();
                let rows = Rows::of_paths(&[path]).unwrap();
                // It reaches from the top to the bottom, without a gap.
                let b = Area::Rows(rows.clone()).bounds();
                assert!((b[1] - y).abs() <= rows.step + 1e-6 && b[3] >= y + h - 1e-6, "{b:?} for {y} + {h}");
                assert!((b[0] - x).abs() < 1e-6 && (b[2] - x - w).abs() < 1e-6, "{b:?} for {x} + {w}");
                let filled = rows.rows.iter().filter(|r| r.is_some()).count() as f64;
                assert!(filled * rows.step >= h - rows.step, "a gap in {n}");
            }
        });
    }

    #[test]
    fn text_finds_its_way_round_anything() {
        use crate::text::{CharStyle, ParagraphStyle, Story, TextFrame, TextSizing};
        ends(|| {
            let mut seed = 11u64;
            let mut random = move |max: f64| {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                (seed >> 33) as f64 / (1u64 << 31) as f64 * max
            };
            let kinds = [WrapKind::Box, WrapKind::Shape, WrapKind::Jump];
            let sides = [WrapSide::Both, WrapSide::Left, WrapSide::Right, WrapSide::Wider];
            let len = Length::from_mm;
            for n in 0..400 {
                let mut doc = Document::new();
                doc.add_page(len(210.0), len(297.0));
                let id = doc.new_id();
                let words = "A few words, incomprehensibilities, and a line of several more of them. ".repeat(1 + random(12.0) as usize);
                let size = Length::from_pt(4.0 + random(60.0));
                let story = Story::plain(&format!("{words}\n\n{words}"), CharStyle { size, ..CharStyle::standard() }, ParagraphStyle::standard());
                let mut flow = crate::flow::TextFlow::default();
                flow.columns = 1 + random(4.0) as u32;
                let sizing = if n % 3 == 0 { TextSizing::AutoHeight } else { TextSizing::Fixed };
                let turn = crate::turn::Turn::default().with_degrees(if n % 4 == 0 { random(360.0) } else { 0.0 });
                let frame = TextFrame { x: len(random(150.0)), y: len(random(200.0)), width: len(1.0 + random(180.0)), height: len(1.0 + random(200.0)), sizing, valign: Default::default(), trim: Default::default(), story, flow, turn };
                doc.pages[0].objects.push(Object::new(id, ObjectKind::Text(frame)));
                for _ in 0..3 {
                    let id = doc.new_id();
                    let style = Style { fill: Some(crate::model::Color { r: 0, g: 0, b: 0 }), stroke: None, image: None };
                    let turn = crate::turn::Turn::default().with_degrees(random(360.0));
                    let b = crate::model::BoxShape { x: len(random(200.0) - 20.0), y: len(random(280.0) - 20.0), width: len(random(150.0)), height: len(random(150.0)), corner: Default::default(), style, turn };
                    let mut o = Object::new(id, if random(2.0) < 1.0 { ObjectKind::Rect(b) } else { ObjectKind::Ellipse(b) });
                    let mut wrap = Wrap::new(kinds[random(3.0) as usize]);
                    wrap.side = sides[random(4.0) as usize];
                    wrap.distance = [len(random(20.0)); 4];
                    o.wrap = Some(wrap);
                    doc.pages[0].objects.push(o);
                }
                crate::layout::relayout(&mut doc);
                // Nothing of the text is lost.
                let t = crate::flow::text_frame(&doc, id).unwrap();
                if let Some(p) = t.flow.placed() {
                    assert_eq!(p.shown, 0..t.story.text.len(), "case {n}");
                }
            }
        });
    }

    #[test]
    fn a_box_keeps_its_distance_on_every_side() {
        let doc = Document::new();
        let o = shape(ObjectKind::Rect, Style::fill(Color { r: 0, g: 0, b: 0 }));
        let mut wrap = Wrap::new(WrapKind::Box);
        wrap.distance = [1.0, 2.0, 3.0, 4.0].map(Length::from_mm);
        let b = area(&doc, &o, &wrap).unwrap().bounds();
        for (a, b) in b.iter().zip([mm(46.0), mm(49.0), mm(92.0), mm(93.0)]) {
            assert!((a - b).abs() < 1e-6, "{a} {b}");
        }
    }

    #[test]
    fn a_circle_takes_less_room_at_its_top_than_in_its_middle() {
        let doc = Document::new();
        let o = shape(ObjectKind::Ellipse, Style::fill(Color { r: 0, g: 0, b: 0 }));
        let mut wrap = Wrap::new(WrapKind::Shape);
        wrap.distance = [Length::from_mm(0.0); 4];
        let a = area(&doc, &o, &wrap).unwrap();
        let (l, r) = a.across(mm(69.0), mm(71.0)).unwrap();
        assert!((l - mm(50.0)).abs() < 0.1 && (r - mm(90.0)).abs() < 0.1, "{l} {r}");
        let (l, r) = a.across(mm(50.0), mm(52.0)).unwrap();
        // Half the chord 2 mm below the top of a circle of 20 mm: 8.72 mm.
        assert!((r - l - 2.0 * mm(8.718)).abs() < 2.0, "{}", r - l);
        assert!(a.across(mm(40.0), mm(49.0)).is_none());
        // With a distance, a line just above the circle is pushed too, by
        // less than the distance.
        wrap.distance = [Length::from_mm(5.0); 4];
        let a = area(&doc, &o, &wrap).unwrap();
        let (l, r) = a.across(mm(44.0), mm(46.0)).unwrap();
        assert!(r - l > mm(4.0) && r - l < mm(30.0), "{}", r - l);
        assert!(a.across(mm(40.0), mm(44.5)).is_none());
    }

    /// 40 x 40 pixels: a dark square in the middle half, the rest
    /// see-through or white.
    fn photo(see_through: bool) -> crate::image::ImageData {
        let mut img = image::RgbaImage::from_pixel(40, 40, image::Rgba([255, 255, 255, if see_through { 0 } else { 255 }]));
        for y in 10..30 {
            for x in 10..30 {
                img.put_pixel(x, y, image::Rgba([20, 20, 20, 255]));
            }
        }
        let mut bytes = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).unwrap();
        crate::image::import(&bytes).unwrap().data
    }

    #[test]
    fn a_photo_pushes_text_only_where_it_can_be_seen() {
        for (see_through, clear, seen) in [(true, false, true), (false, true, true), (false, false, false)] {
            let mut doc = Document::new();
            let key = doc.add_image(photo(see_through));
            let clear_color = clear.then_some(crate::clear::ClearColor { color: crate::model::Color { r: 255, g: 255, b: 255 }, near: 10, everywhere: false });
            let style = Style { fill: None, stroke: None, image: Some(ImageFill { image: key, mode: ImageMode::Fill, crop: None, tile_width: None, clear: clear_color }) };
            let mut o = shape(ObjectKind::Rect, style);
            let mut wrap = Wrap::new(WrapKind::Shape);
            wrap.distance = [Length::from_mm(0.0); 4];
            let b = area(&doc, &o, &wrap).unwrap().bounds();
            let want = if seen { [60.0, 60.0, 80.0, 80.0] } else { [50.0, 50.0, 90.0, 90.0] };
            for (a, w) in b.iter().zip(want) {
                assert!((a - mm(w)).abs() < 1.1, "{see_through} {clear}: {b:?}");
            }
            // Turned by 45 degrees: the square stands on its corner.
            if seen {
                *crate::turn::turn_mut(&mut o.kind).unwrap() = crate::turn::Turn::default().with_degrees(45.0);
                let b = area(&doc, &o, &wrap).unwrap().bounds();
                assert!((b[2] - b[0] - mm(28.28)).abs() < 2.5, "{b:?}");
            }
        }
    }
}
