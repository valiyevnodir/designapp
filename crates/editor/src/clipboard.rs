//! Copy, cut, paste and duplicate, without any window code.
//!
//! - The clipboard carries the objects as our open JSON (`MIME`), and as SVG
//!   (the open vector format) for other programs.
//! - Paste: at exactly the same position; if that is not visible, in the middle
//!   of the view. Pasted objects get new IDs and go on top of the page.
//! - Duplicate: a copy right above each original, at the same position. Like
//!   Figma: if the previous copy was moved, the next one is moved the same way.
//! - Every one of these is one undo step.

use crate::hit::{self, Bounds};
use document::edit::{locate, Command, Parent};
use document::model::{Document, Id, Join, Object, ObjectKind, Segment, Style};
use document::units::{Length, LENGTH_UNIT};
use serde::{Deserialize, Serialize};

/// The clipboard type for DesignApp objects (our open JSON).
pub const MIME: &str = "application/x-designapp+json";
/// The clipboard type for other programs.
pub const SVG_MIME: &str = "image/svg+xml";

#[derive(Debug, Serialize, Deserialize)]
struct Clip {
    designapp_clipboard: u32,
    length_unit: String,
    objects: Vec<Object>,
    /// The named text styles the objects' text uses (Step 19c).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    text_styles: Vec<document::styles::TextStyle>,
}

/// Every text story in the objects (also inside groups and frames).
fn stories_mut(objects: &mut [Object], f: &mut impl FnMut(&mut document::text::Story)) {
    for o in objects {
        if let ObjectKind::Text(t) = &mut o.kind {
            f(&mut t.story);
        }
        if let Some(children) = o.children_mut() {
            stories_mut(children, f);
        }
    }
}

/// The selected objects as clipboard JSON and as SVG, or None if nothing is selected.
pub fn copy(doc: &Document, ids: &[Id]) -> Option<(String, String)> {
    let objects: Vec<Object> = ids
        .iter()
        .filter_map(|id| doc.find_object(*id).cloned())
        // (Linked text: each copy has the text its frame shows.)
        .map(|mut o| {
            document::flow::separate(doc, &mut o);
            o
        })
        .collect();
    if objects.is_empty() {
        return None;
    }
    let svg = svg(&objects);
    let mut stories = Vec::new();
    document::model::for_each_object(&objects, &mut |o| {
        if let ObjectKind::Text(t) = &o.kind {
            stories.push(t.story.clone());
        }
    });
    let text_styles = document::styles::used_by(&doc.text_styles, &stories);
    let clip = Clip {
        designapp_clipboard: 1,
        length_unit: LENGTH_UNIT.to_string(),
        objects,
        text_styles,
    };
    Some((serde_json::to_string(&clip).ok()?, svg))
}

/// Paste clipboard JSON onto a page: the command (one undo step) and the new
/// objects' IDs. `visible`: the part of the page in view; if the objects' own
/// position is outside it, they are moved to its middle. None if the text is
/// not DesignApp clipboard data.
/// `offset`: moved this far from the original position (a repeated paste after
/// the previous copy was moved), instead of fitting into the view.
pub fn paste(
    doc: &mut Document,
    page: usize,
    json: &str,
    visible: Option<Bounds>,
    offset: (Length, Length),
) -> Option<(Command, Vec<Id>)> {
    let clip: Clip = serde_json::from_str(json).ok()?;
    if clip.designapp_clipboard != 1 || clip.length_unit != LENGTH_UNIT {
        return None;
    }
    let page_id = doc.pages.get(page)?.id;
    let first_index = doc.pages[page].objects.len();
    let mut objects = clip.objects;
    for o in &mut objects {
        doc.renumber(o);
        // A pasted copy is the page's own, never taken away by linking.
        o.from_master = None;
        o.auto_number = None;
    }
    // Their text styles come along (same name = this document's own).
    let (styles, map) = document::styles::merge(&doc.text_styles, &clip.text_styles);
    stories_mut(&mut objects, &mut |s| document::styles::rename_in(s, &map));
    let styles = (styles != doc.text_styles).then_some(styles);
    let ids: Vec<Id> = objects.iter().map(|o| o.id).collect();
    let mut commands: Vec<Command> = objects
        .into_iter()
        .enumerate()
        .map(|(i, object)| Command::Insert {
            parent: Parent::Page(page_id),
            index: first_index + i,
            object,
        })
        .collect();
    if let Some(styles) = styles {
        commands.insert(0, Command::SetTextStyles { styles });
    }
    let zero = (Length::default(), Length::default());
    if offset != zero {
        commands.push(Command::Move { ids: ids.clone(), dx: offset.0, dy: offset.1 });
    } else if let (Some(view), Some(b)) = (visible, bounds_after(&commands)) {
        if !b.touches(&view) {
            let half = |lo: Length, hi: Length| Length::from_units((lo.units() + hi.units()) / 2);
            let dx = half(view.left, view.right) - half(b.left, b.right);
            let dy = half(view.top, view.bottom) - half(b.top, b.bottom);
            commands.push(Command::Move { ids: ids.clone(), dx, dy });
        }
    }
    Some((Command::Batch(commands), ids))
}

/// The box around the objects that `commands` insert.
fn bounds_after(commands: &[Command]) -> Option<Bounds> {
    hit::bounds_of_all(commands.iter().filter_map(|c| match c {
        Command::Insert { object, .. } => Some(object),
        _ => None,
    }))
}

/// Duplicate the objects: a copy right above each original, moved by `offset`.
/// Returns the command (one undo step) and the copies' IDs.
pub fn duplicate(doc: &mut Document, ids: &[Id], offset: (Length, Length)) -> Option<(Command, Vec<Id>)> {
    // Work out the inserts on a scratch copy, so each one's position takes
    // the earlier ones into account.
    let mut scratch = doc.clone();
    let mut commands = Vec::new();
    let mut new_ids = Vec::new();
    for id in ids {
        let Some((parent, index)) = locate(&scratch, *id) else { continue };
        let Some(mut copy) = scratch.find_object(*id).cloned() else { continue };
        document::flow::separate(&scratch, &mut copy);
        doc.renumber(&mut copy);
        copy.from_master = None;
        copy.auto_number = None;
        scratch.next_id = doc.next_id;
        new_ids.push(copy.id);
        let insert = Command::Insert { parent, index: index + 1, object: copy };
        insert.clone().apply(&mut scratch).ok()?;
        commands.push(insert);
    }
    if new_ids.is_empty() {
        return None;
    }
    if offset != (Length::default(), Length::default()) {
        commands.push(Command::Move { ids: new_ids.clone(), dx: offset.0, dy: offset.1 });
    }
    Some((Command::Batch(commands), new_ids))
}

// --- SVG --------------------------------------------------------------------

/// The objects as an SVG picture with its top-left at the objects' top-left
/// corner. The size is given in mm; inside, positions are in standard SVG/CSS
/// pixels (1/96 inch), because some programs (Inkscape when pasting) read the
/// inside numbers as pixels whatever the size says. Six decimals: under
/// 0.000001 mm from the exact value.
pub fn svg(objects: &[Object]) -> String {
    let b = hit::bounds_of_all(objects.iter()).unwrap_or(Bounds {
        left: Length::default(),
        top: Length::default(),
        right: Length::default(),
        bottom: Length::default(),
    });
    let mut body = String::new();
    let mut ids = 0;
    for o in objects {
        svg_object(o, &b, &mut body, &mut ids);
    }
    let (w, h) = (mm(b.width()), mm(b.height()));
    let (pw, ph) = (px(b.width()), px(b.height()));
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}mm\" height=\"{h}mm\" viewBox=\"0 0 {pw} {ph}\">\n{body}</svg>\n"
    )
}

/// A length in mm, up to 4 decimals.
fn mm(l: Length) -> String {
    document::units::Unit::Mm.format(l)
}

/// A length in CSS pixels (1/96 inch), up to 6 decimals.
fn px(l: Length) -> String {
    let v = l.units() as f64 * 96.0 / Length::UNITS_PER_INCH as f64;
    let text = format!("{v:.6}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0".to_string() } else { text.to_string() }
}

/// A number in CSS pixels, up to 6 decimals.
fn fmt(v: f64) -> String {
    let text = format!("{v:.6}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0".to_string() } else { text.to_string() }
}

/// CSS pixels per length unit, and per point.
const PX_PER_UNIT: f64 = 96.0 / Length::UNITS_PER_INCH as f64;
const PX_PER_PT: f64 = 96.0 / 72.0;

/// The shape's points in CSS pixels from the objects' top-left corner.
fn px_path(segments: &[Segment], origin: &Bounds) -> kurbo::BezPath {
    let p = |q: document::model::Point| {
        kurbo::Point::new((q.x - origin.left).units() as f64 * PX_PER_UNIT, (q.y - origin.top).units() as f64 * PX_PER_UNIT)
    };
    let mut path = kurbo::BezPath::new();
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

/// A path's "d" text.
fn d_of(path: &kurbo::BezPath) -> String {
    use kurbo::PathEl;
    let pt = |p: kurbo::Point| format!("{} {}", fmt(p.x), fmt(p.y));
    let mut d = String::new();
    for el in path.elements() {
        match *el {
            PathEl::MoveTo(a) => d.push_str(&format!("M{} ", pt(a))),
            PathEl::LineTo(a) => d.push_str(&format!("L{} ", pt(a))),
            PathEl::QuadTo(a, b) => d.push_str(&format!("Q{} {} ", pt(a), pt(b))),
            PathEl::CurveTo(a, b, c) => d.push_str(&format!("C{} {} {} ", pt(a), pt(b), pt(c))),
            PathEl::ClosePath => d.push_str("Z "),
        }
    }
    d.trim_end().to_string()
}

/// An outline's look as CSS (Inkscape and others read the `style`
/// attribute like their own; widths in CSS pixels). `dashes`: PDF-style
/// exact dashes (fitted dashes are written as separate pieces instead).
fn stroke_css(stroke: &document::model::Stroke, width_px: f64, dashes: bool) -> String {
    use document::model::Cap;
    let join = match stroke.join {
        Join::Sharp => "miter",
        Join::Round => "round",
        Join::Cut => "bevel",
    };
    let cap = match stroke.drawn_cap() {
        Cap::Flat => "butt",
        Cap::Round => "round",
        Cap::Square => "square",
    };
    let mut css = format!(
        "stroke:{};stroke-width:{};stroke-linejoin:{join};stroke-linecap:{cap};stroke-miterlimit:10",
        crate::input::hex_of(stroke.color),
        fmt(width_px)
    );
    let pattern = stroke.dash_pattern();
    if dashes && !pattern.is_empty() {
        let list: Vec<String> = pattern.iter().map(|v| fmt(v * PX_PER_PT)).collect();
        css.push_str(&format!(";stroke-dasharray:{}", list.join(",")));
    }
    css
}

/// The elements of a shape: as one path with its fill and outline when the
/// outline is a plain one SVG can say (centred, solid or exact dashes, all
/// sides); otherwise the fill, then the outline drawn the way the screen
/// and PDF draw it (moved inside / outside, fitted dashes as pieces,
/// chosen sides as bands), so other programs show exactly the same.
fn svg_shape(kind: &ObjectKind, segments: &[Segment], style: &Style, origin: &Bounds, ids: &mut usize) -> String {
    use document::model::StrokePlace;
    let path = px_path(segments, origin);
    let fill = style.fill.map_or("none".to_string(), crate::input::hex_of);
    let corner = document::model::box_corner(kind);
    let Some(stroke) = style.stroke else {
        return format!("<path d=\"{}\" style=\"fill:{fill};stroke:none\"/>\n", d_of(&path));
    };
    let place = stroke.place_on(segments);
    let arrows = document::geometry::arrows(&stroke, &path, PX_PER_PT).is_some();
    let plain = place == StrokePlace::Centre && !stroke.fits_dashes() && (stroke.sides.is_none() || corner.is_none()) && !arrows;
    if plain {
        let css = stroke_css(&stroke, stroke.width.to_pt() * PX_PER_PT, true);
        return format!("<path d=\"{}\" style=\"fill:{fill};{css}\"/>\n", d_of(&path));
    }
    let mut out = String::new();
    if style.fill.is_some() {
        out.push_str(&format!("<path d=\"{}\" style=\"fill:{fill};stroke:none\"/>\n", d_of(&path)));
    }
    match (stroke.sides, corner) {
        (Some(_), Some(corner)) => out.push_str(&svg_sides(&stroke, corner, segments, &path, ids)),
        _ => out.push_str(&svg_outline(&stroke, segments, &path)),
    }
    out
}

/// A whole outline along the path (centred, or along the edge moved half
/// its width inside / outside).
fn svg_outline(stroke: &document::model::Stroke, segments: &[Segment], path: &kurbo::BezPath) -> String {
    use document::model::StrokePlace;
    let w = stroke.width.to_pt() * PX_PER_PT;
    // Arrowheads (Step 17c): the line stopping under them, each head filled.
    if let Some(arrows) = document::geometry::arrows(stroke, path, PX_PER_PT) {
        let mut out = String::new();
        if !arrows.line.elements().is_empty() {
            let (line, exact) = match document::geometry::dash_pieces(stroke, &arrows.line, PX_PER_PT) {
                Some(pieces) => (pieces, false),
                None => (arrows.line, true),
            };
            out.push_str(&format!("<path d=\"{}\" style=\"fill:none;{}\"/>\n", d_of(&line), stroke_css(stroke, w, exact)));
        }
        for head in &arrows.heads {
            out.push_str(&format!("<path d=\"{}\" style=\"fill:{};stroke:none\"/>\n", d_of(head), crate::input::hex_of(stroke.color)));
        }
        return out;
    }
    let along = match stroke.place_on(segments) {
        StrokePlace::Centre => path.clone(),
        StrokePlace::Inside => document::geometry::offset_closed(path, -w / 2.0, stroke.join),
        StrokePlace::Outside => document::geometry::offset_closed(path, w / 2.0, stroke.join),
    };
    let (line, exact) = match document::geometry::dash_pieces(stroke, &along, PX_PER_PT) {
        Some(pieces) => (pieces, false),
        None => (along, true),
    };
    format!("<path d=\"{}\" style=\"fill:none;{}\"/>\n", d_of(&line), stroke_css(stroke, w, exact))
}

/// Outlines on chosen sides of a rectangle or frame, as on screen.
fn svg_sides(stroke: &document::model::Stroke, corner: document::model::Corner, segments: &[Segment], path: &kurbo::BezPath, ids: &mut usize) -> String {
    use document::geometry::{dash_pieces, side_bands, side_dash_pieces, side_lines, side_wedge};
    use document::model::{Stroke, StrokePlace};
    let b = kurbo::Shape::bounding_box(path);
    let widths = stroke.side_widths().map(|w| w.map(|w| w.to_pt() * PX_PER_PT));
    let place = stroke.place_on(segments);
    let mut out = String::new();
    if corner.is_square() {
        if stroke.dash_pattern().is_empty() {
            let bands = side_bands(b, widths, place);
            if !bands.elements().is_empty() {
                out.push_str(&format!("<path d=\"{}\" style=\"fill:{};stroke:none\"/>\n", d_of(&bands), crate::input::hex_of(stroke.color)));
            }
        } else {
            for (line, w) in side_lines(b, widths, place) {
                let one = Stroke { width: Length::from_pt(w / PX_PER_PT), place: StrokePlace::Centre, sides: None, ..*stroke };
                let (line, exact) = match dash_pieces(&one, &line, PX_PER_PT) {
                    Some(pieces) => (pieces, false),
                    None => (line, true),
                };
                out.push_str(&format!("<path d=\"{}\" style=\"fill:none;{}\"/>\n", d_of(&line), stroke_css(&one, w, exact)));
            }
        }
        return out;
    }
    for (i, w) in stroke.side_widths().into_iter().enumerate() {
        let Some(w) = w else { continue };
        let one = Stroke { width: w, sides: None, ..*stroke };
        if let Some(pieces) = side_dash_pieces(&one, path, place, PX_PER_PT, b, i) {
            out.push_str(&format!("<path d=\"{}\" style=\"fill:none;{}\"/>\n", d_of(&pieces), stroke_css(&one, w.to_pt() * PX_PER_PT, false)));
            continue;
        }
        // The outline at this side's width, cut to its part of the corners.
        *ids += 1;
        out.push_str(&format!("<clipPath id=\"designapp-side-{}\"><path d=\"{}\"/></clipPath>\n", ids, d_of(&side_wedge(b, i))));
        out.push_str(&format!("<g clip-path=\"url(#designapp-side-{})\">\n{}</g>\n", ids, svg_outline(&one, segments, path)));
    }
    out
}

fn svg_object(o: &Object, origin: &Bounds, out: &mut String, ids: &mut usize) {
    if o.hidden {
        return;
    }
    // A turned or mirrored object: drawn upright inside a matrix that turns
    // it (in CSS pixels from the objects' top-left).
    let transform = document::turn::matrix_units(&o.kind).map(|m| {
        let k = PX_PER_UNIT;
        let o_units = kurbo::Vec2::new(origin.left.units() as f64, origin.top.units() as f64);
        let a = kurbo::Affine::translate(-o_units * k) * kurbo::Affine::scale(k) * m * kurbo::Affine::translate(o_units) * kurbo::Affine::scale(1.0 / k);
        let c: Vec<String> = a.as_coeffs().iter().map(|v| fmt(*v)).collect();
        format!(" transform=\"matrix({})\"", c.join(" "))
    });
    let opacity = if o.faded() { format!(" opacity=\"{}\"", fmt(o.alpha() as f64)) } else { String::new() };
    let opacity = if o.white_clear() { format!("{opacity} style=\"mix-blend-mode:multiply\"") } else { opacity };
    let wrap = transform.is_some() || !opacity.is_empty();
    if wrap {
        out.push_str(&format!("<g{}{}>\n", transform.as_deref().unwrap_or(""), opacity));
    }
    match &o.kind {
        // Text joins the clipboard's SVG with the text steps.
        ObjectKind::Text(_) => {}
        ObjectKind::Group(g) => {
            out.push_str("<g>\n");
            for child in &g.children {
                svg_object(child, origin, out, ids);
            }
            out.push_str("</g>\n");
        }
        ObjectKind::Frame(f) => {
            let b = f.as_box();
            out.push_str("<g>\n");
            out.push_str(&svg_shape(&o.kind, &document::geometry::rect_segments(&b), &b.style, origin, ids));
            for child in &f.children {
                svg_object(child, origin, out, ids);
            }
            out.push_str("</g>\n");
        }
        kind => {
            if let Some((segments, style)) = document::bounds::own_outline(kind) {
                out.push_str(&svg_shape(kind, &segments, style, origin, ids));
            }
        }
    }
    if wrap {
        out.push_str("</g>\n");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use document::history::History;

    fn mm_(v: f64) -> Length {
        Length::from_mm(v)
    }

    #[test]
    fn text_goes_out_as_html_with_its_look() {
        use document::text::{CharStyle, ListStyle, Numbering, ParagraphStyle, Story};
        let bold = CharStyle { weight: 700, italic: true, ..CharStyle::standard() };
        let mut story = Story::from_pieces(&[("Big <deal> ", bold), ("and more\nOne", CharStyle::standard())], ParagraphStyle::standard());
        story.paragraphs[1].list = ListStyle::Number(Numbering::Decimal);
        let html = story_html(&story);
        assert!(html.contains("font-family:'Source Sans 3'"), "{html}");
        assert!(html.contains("font-weight:700;color:#000000;font-style:italic\">Big &lt;deal&gt; </span>"), "{html}");
        assert!(html.contains("<ol style=\"list-style-type:decimal\"><li "), "{html}");
        assert!(html.ends_with("</li></ol>"), "{html}");
    }

    fn sample() -> (Document, Vec<Id>) {
        let doc = Document::sample();
        let o = &doc.pages[0].objects;
        let ids = vec![o[0].id, o[1].id, o[2].id];
        (doc, ids)
    }

    #[test]
    fn copy_and_paste_make_new_objects_at_the_same_place() {
        let (mut doc, ids) = sample();
        let (json, _) = copy(&doc, &[ids[0], ids[1]]).unwrap();
        let mut h = History::new();
        let (command, new_ids) = paste(&mut doc, 0, &json, None, (mm_(0.0), mm_(0.0))).unwrap();
        h.execute(&mut doc, command).unwrap();
        assert_eq!(new_ids.len(), 2);
        assert!(!new_ids.contains(&ids[0]), "new IDs");
        assert_eq!(doc.check_ids(), Ok(()), "the group's contents got new IDs too");
        let copy = hit::bounds(doc.find_object(new_ids[0]).unwrap()).unwrap();
        let original = hit::bounds(doc.find_object(ids[0]).unwrap()).unwrap();
        assert_eq!(copy, original, "same position");
        assert_eq!(doc.pages[0].objects.last().unwrap().id, new_ids[1], "on top");
        h.undo(&mut doc).unwrap();
        assert_eq!(doc.pages[0].objects.len(), 3, "one undo step");
    }

    #[test]
    fn paste_lands_in_the_view_if_its_place_is_not_visible() {
        let (mut doc, ids) = sample();
        let (json, _) = copy(&doc, &[ids[0]]).unwrap(); // the rect is at y 217..267 mm
        let view = Bounds::from_corners((mm_(0.0), mm_(0.0)), (mm_(100.0), mm_(100.0)));
        let (command, new_ids) = paste(&mut doc, 0, &json, Some(view), (mm_(0.0), mm_(0.0))).unwrap();
        command.apply(&mut doc).unwrap();
        let b = hit::bounds(doc.find_object(new_ids[0]).unwrap()).unwrap();
        assert_eq!((b.left + b.right, b.top + b.bottom), (mm_(100.0), mm_(100.0)), "centered at 50, 50");
    }

    #[test]
    fn other_text_is_not_pasted() {
        let (mut doc, _) = sample();
        assert!(paste(&mut doc, 0, "hello", None, (mm_(0.0), mm_(0.0))).is_none());
        assert!(paste(&mut doc, 0, "{\"designapp_clipboard\":2}", None, (mm_(0.0), mm_(0.0))).is_none());
    }

    #[test]
    fn duplicate_puts_a_copy_right_above_each_original() {
        let (mut doc, ids) = sample();
        let (command, new_ids) = duplicate(&mut doc, &[ids[0], ids[2]], (mm_(0.0), mm_(0.0))).unwrap();
        command.apply(&mut doc).unwrap();
        let order: Vec<Id> = doc.pages[0].objects.iter().map(|o| o.id).collect();
        assert_eq!(order, vec![ids[0], new_ids[0], ids[1], ids[2], new_ids[1]]);
        assert_eq!(doc.check_ids(), Ok(()));
    }

    #[test]
    fn duplicate_with_an_offset_moves_the_copies() {
        let (mut doc, ids) = sample();
        let (command, new_ids) = duplicate(&mut doc, &[ids[0]], (mm_(30.0), mm_(0.0))).unwrap();
        command.apply(&mut doc).unwrap();
        let b = hit::bounds(doc.find_object(new_ids[0]).unwrap()).unwrap();
        assert_eq!(b.left, mm_(50.0));
    }

    #[test]
    fn svg_has_the_shapes_in_millimetres() {
        let (doc, ids) = sample();
        let (_, svg) = copy(&doc, &[ids[0]]).unwrap();
        assert!(svg.contains("width=\"100mm\" height=\"50mm\""), "{svg}");
        // 100 mm = 377.952756 CSS pixels (96 per inch).
        assert!(svg.contains("viewBox=\"0 0 377.952756 188.976378\""), "{svg}");
        assert!(svg.contains("M0 0 L377.952756 0 L377.952756 188.976378 L0 188.976378 Z"), "{svg}");
        assert!(svg.contains("style=\"fill:#285AC8;stroke:none\""), "{svg}");
    }

    #[test]
    fn arrowheads_reach_other_programs_as_filled_shapes() {
        use document::model::{Arrowhead, Head, ObjectKind};
        let (mut doc, ids) = sample();
        if let ObjectKind::Path(p) = &mut doc.find_object_mut(ids[2]).unwrap().kind {
            let k = p.style.stroke.as_mut().unwrap();
            k.end_arrow = Some(Arrowhead::new(Head::Arrow));
            k.start_arrow = Some(Arrowhead::new(Head::Circle));
        }
        let (_, svg) = copy(&doc, &[ids[2]]).unwrap();
        // The line (stroked), then the two heads filled in its color.
        assert_eq!(svg.matches("<path").count(), 3, "{svg}");
        assert_eq!(svg.matches(";stroke:none\"").count(), 2, "{svg}");
    }

    #[test]
    fn svg_outlines_look_the_same_in_other_programs() {
        use document::model::{Dash, ObjectKind, Stroke, StrokePlace};
        let (mut doc, ids) = sample();
        let set = |doc: &mut Document, stroke: Stroke| {
            if let ObjectKind::Rect(r) = &mut doc.find_object_mut(ids[0]).unwrap().kind {
                r.style.stroke = Some(stroke);
            }
        };
        let base = Stroke { width: mm_(0.35), ..Default::default() };
        // A plain outline: one path, its width in CSS pixels in the style
        // (Inkscape scales a style's width when pasting, not an attribute).
        set(&mut doc, base);
        let (_, svg) = copy(&doc, &[ids[0]]).unwrap();
        assert!(svg.contains("stroke-width:1.322835;"), "{svg}");
        assert_eq!(svg.matches("<path").count(), 1, "{svg}");
        // Outside: the fill, then the outline moved out by half its width.
        set(&mut doc, Stroke { place: StrokePlace::Outside, ..base });
        let (_, svg) = copy(&doc, &[ids[0]]).unwrap();
        assert_eq!(svg.matches("<path").count(), 2, "{svg}");
        // The box includes the outline, so the moved edge lies half a width in.
        assert!(svg.contains("L0.661417 0.661417"), "{svg}");
        // Fitted dashes: separate pieces, no dash pattern.
        set(&mut doc, Stroke { dash: Dash::Dashed, ..base });
        let (_, svg) = copy(&doc, &[ids[0]]).unwrap();
        assert!(!svg.contains("dasharray"), "{svg}");
        assert!(svg.matches(" M").count() > 10, "{svg}");
        // Chosen sides: the bands as one filled area.
        let mut sides = base;
        sides.set_sides([None, None, Some(mm_(2.0)), None]);
        set(&mut doc, sides);
        let (_, svg) = copy(&doc, &[ids[0]]).unwrap();
        assert!(svg.contains("style=\"fill:#000000;stroke:none\""), "{svg}");
    }

    #[test]
    fn a_repeated_paste_can_be_moved_by_an_offset() {
        let (mut doc, ids) = sample();
        let (json, _) = copy(&doc, &[ids[0]]).unwrap();
        let (command, new_ids) = paste(&mut doc, 0, &json, None, (mm_(10.0), mm_(5.0))).unwrap();
        command.apply(&mut doc).unwrap();
        let b = hit::bounds(doc.find_object(new_ids[0]).unwrap()).unwrap();
        assert_eq!((b.left, b.top), (mm_(30.0), mm_(222.0)));
    }
}

// --- Text for other programs -----------------------------------------------------

/// The MIME type of formatted text for other programs.
pub const HTML_MIME: &str = "text/html";

/// HTML special characters made safe.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// A story as HTML, so word processors keep its look: fonts, sizes,
/// weights, slants, colors, letter spacing, case, lines, super/subscript,
/// alignment, spacing, indents and lists.
pub fn story_html(story: &document::text::Story) -> String {
    use document::text::{Bullet, LineSpacing, ListStyle, Numbering, TextAlign, TextCase, TextPosition, BUILTIN_FILE_FAMILY};
    let pt = |l: Length| format!("{:.2}pt", l.to_pt());
    let mut out = String::from("<meta charset=\"utf-8\">");
    let mut open_list: Option<ListStyle> = None;
    let mut at = 0;
    for (i, text) in story.text.split('\n').enumerate() {
        let start = at;
        at += text.len() + 1;
        let p = story.paragraphs.get(i).cloned().unwrap_or_else(document::text::ParagraphStyle::standard);
        // Lists: one <ul>/<ol> around neighbouring items of the same kind.
        if open_list.is_some() && open_list != Some(p.list) {
            out.push_str(if matches!(open_list, Some(ListStyle::Number(_))) { "</ol>" } else { "</ul>" });
            open_list = None;
        }
        if !p.list.is_none() && open_list.is_none() {
            let (tag, kind) = match p.list {
                ListStyle::Bullet(Bullet::Disc) => ("ul", "disc"),
                ListStyle::Bullet(Bullet::Circle) => ("ul", "circle"),
                ListStyle::Bullet(_) => ("ul", "square"),
                ListStyle::Number(Numbering::LowerAlpha) => ("ol", "lower-alpha"),
                ListStyle::Number(Numbering::UpperAlpha) => ("ol", "upper-alpha"),
                ListStyle::Number(Numbering::LowerRoman) => ("ol", "lower-roman"),
                ListStyle::Number(Numbering::UpperRoman) => ("ol", "upper-roman"),
                ListStyle::Number(_) => ("ol", "decimal"),
                ListStyle::None => ("ul", "none"),
            };
            let start_at = p.list_start.map_or(String::new(), |n| format!(" start=\"{n}\""));
            out.push_str(&format!("<{tag}{start_at} style=\"list-style-type:{kind}\">"));
            open_list = Some(p.list);
        }
        let align = match p.align {
            TextAlign::Left => "left",
            TextAlign::Center => "center",
            TextAlign::Right => "right",
            TextAlign::Justify | TextAlign::JustifyAll => "justify",
        };
        let line = match p.spacing {
            LineSpacing::Percent(v) => format!("{}%", v as f64 / 10.0),
            LineSpacing::Exact(l) => pt(l),
        };
        let block = if p.list.is_none() { "p" } else { "li" };
        out.push_str(&format!(
            "<{block} style=\"margin:{} {} {} {};text-indent:{};text-align:{align};line-height:{line}\">",
            pt(p.space_before),
            pt(p.indent_right),
            pt(p.space_after),
            pt(p.indent_left),
            pt(p.indent_first)
        ));
        // The runs inside this paragraph.
        let end = start + text.len();
        let mut run_at = 0;
        for run in &story.runs {
            let (a, b) = (run_at.max(start), (run_at + run.len).min(end));
            run_at += run.len;
            if a >= b {
                continue;
            }
            let s = &run.style;
            let family = if s.family == BUILTIN_FILE_FAMILY { "Source Sans 3" } else { s.family.as_str() };
            let mut css = format!(
                "font-family:'{}';font-size:{};font-weight:{};color:#{:02x}{:02x}{:02x}",
                escape(family),
                pt(s.size),
                s.weight,
                s.color.r,
                s.color.g,
                s.color.b
            );
            if s.italic {
                css.push_str(";font-style:italic");
            }
            if s.tracking != 0 {
                css.push_str(&format!(";letter-spacing:{}em", s.tracking as f64 / 1000.0));
            }
            match s.case {
                TextCase::Upper => css.push_str(";text-transform:uppercase"),
                TextCase::Lower => css.push_str(";text-transform:lowercase"),
                TextCase::Title => css.push_str(";text-transform:capitalize"),
                TextCase::SmallCaps => css.push_str(";font-variant:all-small-caps"),
                TextCase::AsTyped => {}
            }
            match (s.underline, s.strike) {
                (true, true) => css.push_str(";text-decoration:underline line-through"),
                (true, false) => css.push_str(";text-decoration:underline"),
                (false, true) => css.push_str(";text-decoration:line-through"),
                _ => {}
            }
            match s.position {
                TextPosition::Superscript => css.push_str(";vertical-align:super;font-size:60%"),
                TextPosition::Subscript => css.push_str(";vertical-align:sub;font-size:60%"),
                TextPosition::Normal => {}
            }
            let piece = escape(&story.text[a..b]).replace('\u{2028}', "<br>");
            out.push_str(&format!("<span style=\"{css}\">{piece}</span>"));
        }
        out.push_str(&format!("</{block}>"));
    }
    if let Some(l) = open_list {
        out.push_str(if matches!(l, ListStyle::Number(_)) { "</ol>" } else { "</ul>" });
    }
    out
}

/// The text of the selected objects' text frames (also inside groups and
/// frames), as plain text and as HTML; None without text.
pub fn objects_text(doc: &Document, ids: &[Id]) -> Option<(String, String)> {
    let frames: Vec<(Id, &document::text::TextFrame)> = crate::text_style::text_frames(doc, ids)
        .into_iter()
        .filter_map(|id| match &doc.find_object(id)?.kind {
            ObjectKind::Text(t) => Some((id, t)),
            _ => None,
        })
        .collect();
    if frames.is_empty() {
        return None;
    }
    // Page numbers written out as the numbers of the frames' pages.
    let stories: Vec<document::text::Story> = frames
        .iter()
        .map(|(id, f)| {
            let page = document::pages::page_of_object(doc, *id).map(|i| doc.pages[i].id);
            document::text::on_page(doc, page, || document::text::story_written(doc, &f.story))
        })
        .collect();
    let plain = stories.iter().map(|s| s.text.replace('\u{2028}', "\n")).collect::<Vec<_>>().join("\n\n");
    let html = stories.iter().map(story_html).collect::<String>();
    Some((plain, html))
}
