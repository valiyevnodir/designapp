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
}

/// The selected objects as clipboard JSON and as SVG, or None if nothing is selected.
pub fn copy(doc: &Document, ids: &[Id]) -> Option<(String, String)> {
    let objects: Vec<Object> = ids
        .iter()
        .filter_map(|id| doc.find_object(*id).cloned())
        .collect();
    if objects.is_empty() {
        return None;
    }
    let svg = svg(&objects);
    let clip = Clip {
        designapp_clipboard: 1,
        length_unit: LENGTH_UNIT.to_string(),
        objects,
    };
    Some((serde_json::to_string(&clip).ok()?, svg))
}

/// Give an object (and everything inside it) new IDs.
fn renumber(object: &mut Object, doc: &mut Document) {
    object.id = doc.new_id();
    if let Some(children) = object.children_mut() {
        for child in children {
            renumber(child, doc);
        }
    }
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
        renumber(o, doc);
    }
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
        renumber(&mut copy, doc);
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
    for o in objects {
        svg_object(o, &b, &mut body);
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

fn svg_style(style: &Style) -> String {
    let fill = style
        .fill
        .map_or("none".to_string(), crate::input::hex_of);
    let mut out = format!(" fill=\"{fill}\"");
    if let Some(k) = style.stroke {
        let join = match k.join {
            Join::Sharp => "miter",
            Join::Round => "round",
            Join::Cut => "bevel",
        };
        out.push_str(&format!(
            " stroke=\"{}\" stroke-width=\"{}\" stroke-linejoin=\"{join}\" stroke-miterlimit=\"10\"",
            crate::input::hex_of(k.color),
            px(k.width)
        ));
    }
    out
}

fn svg_path(segments: &[Segment], origin: &Bounds) -> String {
    let x = |v: Length| px(v - origin.left);
    let y = |v: Length| px(v - origin.top);
    let mut d = String::new();
    for s in segments {
        match *s {
            Segment::Move { to } => d.push_str(&format!("M{} {} ", x(to.x), y(to.y))),
            Segment::Line { to } => d.push_str(&format!("L{} {} ", x(to.x), y(to.y))),
            Segment::Curve { c1, c2, to } => d.push_str(&format!(
                "C{} {} {} {} {} {} ",
                x(c1.x), y(c1.y), x(c2.x), y(c2.y), x(to.x), y(to.y)
            )),
            Segment::Close => d.push_str("Z "),
        }
    }
    d.trim_end().to_string()
}

fn svg_object(o: &Object, origin: &Bounds, out: &mut String) {
    match &o.kind {
        ObjectKind::Group(g) => {
            out.push_str("<g>\n");
            for child in &g.children {
                svg_object(child, origin, out);
            }
            out.push_str("</g>\n");
        }
        ObjectKind::Frame(f) => {
            let b = f.as_box();
            out.push_str("<g>\n");
            out.push_str(&format!(
                "<path d=\"{}\"{}/>\n",
                svg_path(&document::geometry::rect_segments(&b), origin),
                svg_style(&b.style)
            ));
            for child in &f.children {
                svg_object(child, origin, out);
            }
            out.push_str("</g>\n");
        }
        ObjectKind::Rect(r) => out.push_str(&format!(
            "<path d=\"{}\"{}/>\n",
            svg_path(&document::geometry::rect_segments(r), origin),
            svg_style(&r.style)
        )),
        ObjectKind::Ellipse(e) => out.push_str(&format!(
            "<ellipse cx=\"{}\" cy=\"{}\" rx=\"{}\" ry=\"{}\"{}/>\n",
            px(e.x - origin.left + Length::from_units(e.width.units() / 2)),
            px(e.y - origin.top + Length::from_units(e.height.units() / 2)),
            px(Length::from_units(e.width.units() / 2)),
            px(Length::from_units(e.height.units() / 2)),
            svg_style(&e.style)
        )),
        ObjectKind::Path(p) => out.push_str(&format!(
            "<path d=\"{}\"{}/>\n",
            svg_path(&p.segments, origin),
            svg_style(&p.style)
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use document::history::History;

    fn mm_(v: f64) -> Length {
        Length::from_mm(v)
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
        assert!(svg.contains("fill=\"#285AC8\""), "{svg}");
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
