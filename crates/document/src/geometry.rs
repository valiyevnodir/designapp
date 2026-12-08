//! The outlines of shapes, built in one place for every output (PDF and screen),
//! so they cannot drift apart. Points are in model coordinates (top-left origin).

use crate::model::{BoxShape, Join, Point, Segment};
use crate::units::Length;

/// How far the Bézier control points sit from an ellipse's axis ends, as a share of
/// the radius. The standard value: four curves then match a true ellipse within 0.03 %.
const ELLIPSE_KAPPA: f64 = 0.552_284_749_8;

/// The ellipse inside a box as four Bézier curves, starting at the right end and
/// going round. Control points are rounded to whole length units, like stored values.
pub fn ellipse_segments(e: &BoxShape) -> [Segment; 6] {
    let (x, y, w, h) = (e.x.units(), e.y.units(), e.width.units(), e.height.units());
    let (cx, cy) = (x + w / 2, y + h / 2);
    let (left, right, top, bottom) = (x, x + w, y, y + h);
    let kx = ((w as f64 / 2.0) * ELLIPSE_KAPPA).round() as i64;
    let ky = ((h as f64 / 2.0) * ELLIPSE_KAPPA).round() as i64;
    let p = |px: i64, py: i64| Point {
        x: Length::from_units(px),
        y: Length::from_units(py),
    };
    let curve = |c1, c2, to| Segment::Curve { c1, c2, to };
    [
        Segment::Move { to: p(right, cy) },
        curve(p(right, cy + ky), p(cx + kx, bottom), p(cx, bottom)),
        curve(p(cx - kx, bottom), p(left, cy + ky), p(left, cy)),
        curve(p(left, cy - ky), p(cx - kx, top), p(cx, top)),
        curve(p(cx + kx, top), p(right, cy - ky), p(right, cy)),
        Segment::Close,
    ]
}

/// A rectangle as a closed path, clockwise from the top-left. Rounded corners
/// are quarter circles (each one Bézier curve, the same 0.03 % match as the
/// ellipse); cut corners are straight. The corner size is limited to half
/// the shorter side.
pub fn rect_segments(r: &BoxShape) -> Vec<Segment> {
    let (left, top) = (r.x, r.y);
    let (right, bottom) = (r.x + r.width, r.y + r.height);
    let p = |x: Length, y: Length| Point { x, y };
    if r.corner.is_sharp() {
        return vec![
            Segment::Move { to: p(left, top) },
            Segment::Line { to: p(right, top) },
            Segment::Line { to: p(right, bottom) },
            Segment::Line { to: p(left, bottom) },
            Segment::Close,
        ];
    }
    let limit = r.width.units().min(r.height.units()) / 2;
    let c = Length::from_units(r.corner.size.units().clamp(0, limit));
    let round = r.corner.kind == Join::Round;
    let k = Length::from_units((c.units() as f64 * ELLIPSE_KAPPA).round() as i64);
    // Each corner: from the point on one edge to the point on the next edge.
    // (start, end, first control point, second control point)
    let corners = [
        (p(right - c, top), p(right, top + c), p(right - c + k, top), p(right, top + c - k)),
        (p(right, bottom - c), p(right - c, bottom), p(right, bottom - c + k), p(right - c + k, bottom)),
        (p(left + c, bottom), p(left, bottom - c), p(left + c - k, bottom), p(left, bottom - c + k)),
        (p(left, top + c), p(left + c, top), p(left, top + c - k), p(left + c - k, top)),
    ];
    let mut out = vec![Segment::Move { to: p(left + c, top) }];
    for (start, end, c1, c2) in corners {
        out.push(Segment::Line { to: start });
        out.push(if round {
            Segment::Curve { c1, c2, to: end }
        } else {
            Segment::Line { to: end }
        });
    }
    out.push(Segment::Close);
    out
}

/// PDF's default limit for sharp corners (as drawn on screen and in the PDF).
pub const PDF_MITER_LIMIT: f64 = 10.0;

/// An outline as kurbo draws it (screen, measuring, hit-testing), with
/// lengths multiplied by `scale` (`scale` = window pixels per point for the
/// screen; length units per point for measuring): width (twice for Inside /
/// Outside), corners, ends and dashes, exactly like the PDF.
pub fn kurbo_stroke(stroke: &crate::model::Stroke, segments: &[Segment], scale: f64) -> kurbo::Stroke {
    use crate::model::Cap;
    let join = match stroke.join {
        Join::Sharp => kurbo::Join::Miter,
        Join::Round => kurbo::Join::Round,
        Join::Cut => kurbo::Join::Bevel,
    };
    let cap = match stroke.drawn_cap() {
        Cap::Flat => kurbo::Cap::Butt,
        Cap::Round => kurbo::Cap::Round,
        Cap::Square => kurbo::Cap::Square,
    };
    let style = kurbo::Stroke::new(stroke.drawn_width(segments).to_pt() * scale)
        .with_join(join)
        .with_miter_limit(PDF_MITER_LIMIT)
        .with_caps(cap);
    let mut pattern = stroke.dash_pattern();
    // kurbo leaves out dashes of no length (PDF draws them as dots): give
    // them a tiny length, taken from the gap after them (same rhythm).
    let tiny = stroke.width.to_pt() * 0.001;
    for i in (0..pattern.len()).step_by(2) {
        if pattern[i] < tiny {
            let take = tiny - pattern[i];
            pattern[i] = tiny;
            if let Some(gap) = pattern.get_mut(i + 1) {
                *gap = (*gap - take).max(0.0);
            }
        }
    }
    if pattern.is_empty() || stroke.fits_dashes() {
        style
    } else {
        style.with_dashes(0.0, pattern.into_iter().map(|d| d * scale))
    }
}

// The direction at a side's start and end (skipping control points
// that sit on the end points).
fn ends_of(s: &kurbo::PathSeg) -> (kurbo::Vec2, kurbo::Vec2) {
    use kurbo::{PathSeg, Vec2};
    let pick = |c: [Vec2; 3]| c.into_iter().find(|v| v.hypot() > 1e-12).unwrap_or_default();
    match *s {
        PathSeg::Line(l) => (l.p1 - l.p0, l.p1 - l.p0),
        PathSeg::Quad(q) => (pick([q.p1 - q.p0, q.p2 - q.p0, q.p2 - q.p0]), pick([q.p2 - q.p1, q.p2 - q.p0, q.p2 - q.p0])),
        PathSeg::Cubic(c) => (pick([c.p1 - c.p0, c.p2 - c.p0, c.p3 - c.p0]), pick([c.p3 - c.p2, c.p3 - c.p1, c.p3 - c.p0])),
    }
}

/// Outlines on chosen sides (Step 17b, owner's answers 8 Dec): how far a
/// side's outline reaches outside and inside the shape's edge.
fn side_reach(width: f64, place: crate::model::StrokePlace) -> (f64, f64) {
    use crate::model::StrokePlace;
    match place {
        StrokePlace::Centre => (width / 2.0, width / 2.0),
        StrokePlace::Inside => (0.0, width),
        StrokePlace::Outside => (width, 0.0),
    }
}

/// The solid outline of a box with square corners on chosen sides, as one
/// area to fill (widths in the drawing's units, top, right, bottom, left;
/// None = off). Each side is a band; it runs to the far edge of a corner
/// whose other side is on too (a clean square corner), and ends flat at
/// the shape's edge where the other side is off.
pub fn side_bands(b: kurbo::Rect, widths: [Option<f64>; 4], place: crate::model::StrokePlace) -> kurbo::BezPath {
    use kurbo::{Rect, Shape};
    let reach = |i: usize| widths[i].map(|w| side_reach(w, place));
    let out = |i: usize| reach(i).map_or(0.0, |r| r.0);
    let mut path = kurbo::BezPath::new();
    for i in 0..4 {
        let Some((o, n)) = reach(i) else { continue };
        let band = match i {
            0 => Rect::new(b.x0 - out(3), b.y0 - o, b.x1 + out(1), b.y0 + n),
            1 => Rect::new(b.x1 - n, b.y0 - out(0), b.x1 + o, b.y1 + out(2)),
            2 => Rect::new(b.x0 - out(3), b.y1 - n, b.x1 + out(1), b.y1 + o),
            _ => Rect::new(b.x0 - o, b.y0 - out(0), b.x0 + n, b.y1 + out(2)),
        };
        if band.width() > 0.0 && band.height() > 0.0 {
            path.extend(band.to_path(0.1));
        }
    }
    path
}

/// The middle lines of a box's sides that are on (for dashed outlines on
/// chosen sides with square corners), each with its width: a side's line
/// runs as far as its solid band would.
pub fn side_lines(b: kurbo::Rect, widths: [Option<f64>; 4], place: crate::model::StrokePlace) -> Vec<(kurbo::BezPath, f64)> {
    let reach = |i: usize| widths[i].map(|w| side_reach(w, place));
    let out = |i: usize| reach(i).map_or(0.0, |r| r.0);
    let mut lines = Vec::new();
    for (i, width) in widths.iter().enumerate() {
        let (Some(w), Some((o, n))) = (*width, reach(i)) else { continue };
        // The band's middle, measured inward from the edge.
        let m = (n - o) / 2.0;
        let (a, z) = match i {
            0 => ((b.x0 - out(3), b.y0 + m), (b.x1 + out(1), b.y0 + m)),
            1 => ((b.x1 - m, b.y0 - out(0)), (b.x1 - m, b.y1 + out(2))),
            2 => ((b.x1 + out(1), b.y1 - m), (b.x0 - out(3), b.y1 - m)),
            _ => ((b.x0 + m, b.y1 + out(2)), (b.x0 + m, b.y0 - out(0))),
        };
        let mut line = kurbo::BezPath::new();
        line.move_to(a);
        line.line_to(z);
        lines.push((line, w));
    }
    lines
}

/// The part of the page belonging to one side of a box (0 top, 1 right,
/// 2 bottom, 3 left), split like a picture frame's mitred corners: from
/// each corner a 45° line runs inward (until the box's middle line), so a
/// rounded or cut corner is shared by its two sides at its middle.
pub fn side_wedge(b: kurbo::Rect, side: usize) -> kurbo::BezPath {
    use kurbo::Point;
    let t = b.width().min(b.height()) / 2.0;
    const FAR: f64 = 1e6;
    // Corners (top-left, top-right, bottom-right, bottom-left), the point
    // each one's 45° line reaches inside, and the way out of the box.
    let corners = [Point::new(b.x0, b.y0), Point::new(b.x1, b.y0), Point::new(b.x1, b.y1), Point::new(b.x0, b.y1)];
    let inward = [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)];
    let inner = |c: usize| corners[c] + kurbo::Vec2::new(inward[c].0, inward[c].1) * t;
    let outer = |c: usize| corners[c] - kurbo::Vec2::new(inward[c].0, inward[c].1) * FAR;
    let (a, z) = (side % 4, (side + 1) % 4);
    let mut path = kurbo::BezPath::new();
    path.move_to(outer(a));
    path.line_to(outer(z));
    path.line_to(corners[z]);
    path.line_to(inner(z));
    path.line_to(inner(a));
    path.line_to(corners[a]);
    path.close_path();
    path
}

/// The fitted dashes of one side of a box with rounded or cut corners
/// (outlines on chosen sides): the outline's dashes at that side's own
/// stroke (`one`, its width; lying inside / outside = along the edge moved
/// by half the width), keeping only the WHOLE dashes whose middle lies in
/// the side's wedge, so no dash is cut at the corner line. None when the
/// dashes keep their exact lengths (those are cut to the wedge instead).
pub fn side_dash_pieces(one: &crate::model::Stroke, path: &kurbo::BezPath, place: crate::model::StrokePlace, scale: f64, b: kurbo::Rect, side: usize) -> Option<kurbo::BezPath> {
    use crate::model::StrokePlace;
    use kurbo::{PathEl, Shape};
    if !one.fits_dashes() {
        return None;
    }
    let half = one.width.to_pt() * scale / 2.0;
    let along = match place {
        StrokePlace::Centre => path.clone(),
        StrokePlace::Inside => offset_closed(path, -half, one.join),
        StrokePlace::Outside => offset_closed(path, half, one.join),
    };
    let pieces = dash_pieces(one, &along, scale)?;
    let wedge = side_wedge(b, side);
    let mut kept = kurbo::BezPath::new();
    let mut piece: Vec<PathEl> = Vec::new();
    let flush = |piece: &mut Vec<PathEl>, kept: &mut kurbo::BezPath| {
        if piece.is_empty() {
            return;
        }
        let path = kurbo::BezPath::from_vec(std::mem::take(piece));
        // The dash's middle, nudged a hair toward the box's middle: a dot
        // lying exactly on the box's edge would sit level with the wedge's
        // corner points, where the inside test is unreliable.
        let mid = path.bounding_box().center();
        let toward = b.center() - mid;
        let nudge = (b.width() + b.height()) * 1e-4;
        let mid = if toward.hypot() > nudge { mid + toward.normalize() * nudge } else { mid };
        if wedge.winding(mid) != 0 {
            kept.extend(path);
        }
    };
    for el in pieces.elements() {
        if matches!(el, PathEl::MoveTo(_)) {
            flush(&mut piece, &mut kept);
        }
        piece.push(*el);
    }
    flush(&mut piece, &mut kept);
    Some(kept)
}

/// The dashes of an outline drawn along `path` (in the path's own units,
/// `scale` per point) as separate pieces, when they are fitted to the
/// corners; None when the outline is solid or keeps its exact dashes.
pub fn dash_pieces(stroke: &crate::model::Stroke, path: &kurbo::BezPath, scale: f64) -> Option<kurbo::BezPath> {
    if !stroke.fits_dashes() {
        return None;
    }
    let pattern: Vec<f64> = stroke.dash_pattern().iter().map(|v| v * scale).collect();
    Some(fitted_dashes(path, &pattern, stroke.width.to_pt() * scale * 0.001))
}

/// Dashes fitted to the corners (Step 17b, owner's answers 8 Dec): the
/// outline is cut at its corners (sharp turns, and the middle of each
/// rounded corner between two straight sides); each side holds a whole
/// number of dash patterns, all lengths on it stretched or squeezed by the
/// same small factor, so a dash is centred on every corner (it bends round
/// it), and an open line starts and ends with a full dash. A shape without
/// corners (an ellipse) holds a whole number of patterns all round. A side
/// too short for one pattern is drawn whole. The result is the dashes as
/// separate open pieces, to be stroked solid with the outline's ends and
/// corners. `pattern` is in the path's own units (on, off, on, off ...);
/// dashes of no length (dots) become pieces `tiny` long, so their ends show.
pub fn fitted_dashes(path: &kurbo::BezPath, pattern: &[f64], tiny: f64) -> kurbo::BezPath {
    use kurbo::{BezPath, ParamCurve, ParamCurveArclen, PathEl, PathSeg, Point};
    let mut pattern: Vec<f64> = pattern.iter().map(|v| v.max(0.0)).collect();
    if pattern.len() % 2 == 1 {
        pattern.extend(pattern.clone());
    }
    let period: f64 = pattern.iter().sum();
    if pattern.is_empty() || period <= 0.0 {
        return path.clone();
    }
    let acc = (period * 1e-6).max(1e-9);
    let eps = (period * 1e-6).max(1e-9);
    // The path's own pieces (each start to end, closed or open).
    let mut subpaths: Vec<(Vec<PathSeg>, bool)> = Vec::new();
    let (mut start, mut last) = (Point::ZERO, Point::ZERO);
    let add = |subpaths: &mut Vec<(Vec<PathSeg>, bool)>, seg: PathSeg| {
        if seg.arclen(acc) > eps {
            if subpaths.is_empty() {
                subpaths.push((Vec::new(), false));
            }
            if let Some(sp) = subpaths.last_mut() {
                sp.0.push(seg);
            }
        }
    };
    for el in path.elements() {
        match *el {
            PathEl::MoveTo(p) => {
                subpaths.push((Vec::new(), false));
                start = p;
                last = p;
            }
            PathEl::LineTo(p) => {
                add(&mut subpaths, PathSeg::Line(kurbo::Line::new(last, p)));
                last = p;
            }
            PathEl::QuadTo(a, p) => {
                add(&mut subpaths, PathSeg::Quad(kurbo::QuadBez::new(last, a, p)));
                last = p;
            }
            PathEl::CurveTo(a, b, p) => {
                add(&mut subpaths, PathSeg::Cubic(kurbo::CubicBez::new(last, a, b, p)));
                last = p;
            }
            PathEl::ClosePath => {
                add(&mut subpaths, PathSeg::Line(kurbo::Line::new(last, start)));
                if let Some(sp) = subpaths.last_mut() {
                    sp.1 = true;
                }
                last = start;
            }
        }
    }
    let mut out = BezPath::new();
    for (segs, closed) in subpaths {
        if segs.is_empty() {
            continue;
        }
        let n = segs.len();
        let lens: Vec<f64> = segs.iter().map(|s| s.arclen(acc)).collect();
        let mut cum = vec![0.0];
        for l in &lens {
            cum.push(cum.last().copied().unwrap_or(0.0) + l);
        }
        let total = cum[n];
        // Joins: is the turn from segment i to the next one sharp?
        let sharp = |i: usize| -> bool {
            let (_, a) = ends_of(&segs[i]);
            let (b, _) = ends_of(&segs[(i + 1) % n]);
            let angle = a.cross(b).atan2(a.dot(b)).abs();
            angle > 1f64.to_radians()
        };
        let joins = if closed { n } else { n.saturating_sub(1) };
        let mut corners: Vec<f64> = (0..joins).filter(|&i| sharp(i)).map(|i| if i + 1 == n { 0.0 } else { cum[i + 1] }).collect();
        // Rounded corners: a run of curves joined smoothly to straight sides
        // at both ends has its corner in its middle.
        let is_line = |i: usize| matches!(segs[i], PathSeg::Line(_));
        for i in 0..n {
            let prev = if i == 0 {
                if !closed {
                    continue;
                }
                n - 1
            } else {
                i - 1
            };
            if is_line(i) || !is_line(prev) || sharp(prev) {
                continue;
            }
            let mut j = i;
            let mut len = lens[i];
            let mut ends_well = false;
            for _ in 0..n {
                let next = (j + 1) % n;
                if !closed && j + 1 == n {
                    break;
                }
                if sharp(j) {
                    break;
                }
                if is_line(next) {
                    ends_well = true;
                    break;
                }
                j = next;
                len += lens[j];
            }
            if ends_well {
                corners.push((cum[i] + len / 2.0) % total);
            }
        }
        corners.sort_by(f64::total_cmp);
        corners.dedup_by(|a, b| (*a - *b).abs() < eps);
        // Sides: (from, to, starts at a corner, ends at a corner).
        let mut sides: Vec<(f64, f64, bool, bool)> = Vec::new();
        if closed {
            if corners.is_empty() {
                sides.push((0.0, total, true, true));
            } else {
                for k in 0..corners.len() {
                    let to = if k + 1 < corners.len() { corners[k + 1] } else { corners[0] + total };
                    sides.push((corners[k], to, true, true));
                }
            }
        } else {
            let mut stops = vec![0.0];
            stops.extend(corners.iter().copied().filter(|c| *c > eps && *c < total - eps));
            stops.push(total);
            for k in 0..stops.len() - 1 {
                sides.push((stops[k], stops[k + 1], k > 0, k + 2 < stops.len()));
            }
        }
        // The dashes along each side, as (from, to) along the outline.
        let d0 = pattern[0];
        let mut dashes: Vec<(f64, f64)> = Vec::new();
        for &(from, to, corner_a, corner_b) in &sides {
            let length = to - from;
            let a = if corner_a { d0 / 2.0 } else { d0 };
            let b = if corner_b { d0 / 2.0 } else { d0 };
            let base = a + b - d0;
            let least = if base <= eps { 1.0 } else { 0.0 };
            let count = ((length - base) / period).round();
            if count < least {
                dashes.push((from, to));
                continue;
            }
            let nominal = base + count * period;
            let scale = length / nominal;
            let phase = if corner_a { d0 / 2.0 } else { 0.0 };
            let mut offset = -phase;
            'side: loop {
                for (j, v) in pattern.iter().enumerate() {
                    if offset > nominal + eps {
                        break 'side;
                    }
                    if j % 2 == 0 {
                        let (s, e) = (offset.max(0.0), (offset + v).min(nominal));
                        if e > s - eps && offset + v >= -eps {
                            dashes.push((from + s * scale, from + e.max(s) * scale));
                        }
                    }
                    offset += v;
                }
            }
        }
        // Join dashes that meet at a corner into one piece (it bends round
        // the corner); drop dots counted twice.
        dashes.sort_by(|p, q| p.0.total_cmp(&q.0));
        let mut merged: Vec<(f64, f64)> = Vec::new();
        for (s, e) in dashes {
            if let Some(lastd) = merged.last_mut() {
                if s <= lastd.1 + eps {
                    let dot = e - s < eps;
                    let last_dot = lastd.1 - lastd.0 < eps;
                    if dot || last_dot {
                        if !dot {
                            *lastd = (s, e);
                        }
                        continue;
                    }
                    lastd.1 = lastd.1.max(e);
                    continue;
                }
            }
            merged.push((s, e));
        }
        if closed && merged.len() > 1 {
            let first = merged[0];
            let lastd = merged[merged.len() - 1];
            if lastd.1 >= first.0 + total - eps {
                let dot = |d: (f64, f64)| d.1 - d.0 < eps;
                merged.pop();
                if dot(first) && !dot(lastd) {
                    merged[0] = lastd;
                } else if !dot(first) && !dot(lastd) {
                    merged[0] = (lastd.0, first.1 + total);
                }
            }
        }
        if closed && merged.len() == 1 && merged[0].1 - merged[0].0 >= total - eps {
            // Nothing but solid sides: the outline as it is.
            out.move_to(segs[0].start());
            for seg in &segs {
                push_seg(&mut out, seg);
            }
            out.close_path();
            continue;
        }
        // Cut the pieces out of the outline (closed outlines go round twice
        // so a piece may run over the start).
        let laps = if closed { 2 } else { 1 };
        for (s, e) in merged {
            let (mut s, mut e) = (s, e);
            if e - s < tiny {
                e = s + tiny;
                if !closed && e > total {
                    e = total;
                    s = (total - tiny).max(0.0);
                }
            }
            let mut first = true;
            for lap in 0..laps {
                for i in 0..n {
                    let (c0, c1) = (cum[i] + lap as f64 * total, cum[i + 1] + lap as f64 * total);
                    let (a, b) = (s.max(c0), e.min(c1));
                    if b - a <= 0.0 {
                        continue;
                    }
                    let seg = segs[i];
                    let t0 = if a - c0 <= eps { 0.0 } else { seg.inv_arclen(a - c0, acc) };
                    let t1 = if c1 - b <= eps { 1.0 } else { seg.inv_arclen(b - c0, acc) };
                    let piece = seg.subsegment(t0..t1);
                    if first {
                        out.move_to(piece.start());
                        first = false;
                    }
                    push_seg(&mut out, &piece);
                }
            }
        }
    }
    out
}

/// A line with arrowheads (Step 17c): the line shortened under the heads,
/// and each head as a filled shape, in the path's own units.
#[derive(Debug, Clone)]
pub struct Arrows {
    /// The line itself, stopping under the heads (empty when the heads
    /// cover all of it). Stroked as usual (dashes stop before the heads).
    pub line: kurbo::BezPath,
    /// Each head as a shape to fill in the line's color (filled one by one,
    /// so two overlapping heads never cancel out).
    pub heads: Vec<kurbo::BezPath>,
}

/// How long a head is at 100%, in line widths.
pub const ARROW_LENGTH: f64 = 4.0;
/// Half the width of an arrow, triangle, open arrow or bar, as a part of its length.
const ARROW_HALF_WIDTH: f64 = 0.45;
/// A circle's or square's size, as a part of the head's length.
const ARROW_ROUND: f64 = 0.75;
/// Where an arrow's notch lies, as a part of its length.
const ARROW_NOTCH: f64 = 0.75;

/// The arrowheads of an open line drawn along `path` (in the path's own
/// units, `scale` per point): every head's tip lands exactly on the line's
/// end point, pointing outward along the line there, and the line stops
/// under the head so its end (and its round or square cap) stays hidden.
/// None when there are no arrowheads or the path is closed.
pub fn arrows(stroke: &crate::model::Stroke, path: &kurbo::BezPath, scale: f64) -> Option<Arrows> {
    use kurbo::{ParamCurve, PathEl, PathSeg};
    if !stroke.has_arrows() || path.elements().iter().any(|e| matches!(e, PathEl::ClosePath)) {
        return None;
    }
    let segs: Vec<PathSeg> = path.segments().collect();
    let (first, last) = (*segs.first()?, *segs.last()?);
    let w = stroke.width.to_pt() * scale;
    let cap = if stroke.drawn_cap() == crate::model::Cap::Flat { 0.0 } else { w / 2.0 };
    let mut heads = Vec::new();
    let mut trim = [0.0, 0.0];
    let ends = [
        (stroke.start_arrow, first.start(), -ends_of(&first).0),
        (stroke.end_arrow, last.end(), ends_of(&last).1),
    ];
    for (i, (arrow, tip, dir)) in ends.into_iter().enumerate() {
        let Some(arrow) = arrow else { continue };
        if dir.hypot() < 1e-12 || w <= 0.0 {
            continue;
        }
        let (shape, back) = arrow_head(arrow, tip, dir.normalize(), w, cap, stroke.join);
        heads.push(shape);
        trim[i] = back;
    }
    Some(Arrows { line: trimmed(&segs, trim[0], trim[1], (w * 1e-4).max(1e-9)), heads })
}

/// One head with its tip at `tip` pointing along `dir` (unit length), for
/// a line `w` wide whose cap reaches `cap` beyond its end; also how far
/// back from the tip the line must stop to stay hidden under it.
fn arrow_head(arrow: crate::model::Arrowhead, tip: kurbo::Point, dir: kurbo::Vec2, w: f64, cap: f64, join: Join) -> (kurbo::BezPath, f64) {
    use crate::model::Head;
    use kurbo::{BezPath, Shape};
    let n = kurbo::Vec2::new(-dir.y, dir.x);
    let at = |x: f64, y: f64| tip + dir * x + n * y;
    let polygon = |points: &[(f64, f64)]| {
        let mut p = BezPath::new();
        for (i, &(x, y)) in points.iter().enumerate() {
            if i == 0 { p.move_to(at(x, y)) } else { p.line_to(at(x, y)) }
        }
        p.close_path();
        p
    };
    let len = ARROW_LENGTH * w * f64::from(arrow.size) / 100.0;
    let half = ARROW_HALF_WIDTH * len;
    // Where the line (with its cap) is narrower than the head's sides.
    let covered = len * w / (2.0 * half) + cap;
    match arrow.head {
        Head::Arrow => (
            polygon(&[(0.0, 0.0), (-len, half), (-ARROW_NOTCH * len, 0.0), (-len, -half)]),
            covered.min(ARROW_NOTCH * len),
        ),
        Head::Triangle => (polygon(&[(0.0, 0.0), (-len, half), (-len, -half)]), covered.min(len)),
        Head::OpenArrow => {
            // Two strokes of the line's width; the joined point is moved back
            // so the outer corner lands on the end point.
            let angle = (half / len).atan();
            let (corner, style_join) = match join {
                Join::Round => (w / 2.0, kurbo::Join::Round),
                Join::Cut => (w / 2.0 * angle.sin(), kurbo::Join::Bevel),
                Join::Sharp => (w / 2.0 / angle.sin(), kurbo::Join::Miter),
            };
            let mut arms = BezPath::new();
            arms.move_to(at(-corner - len, half));
            arms.line_to(at(-corner, 0.0));
            arms.line_to(at(-corner - len, -half));
            let style = kurbo::Stroke::new(w).with_join(style_join).with_miter_limit(1e3).with_caps(kurbo::Cap::Butt);
            (kurbo::stroke(arms, &style, &kurbo::StrokeOpts::default(), w * 1e-4), corner + cap)
        }
        Head::Circle => {
            let r = ARROW_ROUND * len / 2.0;
            (kurbo::Circle::new(at(-r, 0.0), r).to_path(r * 1e-5), r)
        }
        Head::Square => {
            let s = ARROW_ROUND * len;
            (polygon(&[(0.0, s / 2.0), (-s, s / 2.0), (-s, -s / 2.0), (0.0, -s / 2.0)]), s / 2.0)
        }
        Head::Bar => (polygon(&[(0.0, half), (-w, half), (-w, -half), (0.0, -half)]), w / 2.0 + cap),
    }
}

/// The path without `from_start` at its start and `from_end` at its end
/// (measured along it).
fn trimmed(segs: &[kurbo::PathSeg], from_start: f64, from_end: f64, accuracy: f64) -> kurbo::BezPath {
    use kurbo::{ParamCurve, ParamCurveArclen};
    let lengths: Vec<f64> = segs.iter().map(|s| s.arclen(accuracy)).collect();
    let total: f64 = lengths.iter().sum();
    let mut out = kurbo::BezPath::new();
    let (a, b) = (from_start, total - from_end);
    if b - a <= accuracy {
        return out;
    }
    let mut s0 = 0.0;
    for (seg, &l) in segs.iter().zip(&lengths) {
        let (lo, hi) = (a.max(s0), b.min(s0 + l));
        if hi > lo {
            let t = |d: f64| if d <= 0.0 { 0.0 } else if d >= l { 1.0 } else { seg.inv_arclen(d, accuracy) };
            let piece = seg.subsegment(t(lo - s0)..t(hi - s0));
            if out.elements().is_empty() {
                out.move_to(piece.start());
            }
            push_seg(&mut out, &piece);
        }
        s0 += l;
    }
    out
}

fn push_seg(out: &mut kurbo::BezPath, seg: &kurbo::PathSeg) {
    match *seg {
        kurbo::PathSeg::Line(l) => out.line_to(l.p1),
        kurbo::PathSeg::Quad(q) => out.quad_to(q.p1, q.p2),
        kurbo::PathSeg::Cubic(c) => out.curve_to(c.p1, c.p2, c.p3),
    }
}

/// A closed outline moved outward (`outward` > 0) or inward by a distance,
/// each side moved parallel; at corners the moved sides meet with the
/// outline's corner style (Step 17b: dashes and round or square ends on an
/// outline lying inside or outside are drawn centred on this path). Only
/// corners between straight sides are worked out exactly (rectangles,
/// cut corners, polygons); smooth joins (ellipses, round corners) need none.
pub fn offset_closed(path: &kurbo::BezPath, outward: f64, join: Join) -> kurbo::BezPath {
    use kurbo::{BezPath, ParamCurve, ParamCurveArea, ParamCurveDeriv, PathSeg, Point, Vec2};
    let mut result = BezPath::new();
    // One closed piece at a time.
    let mut pieces: Vec<Vec<PathSeg>> = Vec::new();
    for seg in path.segments() {
        let new_piece = match pieces.last().and_then(|p| p.last()) {
            Some(last) => (last.end() - seg.start()).hypot() > 1e-9,
            None => true,
        };
        if new_piece {
            pieces.push(Vec::new());
        }
        if let Some(p) = pieces.last_mut() {
            p.push(seg);
        }
    }
    for segs in pieces {
        // Which sign moves outward: the one that makes the area bigger.
        let area: f64 = segs.iter().map(|s| s.signed_area()).sum();
        let d = if area >= 0.0 { -outward } else { outward };
        let normal = |t: Vec2| {
            let t = t.normalize();
            Vec2::new(-t.y, t.x)
        };
        // Each side moved: lines exactly, curves fitted by kurbo.
        let mut moved: Vec<Vec<PathSeg>> = Vec::new();
        let mut tangents: Vec<(Vec2, Vec2)> = Vec::new();
        for s in &segs {
            let (t0, t1) = ends_of(s);
            if t0.hypot() < 1e-12 || t1.hypot() < 1e-12 {
                continue;
            }
            tangents.push((t0.normalize(), t1.normalize()));
            match *s {
                PathSeg::Line(l) => {
                    let n = normal(l.p1 - l.p0) * d;
                    moved.push(vec![PathSeg::Line(kurbo::Line::new(l.p0 + n, l.p1 + n))]);
                }
                other => {
                    let c = match other {
                        PathSeg::Quad(q) => q.raise(),
                        PathSeg::Cubic(c) => c,
                        PathSeg::Line(_) => unreachable!(),
                    };
                    let mut out = BezPath::new();
                    kurbo::offset::offset_cubic(c, d, 1e-5, &mut out);
                    let parts: Vec<PathSeg> = out.segments().collect();
                    if parts.is_empty() {
                        // Too short to move: as a line between the moved ends.
                        let a = c.p0 + normal(c.deriv().eval(0.0).to_vec2()) * d;
                        let b = c.p3 + normal(c.deriv().eval(1.0).to_vec2()) * d;
                        moved.push(vec![PathSeg::Line(kurbo::Line::new(a, b))]);
                    } else {
                        moved.push(parts);
                    }
                }
            }
        }
        let n = moved.len();
        if n == 0 {
            continue;
        }
        let corners: Vec<Point> = segs.iter().filter(|s| ends_of(s).0.hypot() >= 1e-12).map(|s| s.end()).collect();
        // Where two moved sides meet: straight sides that overlap (inner
        // corner) are both cut at their crossing; a gap (outer corner) is
        // closed with the corner style.
        let cross = |p: Point, u: Vec2, q: Point, v: Vec2| -> Option<(f64, Point)> {
            let den = u.cross(v);
            if den.abs() < 1e-12 {
                return None;
            }
            let t = (q - p).cross(v) / den;
            Some((t, p + u * t))
        };
        let mut joins: Vec<Vec<PathSeg>> = vec![Vec::new(); n];
        for i in 0..n {
            let j = (i + 1) % n;
            let end = moved[i].last().map(|s| s.end()).unwrap_or_default();
            let start = moved[j].first().map(|s| s.start()).unwrap_or_default();
            if (end - start).hypot() < 1e-9 {
                continue;
            }
            let (u, v) = (tangents[i].1, tangents[j].0);
            let both_lines = matches!(moved[i].last(), Some(PathSeg::Line(_))) && matches!(moved[j].first(), Some(PathSeg::Line(_)));
            match cross(end, u, start, v) {
                Some((t, x)) if t < 0.0 && both_lines => {
                    // Inner corner: cut both sides where they cross.
                    if let Some(PathSeg::Line(l)) = moved[i].last_mut() {
                        l.p1 = x;
                    }
                    if let Some(PathSeg::Line(l)) = moved[j].first_mut() {
                        l.p0 = x;
                    }
                }
                Some((t, x)) if t >= 0.0 => match join {
                    // PDF's miter limit, for a line twice the distance wide.
                    Join::Sharp if (x - corners[i]).hypot() <= PDF_MITER_LIMIT * d.abs() => {
                        joins[i] = vec![PathSeg::Line(kurbo::Line::new(end, x)), PathSeg::Line(kurbo::Line::new(x, start))];
                    }
                    Join::Round => {
                        let arc = kurbo::Arc {
                            center: corners[i],
                            radii: Vec2::new(d.abs(), d.abs()),
                            start_angle: (end - corners[i]).atan2(),
                            sweep_angle: {
                                let mut s = (start - corners[i]).atan2() - (end - corners[i]).atan2();
                                while s > std::f64::consts::PI {
                                    s -= 2.0 * std::f64::consts::PI;
                                }
                                while s < -std::f64::consts::PI {
                                    s += 2.0 * std::f64::consts::PI;
                                }
                                s
                            },
                            x_rotation: 0.0,
                        };
                        let mut at = end;
                        arc.to_cubic_beziers(1e-5, |c1, c2, p| {
                            joins[i].push(PathSeg::Cubic(kurbo::CubicBez::new(at, c1, c2, p)));
                            at = p;
                        });
                    }
                    _ => joins[i] = vec![PathSeg::Line(kurbo::Line::new(end, start))],
                },
                _ => joins[i] = vec![PathSeg::Line(kurbo::Line::new(end, start))],
            }
        }
        let first = moved[0].first().map(|s| s.start()).unwrap_or_default();
        result.move_to(first);
        for i in 0..n {
            for s in moved[i].iter().chain(joins[i].iter()) {
                match *s {
                    PathSeg::Line(l) => result.line_to(l.p1),
                    PathSeg::Quad(q) => result.quad_to(q.p1, q.p2),
                    PathSeg::Cubic(c) => result.curve_to(c.p1, c.p2, c.p3),
                }
            }
        }
        result.close_path();
    }
    result
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Corner, Style};

    fn rect(kind: Join, size_mm: f64) -> BoxShape {
        BoxShape { turn: Default::default(),
            x: Length::from_mm(0.0),
            y: Length::from_mm(0.0),
            width: Length::from_mm(40.0),
            height: Length::from_mm(20.0),
            corner: Corner { kind, size: Length::from_mm(size_mm) },
            style: Style { fill: None, stroke: None, image: None },
        }
    }

    #[test]
    fn sharp_rectangles_are_four_lines() {
        assert_eq!(rect_segments(&rect(Join::Sharp, 5.0)).len(), 5);
        assert_eq!(rect_segments(&rect(Join::Round, 0.0)).len(), 5);
    }

    #[test]
    fn rounded_and_cut_corners() {
        let round = rect_segments(&rect(Join::Round, 5.0));
        assert_eq!(round.iter().filter(|s| matches!(s, Segment::Curve { .. })).count(), 4);
        assert_eq!(round[0], Segment::Move { to: Point::mm(5.0, 0.0) });
        let cut = rect_segments(&rect(Join::Cut, 5.0));
        assert!(cut.iter().all(|s| !matches!(s, Segment::Curve { .. })));
        assert_eq!(cut.len(), 10);
    }

    #[test]
    fn corners_are_at_most_half_the_short_side() {
        let big = rect_segments(&rect(Join::Round, 50.0));
        // The 20 mm high rectangle allows at most 10 mm.
        assert_eq!(big[0], Segment::Move { to: Point::mm(10.0, 0.0) });
    }
}

#[cfg(test)]
mod offset_tests {
    use super::*;
    use kurbo::{BezPath, Shape};

    fn square() -> BezPath {
        let mut p = BezPath::new();
        p.move_to((0.0, 0.0));
        p.line_to((10.0, 0.0));
        p.line_to((10.0, 10.0));
        p.line_to((0.0, 10.0));
        p.close_path();
        p
    }

    #[test]
    fn moved_outlines_keep_their_corners() {
        // Outward with sharp corners: a 12 x 12 square.
        let out = offset_closed(&square(), 1.0, Join::Sharp);
        let b = out.bounding_box();
        assert!((b.x0 + 1.0).abs() < 1e-9 && (b.x1 - 11.0).abs() < 1e-9 && (b.y0 + 1.0).abs() < 1e-9);
        assert!((out.area().abs() - 144.0).abs() < 1e-6);
        // Round corners: same reach, quarter circles of radius 1 at the corners.
        let round = offset_closed(&square(), 1.0, Join::Round);
        assert!((round.bounding_box().x1 - 11.0).abs() < 1e-6);
        assert!((round.area().abs() - (100.0 + 40.0 + std::f64::consts::PI)).abs() < 1e-3);
        // Inward: an exact 8 x 8 square (the sides cut where they cross).
        let inner = offset_closed(&square(), -1.0, Join::Sharp);
        let b = inner.bounding_box();
        assert!((b.x0 - 1.0).abs() < 1e-9 && (b.x1 - 9.0).abs() < 1e-9);
        assert!((inner.area().abs() - 64.0).abs() < 1e-6);
        // The direction of drawing does not matter.
        let reversed = offset_closed(&square().reverse_subpaths(), 1.0, Join::Sharp);
        assert!((reversed.area().abs() - 144.0).abs() < 1e-6);
    }
}

#[cfg(test)]
mod dash_tests {
    use super::*;
    use kurbo::{BezPath, PathEl, Point, Shape};

    fn pieces(p: &BezPath) -> Vec<Vec<Point>> {
        let mut out: Vec<Vec<Point>> = Vec::new();
        for el in p.elements() {
            match *el {
                PathEl::MoveTo(a) => out.push(vec![a]),
                PathEl::LineTo(a) | PathEl::QuadTo(_, a) | PathEl::CurveTo(_, _, a) => out.last_mut().unwrap().push(a),
                PathEl::ClosePath => {}
            }
        }
        out
    }

    fn rect(w: f64, h: f64) -> BezPath {
        kurbo::Rect::new(0.0, 0.0, w, h).to_path(0.1)
    }

    fn near(a: Point, b: Point) -> bool {
        (a - b).hypot() < 1e-6
    }

    #[test]
    fn dashes_bend_round_every_corner_and_sides_hold_whole_patterns() {
        // 100 x 100, dash 10 gap 10: a dash centred on each corner (5 + 5,
        // bent) and 4 whole dashes in between on each side.
        let p = pieces(&fitted_dashes(&rect(100.0, 100.0), &[10.0, 10.0], 0.001));
        assert_eq!(p.len(), 20);
        for corner in [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)] {
            let c = Point::new(corner.0, corner.1);
            assert!(p.iter().any(|piece| piece.len() == 3 && near(piece[1], c)), "a dash bends round {c:?}");
        }
        // A side of 90 with the same pattern: 5 patterns squeezed to 18.
        let p = pieces(&fitted_dashes(&rect(90.0, 100.0), &[10.0, 10.0], 0.001));
        assert_eq!(p.len(), 20);
        let top: Vec<_> = p.iter().filter(|piece| piece.iter().all(|q| q.y.abs() < 1e-6)).collect();
        assert_eq!(top.len(), 4);
        assert!(top.iter().all(|piece| ((piece[1].x - piece[0].x) - 9.0).abs() < 1e-6));
        // Your "4 gaps on a square": dash + gap as long as a side.
        let p = pieces(&fitted_dashes(&rect(100.0, 100.0), &[60.0, 40.0], 0.001));
        assert_eq!(p.len(), 4);
    }

    #[test]
    fn lines_end_in_full_dashes_and_dots_sit_on_corners() {
        let mut line = BezPath::new();
        line.move_to((0.0, 0.0));
        line.line_to((95.0, 0.0));
        let p = pieces(&fitted_dashes(&line, &[10.0, 10.0], 0.001));
        assert_eq!(p.len(), 5);
        assert!(near(p[0][0], Point::ZERO) && near(p[4][1], Point::new(95.0, 0.0)));
        // Dots 10 apart: one on each corner, 9 between.
        let p = pieces(&fitted_dashes(&rect(100.0, 100.0), &[0.0, 10.0], 0.001));
        assert_eq!(p.len(), 40);
        assert!(p.iter().any(|piece| near(piece[0], Point::new(100.0, 0.0))));
    }

    #[test]
    fn round_shapes_hold_whole_patterns_and_round_corners_count_as_corners() {
        // A circle: no stub where the pattern meets its start.
        let circle = kurbo::Circle::new((0.0, 0.0), 50.0).to_path(0.01);
        let p = pieces(&fitted_dashes(&circle, &[10.0, 10.0], 0.001));
        let around = 2.0 * std::f64::consts::PI * 50.0;
        assert_eq!(p.len(), (around / 20.0).round() as usize);
        // A rounded square: a dash centred on the middle of each round corner.
        let rounded = kurbo::RoundedRect::new(0.0, 0.0, 100.0, 100.0, 10.0).to_path(0.01);
        let p = pieces(&fitted_dashes(&rounded, &[6.0, 6.0], 0.001));
        let middle = Point::new(10.0 - 10.0 / 2f64.sqrt(), 10.0 - 10.0 / 2f64.sqrt());
        let path = fitted_dashes(&rounded, &[6.0, 6.0], 0.001);
        let corner_piece = p.iter().position(|piece| piece.first().unwrap().x < middle.x && piece.last().unwrap().y < middle.y);
        assert!(corner_piece.is_some(), "a dash spans the top-left round corner");
        assert!(path.bounding_box().width() > 99.0);
    }
}

#[cfg(test)]
mod arrow_tests {
    use super::*;
    use crate::model::{Arrowhead, Cap, Head, Stroke};
    use kurbo::{BezPath, Shape};

    fn line() -> BezPath {
        let mut p = BezPath::new();
        p.move_to((0.0, 0.0));
        p.line_to((100.0, 0.0));
        p
    }

    #[test]
    fn every_tip_lands_on_the_end_point_and_the_line_stops_under_it() {
        for head in Head::ALL {
            for cap in [Cap::Flat, Cap::Round, Cap::Square] {
                let stroke = Stroke { width: Length::from_pt(2.0), cap, start_arrow: Some(Arrowhead::new(head)), end_arrow: Some(Arrowhead::new(head)), ..Default::default() };
                let a = arrows(&stroke, &line(), 1.0).unwrap();
                assert_eq!(a.heads.len(), 2);
                let (start, end) = (a.heads[0].bounding_box(), a.heads[1].bounding_box());
                // The tips: exactly on the end points (the open arrow's outer
                // corner, the circle's and square's far edges, the bar's).
                assert!((start.x0 - 0.0).abs() < 1e-6, "{head:?} start {start:?}");
                assert!((end.x1 - 100.0).abs() < 1e-6, "{head:?} end {end:?}");
                // The line with its caps ends inside the head.
                let b = a.line.bounding_box();
                let reach = if cap == Cap::Flat { 0.0 } else { 1.0 };
                assert!(b.x0 - reach > start.x0 && b.x1 + reach < end.x1, "{head:?} {cap:?} {b:?}");
                for x in [b.x0 - reach + 1e-3, b.x1 + reach - 1e-3] {
                    for y in [-0.99, 0.99] {
                        let p = kurbo::Point::new(x, y);
                        if head != Head::OpenArrow {
                            assert!(a.heads.iter().any(|h| h.winding(p) != 0), "{head:?} {cap:?}: line corner {p:?} shows");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn sizes_follow_the_width_and_closed_shapes_get_none() {
        let mut stroke = Stroke { width: Length::from_pt(1.0), end_arrow: Some(Arrowhead::new(Head::Triangle)), ..Default::default() };
        let a = arrows(&stroke, &line(), 1.0).unwrap();
        assert!((a.heads[0].bounding_box().width() - 4.0).abs() < 1e-6, "100% = 4 widths long");
        stroke.end_arrow = Some(Arrowhead { head: Head::Triangle, size: 250 });
        let a = arrows(&stroke, &line(), 1.0).unwrap();
        assert!((a.heads[0].bounding_box().width() - 10.0).abs() < 1e-6);
        let mut closed = line();
        closed.line_to((50.0, 50.0));
        closed.close_path();
        assert!(arrows(&stroke, &closed, 1.0).is_none());
        assert!(arrows(&Stroke::default(), &line(), 1.0).is_none());
    }
}
