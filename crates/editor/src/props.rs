//! The properties panel's logic: the selection's values, and changing them.
//! Every change is one undo step.
//!
//! - x / y / w / h: apply to EACH selected object separately (with three objects
//!   selected, x = 20 lines all three up at 20). Each keeps its own reference
//!   point; the outline counts as part of the size; sizes come out exact.
//! - The "whole" versions treat the selection as one group: it moves or is
//!   resized as one, keeping the reference point of the whole.
//! - Linked w/h: the other side changes in the same proportion.
//! - Fill, outline color and width: set on every shape (inside groups too).
//! - Corners: rectangles get rounded or cut corners of a given size; shapes
//!   with an outline get the matching outline corner style.

use crate::hit::{self, Bounds};
use crate::snap::RefPoint;
use document::edit::{Command, EditError};
use document::history::History;
use document::model::{
    BoxShape, Color, Direction, Document, Id, ItemAlign, Join, Layout, Object, ObjectKind, Point,
    Segment, Sizing, Stroke, Style,
};
use document::units::Length;
use std::fmt;

/// The outline width a shape gets when it is given an outline.
pub const DEFAULT_OUTLINE_MM: f64 = 0.35;
/// The corner size a rectangle gets when it is first made round or cut.
pub const DEFAULT_CORNER_MM: f64 = 5.0;
const BLACK: Color = Color { r: 0, g: 0, b: 0 };

/// A value that all selected shapes share, or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shared<T> {
    Same(T),
    Mixed,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Props {
    /// Each object's reference point and size (outlines included); Mixed when
    /// the selected objects differ.
    pub x: Shared<Length>,
    pub y: Shared<Length>,
    pub w: Shared<Length>,
    pub h: Shared<Length>,
    /// The selection as one: reference point and size of its box. Only when
    /// more than one object is selected.
    pub whole: Option<Whole>,
    /// None = no fill.
    pub fill: Shared<Option<Color>>,
    /// None = no outline.
    pub outline: Shared<Option<Color>>,
    /// None = no outline.
    pub width: Shared<Option<Length>>,
    /// Rectangles' corners and outline corners together.
    pub corner: Shared<Join>,
    /// The rectangles' corner size (None = no rectangle selected).
    pub corner_size: Option<Shared<Length>>,
    /// The auto layout settings, when exactly one auto layout frame is selected.
    pub layout: Option<Layout>,
    /// The angle (1/1000 degree, counter-clockwise); None when something
    /// that cannot turn yet (a group or frame) is selected.
    pub angle: Option<Shared<i64>>,
    /// Every selected shape is mirrored left to right / top to bottom.
    pub flipped: (bool, bool),
    /// Each selected object's opacity (1/1000; Step 17a).
    pub opacity: Shared<u16>,
    /// The outlines' dashes, ends and place (Step 17b; of shapes with an outline).
    pub dash: Shared<document::model::Dash>,
    pub cap: Shared<document::model::Cap>,
    /// Dashes at their exact lengths (false = fitted to the corners).
    pub dash_exact: Shared<bool>,
    pub place: Shared<document::model::StrokePlace>,
    /// A closed shape with an outline is selected (Position applies).
    pub closed: bool,
    /// An open line with an outline is selected (its Ends show).
    pub open: bool,
    /// Each side's outline width (top, right, bottom, left; None = off),
    /// when every outlined shape selected is a rectangle or frame.
    pub sides: Option<[Shared<Option<Length>>; 4]>,
    /// The open lines' arrowheads at their start and end (Step 17c).
    pub arrows: [Shared<Option<document::model::Arrowhead>>; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Whole {
    pub x: Length,
    pub y: Length,
    pub w: Length,
    pub h: Length,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Change {
    /// Each object separately.
    X(Length),
    Y(Length),
    /// The bool: linked (the other side changes in proportion).
    W(Length, bool),
    H(Length, bool),
    /// The selection as one.
    WholeX(Length),
    WholeY(Length),
    WholeW(Length, bool),
    WholeH(Length, bool),
    Fill(Option<Color>),
    /// A color gives every shape an outline (0.35 mm if it had none); None removes it.
    Outline(Option<Color>),
    /// Gives every shape an outline of this width (black if it had none).
    Width(Length),
    /// Rectangles' corners (5 mm if they had no size) and outline corners.
    Corner(Join),
    /// Rectangles' corner size (Sharp rectangles become round).
    CornerSize(Length),
    /// An auto layout setting of the selected frames.
    Layout(LayoutChange),
    /// Turn each object to this angle (degrees, counter-clockwise) round
    /// the reference point of its own box.
    Angle(f64),
    /// Turn the selection as one by this angle, round the reference point
    /// of the box around it.
    WholeAngle(f64),
    /// Mirror the selection as one, left to right (true) or top to bottom;
    /// its box stays where it is.
    Flip(bool),
    /// Each selected object's opacity, in 1/1000 (0 to 1000).
    Opacity(u16),
    /// The outlines' dashes, ends, place (shapes with an outline only).
    Dash(document::model::Dash),
    Cap(document::model::Cap),
    /// Dashes at their exact lengths (true) or fitted to the corners.
    DashExact(bool),
    /// One side's outline (0 top, 1 right, 2 bottom, 3 left): off (None)
    /// or its width (rectangles and frames).
    Side(usize, Option<Length>),
    Place(document::model::StrokePlace),
    /// An open line's arrowhead at its start (0) or end (1); None = none.
    /// The size stays as it was; a new head gets the given size (else 100%).
    Arrow(usize, Option<document::model::Head>, Option<u16>),
    /// The size (percent) of the arrowheads at the chosen ends (start, end).
    ArrowSize([bool; 2], u16),
    /// The start's and end's arrowheads change places.
    SwapArrows,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LayoutChange {
    Direction(Direction),
    Columns(u32),
    Wrap(bool),
    /// Between items along a row (between columns in a grid).
    Gap(Length),
    /// Between lines (between rows in a grid).
    GapCross(Length),
    /// One side's padding: 0 top, 1 right, 2 bottom, 3 left.
    Padding(u8, Length),
    /// Where the contents sit: (left/center/right, top/middle/bottom).
    Align(ItemAlign, ItemAlign),
    AutoGap(bool),
    Width(Sizing),
    Height(Sizing),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PropError {
    /// For example the width of a vertical line.
    NoSize,
    TooSmall,
    Edit(EditError),
}

impl fmt::Display for PropError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PropError::NoSize => write!(f, "This has no size in that direction, so it cannot be stretched."),
            PropError::TooSmall => write!(f, "The size must be larger than the outline."),
            PropError::Edit(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for PropError {}

/// Every shape (not group) in the selection, inside groups too.
fn shapes<'a>(objects: impl Iterator<Item = &'a Object>) -> Vec<&'a Object> {
    fn collect<'a>(o: &'a Object, out: &mut Vec<&'a Object>) {
        match &o.kind {
            ObjectKind::Group(g) => g.children.iter().for_each(|c| collect(c, out)),
            _ => out.push(o),
        }
    }
    let mut out = Vec::new();
    for object in objects {
        collect(object, &mut out);
    }
    out
}

/// A frame counts as a shape here: its own fill, outline and corners.
fn style_of(o: &Object) -> Option<&Style> {
    match &o.kind {
        ObjectKind::Rect(b) | ObjectKind::Ellipse(b) => Some(&b.style),
        ObjectKind::Path(p) => Some(&p.style),
        ObjectKind::Frame(f) => Some(&f.style),
        // Text has character styles instead (Step 12e).
        ObjectKind::Group(_) | ObjectKind::Text(_) => None,
    }
}

fn style_of_mut(o: &mut Object) -> Option<&mut Style> {
    match &mut o.kind {
        ObjectKind::Rect(b) | ObjectKind::Ellipse(b) => Some(&mut b.style),
        ObjectKind::Path(p) => Some(&mut p.style),
        ObjectKind::Frame(f) => Some(&mut f.style),
        ObjectKind::Group(_) | ObjectKind::Text(_) => None,
    }
}

fn shared<T: PartialEq + Copy>(values: impl Iterator<Item = T>, empty: T) -> Shared<T> {
    let mut first = None;
    for v in values {
        match first {
            None => first = Some(v),
            Some(f) if f != v => return Shared::Mixed,
            _ => {}
        }
    }
    Shared::Same(first.unwrap_or(empty))
}

/// The selection's values, or None if nothing (that has a size) is selected.
pub fn read(doc: &Document, ids: &[Id], reference: RefPoint) -> Option<Props> {
    let objects: Vec<&Object> = ids.iter().filter_map(|id| doc.find_object(*id)).collect();
    let all = hit::bounds_of_all(objects.iter().copied())?;
    // Each object's own numbers: a turned object's own size and the
    // reference point of its turned box.
    let anchors: Vec<(Length, Length)> = objects.iter().filter_map(|o| crate::rotate::anchor(o, reference)).collect();
    let sizes: Vec<(Length, Length)> = objects.iter().filter_map(|o| crate::rotate::own_size(o)).collect();
    let (wx, wy) = reference.of(&all);
    let shapes = shapes(objects.iter().copied());
    let styles: Vec<&Style> = shapes.iter().filter_map(|o| style_of(o)).collect();
    // Rectangles and frames have a corner size.
    let corner_sizes: Vec<Length> = shapes
        .iter()
        .filter_map(|o| match &o.kind {
            ObjectKind::Rect(b) => Some(b.corner.size),
            ObjectKind::Frame(f) => Some(f.corner.size),
            _ => None,
        })
        .collect();
    let corners = shapes.iter().filter_map(|o| match &o.kind {
        ObjectKind::Rect(b) if !b.corner.is_sharp() => Some(b.corner.kind),
        ObjectKind::Frame(f) if !f.corner.is_sharp() => Some(f.corner.kind),
        ObjectKind::Rect(b) => Some(b.style.stroke.map_or(Join::Sharp, |k| k.join)),
        ObjectKind::Path(p) => p.style.stroke.map(|k| k.join),
        _ => None,
    });
    Some(Props {
        x: shared(anchors.iter().map(|a| a.0), wx),
        y: shared(anchors.iter().map(|a| a.1), wy),
        w: shared(sizes.iter().map(|s| s.0), all.width()),
        h: shared(sizes.iter().map(|s| s.1), all.height()),
        whole: (objects.len() > 1).then_some(Whole {
            x: wx,
            y: wy,
            w: all.width(),
            h: all.height(),
        }),
        fill: shared(styles.iter().map(|s| s.fill), None),
        outline: shared(styles.iter().map(|s| s.stroke.map(|k| k.color)), None),
        width: shared(styles.iter().map(|s| s.stroke.map(|k| k.width)), None),
        corner: shared(corners, Join::Sharp),
        corner_size: (!corner_sizes.is_empty())
            .then(|| shared(corner_sizes.iter().copied(), Length::default())),
        layout: match objects.as_slice() {
            [o] => match &o.kind {
                ObjectKind::Frame(f) => f.layout,
                _ => None,
            },
            _ => None,
        },
        angle: crate::rotate::angles(objects.iter().copied()).map(|a| shared(a.into_iter(), 0)),
        opacity: shared(objects.iter().map(|o| o.opacity.min(document::model::FULL_OPACITY)), document::model::FULL_OPACITY),
        dash: shared(styles.iter().filter_map(|s| s.stroke.map(|k| k.dash)), Default::default()),
        cap: shared(styles.iter().filter_map(|s| s.stroke.map(|k| k.cap)), Default::default()),
        dash_exact: shared(styles.iter().filter_map(|s| s.stroke.map(|k| k.dash_exact)), false),
        place: shared(styles.iter().filter_map(|s| s.stroke.map(|k| k.place)), Default::default()),
        closed: shapes.iter().any(|o| {
            style_of(o).is_some_and(|s| s.stroke.is_some())
                && document::bounds::outline_of(&o.kind).is_some_and(|(seg, _)| document::model::is_closed(&seg))
        }),
        open: shapes.iter().any(|o| {
            style_of(o).is_some_and(|s| s.stroke.is_some())
                && document::bounds::outline_of(&o.kind).is_some_and(|(seg, _)| !document::model::is_closed(&seg))
        }),
        arrows: {
            let lines: Vec<document::model::Stroke> = shapes
                .iter()
                .filter(|o| document::bounds::outline_of(&o.kind).is_some_and(|(seg, _)| !document::model::is_closed(&seg)))
                .filter_map(|o| style_of(o).and_then(|s| s.stroke))
                .collect();
            [shared(lines.iter().map(|k| k.start_arrow), None), shared(lines.iter().map(|k| k.end_arrow), None)]
        },
        sides: {
            let outlined: Vec<&&Object> = shapes.iter().filter(|o| style_of(o).is_some_and(|s| s.stroke.is_some())).collect();
            let boxes = !outlined.is_empty() && outlined.iter().all(|o| document::model::box_corner(&o.kind).is_some());
            let widths = |i: usize| shared(outlined.iter().filter_map(|o| style_of(o).and_then(|s| s.stroke)).map(|k| k.side_widths()[i]), None);
            boxes.then(|| [widths(0), widths(1), widths(2), widths(3)])
        },
        flipped: crate::rotate::flips(objects.iter().copied()).map_or((false, false), |f| {
            (!f.is_empty() && f.iter().all(|f| f.0), !f.is_empty() && f.iter().all(|f| f.1))
        }),
    })
}

/// An open line's outline (arrowheads apply only to open lines).
fn line_stroke(o: &mut Object) -> Option<&mut document::model::Stroke> {
    let open = document::bounds::outline_of(&o.kind).is_some_and(|(seg, _)| !document::model::is_closed(&seg));
    if !open {
        return None;
    }
    style_of_mut(o).and_then(|s| s.stroke.as_mut())
}

/// Make the change, as one undo step. Returns false if nothing changed.
pub fn apply(
    doc: &mut Document,
    history: &mut History,
    ids: &[Id],
    reference: RefPoint,
    change: Change,
) -> Result<bool, PropError> {
    if read(doc, ids, reference).is_none() {
        return Ok(false);
    }
    // Auto layout frames whose size follows their contents: a new width,
    // gap or padding can change the other side as well.
    let resizes = matches!(change, Change::W(..) | Change::H(..) | Change::WholeW(..) | Change::WholeH(..) | Change::Layout(_));
    let frames: Vec<(Id, (Length, Length))> = ids
        .iter()
        .filter_map(|id| doc.find_object(*id))
        .filter(|o| resizes && matches!(&o.kind, ObjectKind::Frame(f) if f.layout.is_some()))
        .filter_map(|o| Some((o.id, crate::rotate::anchor(o, reference)?)))
        .collect();
    let whole = matches!(change, Change::WholeW(..) | Change::WholeH(..)) && ids.len() > 1;
    let command = match change {
        Change::X(v) => on_copy(doc, ids, true, |d, set| place(d, set, reference, true, v))?,
        Change::Y(v) => on_copy(doc, ids, true, |d, set| place(d, set, reference, false, v))?,
        Change::Angle(degrees) => {
            let mut commands = Vec::new();
            for id in ids {
                let Some(o) = doc.find_object(*id) else { continue };
                if let Some(t) = crate::rotate::turned_to(o, reference, degrees) {
                    if &t != o {
                        commands.push(Command::Replace { object: t });
                    }
                }
            }
            Command::Batch(commands)
        }
        Change::WholeAngle(degrees) => {
            let objects: Vec<Object> = ids.iter().filter_map(|id| doc.find_object(*id).cloned()).collect();
            // The selection as a whole has no angle of its own: the field
            // always shows 0 and a typed angle turns everything by it.
            let delta = match crate::rotate::angles(objects.iter()) {
                Some(_) => document::turn::Turn::default().with_degrees(degrees).angle,
                None => 0,
            };
            Command::Batch(
                crate::rotate::turned_all(&objects, reference, delta)
                    .into_iter()
                    .zip(&objects)
                    .filter(|(new, old)| new != *old)
                    .map(|(object, _)| Command::Replace { object })
                    .collect(),
            )
        }
        Change::Opacity(v) => {
            let v = v.min(document::model::FULL_OPACITY);
            Command::Batch(
                ids.iter()
                    .filter_map(|id| doc.find_object(*id))
                    .filter(|o| o.opacity != v)
                    .map(|o| Command::Replace { object: document::model::Object { opacity: v, ..o.clone() } })
                    .collect(),
            )
        }
        Change::Flip(horizontal) => {
            let objects: Vec<Object> = ids.iter().filter_map(|id| doc.find_object(*id).cloned()).collect();
            Command::Batch(
                crate::rotate::mirrored_all(&objects, horizontal)
                    .into_iter()
                    .zip(&objects)
                    .filter(|(new, old)| new != *old)
                    .map(|(object, _)| Command::Replace { object })
                    .collect(),
            )
        }
        Change::W(v, linked) => on_copy(doc, ids, true, |d, set| size_to(d, set, reference, true, v, linked))?,
        Change::H(v, linked) => on_copy(doc, ids, true, |d, set| size_to(d, set, reference, false, v, linked))?,
        Change::WholeX(v) => on_copy(doc, ids, false, |d, set| place(d, set, reference, true, v))?,
        Change::WholeY(v) => on_copy(doc, ids, false, |d, set| place(d, set, reference, false, v))?,
        Change::WholeW(v, linked) => on_copy(doc, ids, false, |d, set| size_to(d, set, reference, true, v, linked))?,
        Change::WholeH(v, linked) => on_copy(doc, ids, false, |d, set| size_to(d, set, reference, false, v, linked))?,
        Change::Fill(fill) => restyle(doc, ids, |o| {
            if let Some(s) = style_of_mut(o) {
                s.fill = fill;
            }
        }),
        Change::Outline(color) => restyle(doc, ids, |o| {
            if let Some(s) = style_of_mut(o) {
                // Changing the color keeps the rest of the outline's look.
                let old = s.stroke.unwrap_or(Stroke { width: Length::from_mm(DEFAULT_OUTLINE_MM), ..Default::default() });
                s.stroke = color.map(|color| Stroke { color, ..old });
            }
        }),
        Change::Dash(dash) => restyle(doc, ids, |o| {
            if let Some(Some(k)) = style_of_mut(o).map(|s| s.stroke.as_mut()) {
                k.dash = dash;
                // Ready-made patterns are always fitted to the corners
                // (exact lengths are for own lengths only).
                if !matches!(dash, document::model::Dash::Own { .. }) {
                    k.dash_exact = false;
                }
            }
        }),
        Change::DashExact(exact) => restyle(doc, ids, |o| {
            if let Some(Some(k)) = style_of_mut(o).map(|s| s.stroke.as_mut()) {
                k.dash_exact = exact;
            }
        }),
        Change::Cap(cap) => restyle(doc, ids, |o| {
            if let Some(Some(k)) = style_of_mut(o).map(|s| s.stroke.as_mut()) {
                k.cap = cap;
            }
        }),
        Change::Arrow(end, head, size) => restyle(doc, ids, |o| {
            if let Some(k) = line_stroke(o) {
                let slot = if end == 0 { &mut k.start_arrow } else { &mut k.end_arrow };
                let size = slot.map(|a| a.size).or(size).unwrap_or(100);
                *slot = head.map(|head| document::model::Arrowhead { head, size });
            }
        }),
        Change::ArrowSize(ends, size) => restyle(doc, ids, |o| {
            if let Some(k) = line_stroke(o) {
                let size = size.clamp(document::model::Arrowhead::MIN_SIZE, document::model::Arrowhead::MAX_SIZE);
                for (on, slot) in ends.into_iter().zip([&mut k.start_arrow, &mut k.end_arrow]) {
                    if let (true, Some(a)) = (on, slot.as_mut()) {
                        a.size = size;
                    }
                }
            }
        }),
        Change::SwapArrows => restyle(doc, ids, |o| {
            if let Some(k) = line_stroke(o) {
                std::mem::swap(&mut k.start_arrow, &mut k.end_arrow);
            }
        }),
        Change::Place(place) => restyle(doc, ids, |o| {
            if let Some(Some(k)) = style_of_mut(o).map(|s| s.stroke.as_mut()) {
                k.place = place;
            }
        }),
        Change::Width(width) => restyle(doc, ids, |o| {
            if let Some(s) = style_of_mut(o) {
                let old = s.stroke.unwrap_or(Stroke { color: BLACK, ..Default::default() });
                let mut k = Stroke { width, ..old };
                // Sides that are on all take the new width.
                if let Some(sides) = old.sides {
                    k.set_sides(sides.all().map(|w| w.map(|_| width)));
                }
                s.stroke = Some(k);
            }
        }),
        Change::Side(i, width) => restyle(doc, ids, |o| {
            if document::model::box_corner(&o.kind).is_none() {
                return;
            }
            if let Some(Some(k)) = style_of_mut(o).map(|s| s.stroke.as_mut()) {
                let mut sides = k.side_widths();
                sides[i.min(3)] = width;
                k.set_sides(sides);
            }
        }),
        Change::Corner(kind) => restyle(doc, ids, |o| {
            let corner = match &mut o.kind {
                ObjectKind::Rect(b) => Some(&mut b.corner),
                ObjectKind::Frame(f) => Some(&mut f.corner),
                _ => None,
            };
            if let Some(c) = corner {
                c.kind = kind;
                if kind != Join::Sharp && c.size.units() <= 0 {
                    c.size = Length::from_mm(DEFAULT_CORNER_MM);
                }
            }
            if let Some(Some(k)) = style_of_mut(o).map(|s| s.stroke.as_mut()) {
                k.join = kind;
            }
        }),
        Change::CornerSize(size) => restyle(doc, ids, |o| {
            let corner = match &mut o.kind {
                ObjectKind::Rect(b) => Some(&mut b.corner),
                ObjectKind::Frame(f) => Some(&mut f.corner),
                _ => None,
            };
            if let Some(c) = corner {
                c.size = Length::from_units(size.units().max(0));
                if c.kind == Join::Sharp && size.units() > 0 {
                    c.kind = Join::Round;
                }
            }
        }),
        Change::Layout(c) => restyle(doc, ids, |o| {
            if let ObjectKind::Frame(f) = &mut o.kind {
                let count = f.children.len();
                if let Some(l) = &mut f.layout {
                    match c {
                        LayoutChange::Direction(d) => {
                            l.direction = match d {
                                // A new grid: about as many columns as rows.
                                Direction::Grid { .. } if !matches!(l.direction, Direction::Grid { .. }) => {
                                    Direction::Grid { columns: ((count as f64).sqrt().ceil() as u32).max(1) }
                                }
                                other => other,
                            }
                        }
                        LayoutChange::Columns(n) => {
                            if let Direction::Grid { columns } = &mut l.direction {
                                *columns = n.max(1);
                            }
                        }
                        LayoutChange::Wrap(w) => l.wrap = w,
                        // Typing a gap means: use this gap, not Auto.
                        // Gaps may be negative: the items then overlap.
                        LayoutChange::Gap(g) => {
                            l.gap = g;
                            l.auto_gap = false;
                        }
                        LayoutChange::GapCross(g) => {
                            l.gap_cross = g;
                            l.auto_gap = false;
                        }
                        LayoutChange::Padding(side, p) => {
                            let p = p.max(Length::default());
                            match side {
                                0 => l.padding.top = p,
                                1 => l.padding.right = p,
                                2 => l.padding.bottom = p,
                                _ => l.padding.left = p,
                            }
                        }
                        LayoutChange::Align(x, y) => (l.align_x, l.align_y) = (x, y),
                        LayoutChange::AutoGap(a) => l.auto_gap = a,
                        // A side along the row becoming fixed or fill: Auto gaps.
                        LayoutChange::Width(w) => {
                            l.width = w;
                            if w != Sizing::Hug && !matches!(l.direction, Direction::Column) {
                                l.auto_gap = true;
                            }
                        }
                        LayoutChange::Height(h) => {
                            l.height = h;
                            if h != Sizing::Hug && !matches!(l.direction, Direction::Row) {
                                l.auto_gap = true;
                            }
                        }
                    }
                }
            }
        }),
    };
    if let Command::Batch(list) = &command {
        if list.is_empty() {
            return Ok(false);
        }
    }
    history.execute(doc, command).map_err(PropError::Edit)?;
    // They keep their reference point (several as one: placed already).
    if !whole {
        let back: Vec<Command> = frames
            .into_iter()
            .filter_map(|(id, was)| {
                let now = crate::rotate::anchor(doc.find_object(id)?, reference)?;
                let (dx, dy) = (was.0 - now.0, was.1 - now.1);
                // (Not the rounding of a turned box.)
                let moved = dx.units().abs().max(dy.units().abs()) > 2 && crate::reorder::layout_parent(doc, id).is_none();
                moved.then_some(Command::Move { ids: vec![id], dx, dy })
            })
            .collect();
        if !back.is_empty() {
            history.execute_joined(doc, Command::Batch(back)).map_err(PropError::Edit)?;
        }
    }
    Ok(true)
}

/// Make a change on a copy of the document, then replace the selected objects
/// with their changed versions (one undo step). `each`: the change is made for
/// every object on its own; otherwise once for all of them together.
fn on_copy(
    doc: &Document,
    ids: &[Id],
    each: bool,
    change: impl Fn(&mut Document, &[Id]) -> Result<(), PropError>,
) -> Result<Command, PropError> {
    let mut copy = doc.clone();
    if each {
        for id in ids {
            change(&mut copy, std::slice::from_ref(id))?;
        }
    } else {
        change(&mut copy, ids)?;
    }
    let commands = ids
        .iter()
        .filter_map(|id| {
            let new = copy.find_object(*id)?;
            (Some(new) != doc.find_object(*id)).then(|| Command::Replace { object: new.clone() })
        })
        .collect();
    Ok(Command::Batch(commands))
}

/// Move the objects (as one) so their reference point is at `value`.
fn place(doc: &mut Document, ids: &[Id], reference: RefPoint, horizontal: bool, value: Length) -> Result<(), PropError> {
    // One object: the reference point of its own (turned) box.
    let point = match ids {
        [id] => doc.find_object(*id).and_then(|o| crate::rotate::anchor(o, reference)),
        _ => hit::bounds_of_all(ids.iter().filter_map(|id| doc.find_object(*id))).map(|b| reference.of(&b)),
    };
    let Some(point) = point else {
        return Ok(());
    };
    let now = pick_axis(point, horizontal);
    let d = value - now;
    let zero = Length::default();
    let (dx, dy) = if horizontal { (d, zero) } else { (zero, d) };
    if d != zero {
        Command::Move { ids: ids.to_vec(), dx, dy }.apply(doc).map_err(PropError::Edit)?;
    }
    Ok(())
}

/// Resize the objects (as one) to `value` along one axis; linked: the other
/// axis in the same proportion.
fn size_to(
    doc: &mut Document,
    ids: &[Id],
    reference: RefPoint,
    horizontal: bool,
    value: Length,
    linked: bool,
) -> Result<(), PropError> {
    // One object: its own size (upright, even when turned).
    let size = match ids {
        [id] => doc.find_object(*id).and_then(crate::rotate::own_size),
        _ => hit::bounds_of_all(ids.iter().filter_map(|id| doc.find_object(*id))).map(|b| (b.width(), b.height())),
    };
    let Some((w, h)) = size else {
        return Ok(());
    };
    let (old, other) = if horizontal { (w, h) } else { (h, w) };
    if value != old {
        resize(doc, ids, reference, horizontal, value)?.apply(doc).map_err(PropError::Edit)?;
    }
    if linked && old.units() > 0 && other.units() > 0 {
        let scaled_other = Length::from_units(
            (other.units() as f64 * value.units() as f64 / old.units() as f64).round() as i64,
        );
        if scaled_other != other {
            resize(doc, ids, reference, !horizontal, scaled_other)?
                .apply(doc)
                .map_err(PropError::Edit)?;
            // Sharp outline corners: the other side's change may have moved
            // the typed size a little; it stays exact.
            resize(doc, ids, reference, horizontal, value)?.apply(doc).map_err(PropError::Edit)?;
        }
    }
    Ok(())
}

/// Copies of the selected objects with every shape changed by `f`; only the
/// objects that actually change are replaced.
fn restyle(doc: &Document, ids: &[Id], f: impl Fn(&mut Object)) -> Command {
    let mut commands = Vec::new();
    for id in ids {
        let Some(original) = doc.find_object(*id) else { continue };
        let mut copy = original.clone();
        each_shape_mut(&mut copy, &f);
        if &copy != original {
            commands.push(Command::Replace { object: copy });
        }
    }
    Command::Batch(commands)
}

fn each_shape_mut(o: &mut Object, f: &impl Fn(&mut Object)) {
    if let ObjectKind::Group(g) = &mut o.kind {
        for child in &mut g.children {
            each_shape_mut(child, f);
        }
    } else {
        f(o);
    }
}

/// Resize the whole selection along one axis so its outer size (outlines
/// included) becomes `size`, keeping the reference point where it is.
fn resize(doc: &Document, ids: &[Id], reference: RefPoint, horizontal: bool, size: Length) -> Result<Command, PropError> {
    let originals: Vec<Object> = ids.iter().filter_map(|id| doc.find_object(*id).cloned()).collect();
    let scaled = resized(&originals, reference, horizontal, size)?;
    Ok(Command::Batch(
        scaled.into_iter().map(|object| Command::Replace { object }).collect(),
    ))
}

/// Copies of `originals`, resized as one along one axis so their outer size
/// (outlines included) is exactly `size`, with the reference point kept where
/// it was. Used by the panel and by the resize handles.
pub fn resized(originals: &[Object], reference: RefPoint, horizontal: bool, size: Length) -> Result<Vec<Object>, PropError> {
    // One turned shape: along its OWN sides (its own size).
    if let [one] = originals {
        if crate::rotate::own(one).is_some() {
            return crate::rotate::resized_turned(one, reference, horizontal, size).map(|o| vec![o]);
        }
    }
    let outer = hit::bounds_of_all(originals.iter()).ok_or(PropError::NoSize)?;
    let geometry = originals
        .iter()
        .filter_map(|o| hit::geometry_bounds(&o.kind))
        .reduce(Bounds::union)
        .ok_or(PropError::NoSize)?;
    let along = |b: &Bounds| if horizontal { (b.left, b.right) } else { (b.top, b.bottom) };
    let (g_lo, g_hi) = along(&geometry);
    let (o_lo, o_hi) = along(&outer);
    let g_size = (g_hi - g_lo).units();
    let extra = (o_hi - o_lo).units() - g_size; // what the outlines add
    if g_size == 0 {
        return Err(PropError::NoSize);
    }
    let target = size.units() - extra;
    if target <= 0 {
        return Err(PropError::TooSmall);
    }
    let old_ref = pick_axis(reference.of(&outer), horizontal);

    // Scale around the geometry's low edge, and correct until the outer size is
    // exact (sharp outline corners grow a little when a shape gets thinner, so
    // one guess is not always exact); then move everything so the reference
    // point is back where it was.
    let mut factor = target as f64 / g_size as f64;
    let mut scaled = scale_all(originals, horizontal, g_lo, factor);
    for _ in 0..8 {
        let Some(b) = hit::bounds_of_all(scaled.iter()) else { break };
        let (lo, hi) = along(&b);
        let error = size.units() - (hi - lo).units();
        if error == 0 {
            break;
        }
        factor += error as f64 / g_size as f64;
        scaled = scale_all(originals, horizontal, g_lo, factor);
    }
    let new_outer = hit::bounds_of_all(scaled.iter()).ok_or(PropError::NoSize)?;
    let shift = old_ref - pick_axis(reference.of(&new_outer), horizontal);
    // Sharp outline corners change the size across a little too: the
    // reference point stays there as well.
    let across = pick_axis(reference.of(&outer), !horizontal) - pick_axis(reference.of(&new_outer), !horizontal);
    for o in &mut scaled {
        translate(o, horizontal, shift);
        translate(o, !horizontal, across);
    }
    Ok(scaled)
}

fn pick_axis(p: (Length, Length), horizontal: bool) -> Length {
    if horizontal { p.0 } else { p.1 }
}

fn scale_all(objects: &[Object], horizontal: bool, origin: Length, factor: f64) -> Vec<Object> {
    objects
        .iter()
        .map(|o| {
            let mut copy = o.clone();
            scale(&mut copy, horizontal, origin, factor);
            copy
        })
        .collect()
}

/// v -> origin + (v - origin) * factor, rounded to the nearest unit.
fn scaled(v: Length, origin: Length, factor: f64) -> Length {
    origin + Length::from_units(((v - origin).units() as f64 * factor).round() as i64)
}

/// Stretch an object (and everything inside it) along one page axis.
pub fn scale_object(o: &mut Object, horizontal: bool, origin: Length, factor: f64) {
    scale(o, horizontal, origin, factor);
}

fn scale(o: &mut Object, horizontal: bool, origin: Length, factor: f64) {
    if crate::rotate::own(o).is_some() {
        return crate::rotate::scale_turned(o, horizontal, origin, factor);
    }
    let point = |p: &mut Point| {
        if horizontal {
            p.x = scaled(p.x, origin, factor);
        } else {
            p.y = scaled(p.y, origin, factor);
        }
    };
    match &mut o.kind {
        ObjectKind::Group(g) => {
            for child in &mut g.children {
                scale(child, horizontal, origin, factor);
            }
        }
        // A frame's box gets the new size. With auto layout its contents are
        // placed again by the layout (and that side becomes a fixed size);
        // without, they are scaled like a group's.
        ObjectKind::Frame(f) => {
            let mut b = f.as_box();
            scale_box(&mut b, horizontal, origin, factor);
            (f.x, f.y, f.width, f.height) = (b.x, b.y, b.width, b.height);
            match &mut f.layout {
                Some(layout) => {
                    if horizontal {
                        layout.width = document::model::Sizing::Fixed;
                    } else {
                        layout.height = document::model::Sizing::Fixed;
                    }
                    // Stretched along its row (or column, or a grid): the
                    // items spread edge to edge with equal gaps.
                    let along = match layout.direction {
                        Direction::Row => horizontal,
                        Direction::Column => !horizontal,
                        Direction::Grid { .. } => true,
                    };
                    if along {
                        layout.auto_gap = true;
                    }
                }
                None => {
                    for child in &mut f.children {
                        scale(child, horizontal, origin, factor);
                    }
                }
            }
        }
        ObjectKind::Rect(b) | ObjectKind::Ellipse(b) => scale_box(b, horizontal, origin, factor),
        ObjectKind::Path(p) => each_point(&mut p.segments, point),
        // A text frame gets the new box and its text keeps its size; any
        // resize makes it a fixed box (owner's rule, 23 Nov 2026), so it can
        // be dragged on from there.
        ObjectKind::Text(t) => {
            let (pos, len) = if horizontal { (&mut t.x, &mut t.width) } else { (&mut t.y, &mut t.height) };
            let start = scaled(*pos, origin, factor);
            let end = scaled(*pos + *len, origin, factor);
            *pos = start;
            *len = end - start;
            t.sizing = document::text::TextSizing::Fixed;
        }
    }
}

fn scale_box(b: &mut BoxShape, horizontal: bool, origin: Length, factor: f64) {
    let (pos, len) = if horizontal { (&mut b.x, &mut b.width) } else { (&mut b.y, &mut b.height) };
    let start = scaled(*pos, origin, factor);
    let end = scaled(*pos + *len, origin, factor);
    *pos = start;
    *len = end - start;
}

/// Move an object (and everything inside it) by a distance.
pub fn translate_object(o: &mut Object, dx: Length, dy: Length) {
    translate(o, true, dx);
    translate(o, false, dy);
}

fn translate(o: &mut Object, horizontal: bool, by: Length) {
    let shift = |v: &mut Length| *v = *v + by;
    match &mut o.kind {
        ObjectKind::Group(g) => {
            for child in &mut g.children {
                translate(child, horizontal, by);
            }
        }
        ObjectKind::Frame(f) => {
            if horizontal { shift(&mut f.x) } else { shift(&mut f.y) }
            for child in &mut f.children {
                translate(child, horizontal, by);
            }
        }
        ObjectKind::Rect(b) | ObjectKind::Ellipse(b) => {
            if horizontal { shift(&mut b.x) } else { shift(&mut b.y) }
        }
        ObjectKind::Text(t) => {
            if horizontal { shift(&mut t.x) } else { shift(&mut t.y) }
        }
        ObjectKind::Path(p) => each_point(&mut p.segments, |pt| {
            if horizontal { shift(&mut pt.x) } else { shift(&mut pt.y) }
        }),
    }
}

fn each_point(segments: &mut [Segment], mut f: impl FnMut(&mut Point)) {
    for s in segments {
        match s {
            Segment::Move { to } | Segment::Line { to } => f(to),
            Segment::Curve { c1, c2, to } => {
                f(c1);
                f(c2);
                f(to);
            }
            Segment::Close => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mm(v: f64) -> Length {
        Length::from_mm(v)
    }

    /// Sample page: [rect, group(ellipse, triangle), curve].
    fn setup() -> (Document, Vec<Id>, History) {
        let doc = Document::sample();
        let o = &doc.pages[0].objects;
        let ids = vec![o[0].id, o[1].id, o[1].children()[0].id, o[1].children()[1].id, o[2].id];
        (doc, ids, History::new())
    }

    fn outer(doc: &Document, id: Id) -> Bounds {
        hit::bounds(doc.find_object(id).unwrap()).unwrap()
    }

    fn change(doc: &mut Document, h: &mut History, ids: &[Id], r: RefPoint, c: Change) -> bool {
        apply(doc, h, ids, r, c).unwrap()
    }

    #[test]
    fn reading_one_shape() {
        let (doc, ids, _) = setup();
        let p = read(&doc, &[ids[0]], RefPoint::TopLeft).unwrap();
        assert_eq!((p.x, p.y, p.w, p.h), (Shared::Same(mm(20.0)), Shared::Same(mm(217.0)), Shared::Same(mm(100.0)), Shared::Same(mm(50.0))));
        assert_eq!(p.whole, None, "only for several objects");
        assert_eq!(p.fill, Shared::Same(Some(Color { r: 40, g: 90, b: 200 })));
        assert_eq!(p.outline, Shared::Same(None));
        assert_eq!(p.corner_size, Some(Shared::Same(mm(0.0))));
        let p = read(&doc, &[ids[0]], RefPoint::Center).unwrap();
        assert_eq!((p.x, p.y), (Shared::Same(mm(70.0)), Shared::Same(mm(242.0))));
    }

    #[test]
    fn several_objects_show_mixed_and_a_whole() {
        let (doc, ids, _) = setup();
        let p = read(&doc, &[ids[0], ids[1]], RefPoint::TopLeft).unwrap();
        assert_eq!(p.x, Shared::Mixed);
        let whole = p.whole.unwrap();
        assert_eq!((whole.x, whole.y), (mm(20.0), outer(&doc, ids[1]).top));
        let p = read(&doc, &[ids[1]], RefPoint::TopLeft).unwrap();
        assert_eq!(p.fill, Shared::Mixed, "orange ellipse, green triangle");
        assert!(read(&doc, &[], RefPoint::TopLeft).is_none());
    }

    #[test]
    fn x_applies_to_each_object_and_lines_them_up() {
        let (mut doc, ids, mut h) = setup();
        let both = [ids[0], ids[4]];
        change(&mut doc, &mut h, &both, RefPoint::TopLeft, Change::X(mm(50.0)));
        assert_eq!(outer(&doc, ids[0]).left, mm(50.0));
        assert_eq!(outer(&doc, ids[4]).left, mm(50.0));
        h.undo(&mut doc).unwrap();
        assert_eq!(outer(&doc, ids[0]).left, mm(20.0), "one undo step");
    }

    #[test]
    fn whole_x_moves_the_selection_as_one() {
        let (mut doc, ids, mut h) = setup();
        let both = [ids[0], ids[4]];
        let gap = outer(&doc, ids[4]).left - outer(&doc, ids[0]).left;
        change(&mut doc, &mut h, &both, RefPoint::TopLeft, Change::WholeX(mm(30.0)));
        let whole = read(&doc, &both, RefPoint::TopLeft).unwrap().whole.unwrap();
        assert_eq!(whole.x, mm(30.0));
        assert_eq!(outer(&doc, ids[4]).left - outer(&doc, ids[0]).left, gap, "kept apart");
    }

    #[test]
    fn w_gives_each_object_exactly_that_size() {
        let (mut doc, ids, mut h) = setup();
        change(&mut doc, &mut h, &[ids[0]], RefPoint::TopLeft, Change::W(mm(33.3333), false));
        let b = outer(&doc, ids[0]);
        assert_eq!((b.left, b.width()), (mm(20.0), mm(33.3333)));
        change(&mut doc, &mut h, &[ids[0]], RefPoint::Right, Change::W(mm(50.0), false));
        let b = outer(&doc, ids[0]);
        assert_eq!((b.right, b.width()), (mm(53.3333), mm(50.0)));
        // Two objects: both get the size, each keeping its own left edge.
        let (left0, left4) = (outer(&doc, ids[0]).left, outer(&doc, ids[4]).left);
        change(&mut doc, &mut h, &[ids[0], ids[4]], RefPoint::TopLeft, Change::W(mm(40.0), false));
        assert_eq!((outer(&doc, ids[0]).width(), outer(&doc, ids[0]).left), (mm(40.0), left0));
        assert_eq!((outer(&doc, ids[4]).width(), outer(&doc, ids[4]).left), (mm(40.0), left4));
    }

    #[test]
    fn linked_size_keeps_the_proportion() {
        let (mut doc, ids, mut h) = setup();
        change(&mut doc, &mut h, &[ids[0]], RefPoint::TopLeft, Change::W(mm(50.0), true));
        let b = outer(&doc, ids[0]);
        assert_eq!((b.width(), b.height()), (mm(50.0), mm(25.0)));
    }

    #[test]
    fn the_outline_counts_in_the_typed_size() {
        let (mut doc, ids, mut h) = setup();
        change(&mut doc, &mut h, &[ids[0]], RefPoint::TopLeft, Change::Width(mm(1.0)));
        assert_eq!(outer(&doc, ids[0]).width(), mm(101.0));
        change(&mut doc, &mut h, &[ids[0]], RefPoint::TopLeft, Change::W(mm(60.0), false));
        let b = outer(&doc, ids[0]);
        assert_eq!((b.left, b.width()), (mm(19.5), mm(60.0)), "outline included, left edge kept");
    }

    #[test]
    fn whole_w_resizes_a_selection_as_one_group() {
        let (mut doc, ids, mut h) = setup();
        let sel = [ids[0], ids[4]];
        let before = read(&doc, &sel, RefPoint::TopLeft).unwrap().whole.unwrap();
        change(&mut doc, &mut h, &sel, RefPoint::TopLeft, Change::WholeW(mm(80.0), false));
        let after = read(&doc, &sel, RefPoint::TopLeft).unwrap().whole.unwrap();
        assert_eq!((after.x, after.w), (before.x, mm(80.0)));
    }

    #[test]
    fn a_group_counts_as_one_object() {
        let (mut doc, ids, mut h) = setup();
        let before = outer(&doc, ids[1]);
        change(&mut doc, &mut h, &[ids[1]], RefPoint::TopLeft, Change::W(mm(80.0), false));
        let after = outer(&doc, ids[1]);
        assert_eq!((after.left, after.width()), (before.left, mm(80.0)));
        assert!(outer(&doc, ids[2]).width() < mm(41.0), "its ellipse shrank with it");
    }

    #[test]
    fn a_change_is_one_undo_step() {
        let (mut doc, ids, mut h) = setup();
        let start = doc.clone();
        let red = Color { r: 255, g: 0, b: 0 };
        change(&mut doc, &mut h, &[ids[0], ids[1]], RefPoint::TopLeft, Change::Fill(Some(red)));
        assert_eq!(read(&doc, &[ids[0], ids[1]], RefPoint::TopLeft).unwrap().fill, Shared::Same(Some(red)));
        h.undo(&mut doc).unwrap();
        assert_eq!(doc, start);
    }

    #[test]
    fn outlines_can_be_added_and_removed() {
        let (mut doc, ids, mut h) = setup();
        let r = [ids[0]];
        change(&mut doc, &mut h, &r, RefPoint::TopLeft, Change::Outline(Some(BLACK)));
        assert_eq!(read(&doc, &r, RefPoint::TopLeft).unwrap().width, Shared::Same(Some(mm(0.35))));
        change(&mut doc, &mut h, &r, RefPoint::TopLeft, Change::Outline(None));
        assert_eq!(read(&doc, &r, RefPoint::TopLeft).unwrap().outline, Shared::Same(None));
    }

    #[test]
    fn corners_round_rectangles_and_outline_corners() {
        let (mut doc, ids, mut h) = setup();
        // The rectangle (no outline) and the triangle (with an outline).
        let sel = [ids[0], ids[3]];
        change(&mut doc, &mut h, &sel, RefPoint::TopLeft, Change::Corner(Join::Round));
        let p = read(&doc, &sel, RefPoint::TopLeft).unwrap();
        assert_eq!(p.corner, Shared::Same(Join::Round));
        assert_eq!(p.corner_size, Some(Shared::Same(mm(5.0))), "default size");
        change(&mut doc, &mut h, &sel, RefPoint::TopLeft, Change::CornerSize(mm(8.0)));
        let ObjectKind::Rect(b) = &doc.find_object(ids[0]).unwrap().kind else { panic!() };
        assert_eq!((b.corner.kind, b.corner.size), (Join::Round, mm(8.0)));
        let ObjectKind::Path(t) = &doc.find_object(ids[3]).unwrap().kind else { panic!() };
        assert_eq!(t.style.stroke.unwrap().join, Join::Round);
    }

    #[test]
    fn a_flat_line_has_no_height_to_stretch() {
        let mut doc = Document::new();
        let id = doc.new_id();
        let page = doc.add_page(mm(210.0), mm(297.0));
        page.objects.push(Object::new(
            id,
            ObjectKind::Path(document::model::PathShape { turn: Default::default(),
                segments: vec![
                    Segment::Move { to: Point::mm(10.0, 10.0) },
                    Segment::Line { to: Point::mm(60.0, 10.0) },
                ],
                style: Style { fill: None, stroke: None, image: None },
            }),
        ));
        let mut h = History::new();
        assert_eq!(
            apply(&mut doc, &mut h, &[id], RefPoint::TopLeft, Change::H(mm(5.0), false)),
            Err(PropError::NoSize)
        );
    }

    #[test]
    fn unchanged_values_make_no_undo_step() {
        let (mut doc, ids, mut h) = setup();
        assert_eq!(apply(&mut doc, &mut h, &[ids[0]], RefPoint::TopLeft, Change::X(mm(20.0))), Ok(false));
        assert!(!h.can_undo());
    }

    #[test]
    fn resizing_a_text_frame_makes_it_fixed() {
        use document::text::{CharStyle, ParagraphStyle, Story, TextFrame, TextSizing, VerticalAlign};
        for sizing in [TextSizing::AutoWidth, TextSizing::AutoHeight, TextSizing::Fixed] {
            let frame = TextFrame { flow: Default::default(), turn: Default::default(),
                x: Length::from_mm(10.0),
                y: Length::from_mm(10.0),
                width: Length::from_mm(40.0),
                height: Length::from_mm(10.0),
                sizing,
                valign: VerticalAlign::Top, trim: Default::default(),
                story: Story::plain("Hi", CharStyle::standard(), ParagraphStyle::standard()),
            };
            let id = document::model::Document::new().new_id();
            let o = Object::new(id, ObjectKind::Text(frame));
            let wider = resized(&[o], RefPoint::TopLeft, true, Length::from_mm(60.0)).unwrap();
            let ObjectKind::Text(t) = &wider[0].kind else { panic!() };
            assert_eq!((t.sizing, t.width), (TextSizing::Fixed, Length::from_mm(60.0)), "{sizing:?}");
        }
    }

    /// Every kind of object, plain, turned and mirrored.
    fn one_of_each() -> Vec<(String, Document, Id)> {
        use document::model::{Layout, Sizing};
        use document::text::{CharStyle, ParagraphStyle, Story, TextFrame, TextSizing};
        let words = "Some words that need more than one line in a narrow box. ".repeat(3);
        let text = |sizing| {
            ObjectKind::Text(TextFrame { flow: Default::default(), turn: Default::default(),
                x: mm(40.0), y: mm(50.0), width: mm(60.0), height: mm(40.0), sizing,
                valign: document::text::VerticalAlign::Top, trim: Default::default(),
                story: Story::plain(&words, CharStyle::standard(), ParagraphStyle::standard()),
            })
        };
        let sample = Document::sample();
        let objects = &sample.pages[0].objects;
        let mut outlined = objects[0].clone();
        style_of_mut(&mut outlined).unwrap().stroke = Some(Stroke { width: mm(1.0), ..Default::default() });
        let mut kinds = vec![
            ("rect".to_string(), objects[0].kind.clone()),
            ("outlined rect".to_string(), outlined.kind),
            ("group".to_string(), objects[1].kind.clone()),
            ("curve".to_string(), objects[2].kind.clone()),
            ("text auto width".to_string(), text(TextSizing::AutoWidth)),
            ("text auto height".to_string(), text(TextSizing::AutoHeight)),
            ("text fixed".to_string(), text(TextSizing::Fixed)),
        ];
        for (name, layout) in [
            ("frame", None),
            ("frame hug", Some((Sizing::Hug, Sizing::Hug))),
            ("frame fixed", Some((Sizing::Fixed, Sizing::Fixed))),
            ("frame fixed x hug", Some((Sizing::Fixed, Sizing::Hug))),
            ("frame wrapping", Some((Sizing::Fixed, Sizing::Hug))),
        ] {
            let mut doc = Document::sample();
            let child = Object::new(doc.new_id(), text(TextSizing::AutoHeight));
            let mut children = vec![child];
            if name == "frame wrapping" {
                children = (0..4).map(|_| Object::new(doc.new_id(), ObjectKind::Rect(BoxShape {
                    x: mm(0.0), y: mm(0.0), width: mm(25.0), height: mm(20.0), corner: Default::default(),
                    style: Style { fill: None, stroke: None, image: None }, turn: Default::default(),
                }))).collect();
            }
            let layout = layout.map(|(width, height)| Layout {
                direction: Direction::Row, wrap: name == "frame wrapping", gap: mm(5.0), gap_cross: mm(5.0), padding: Default::default(),
                auto_gap: false, align_x: Default::default(), align_y: Default::default(), width, height,
            });
            kinds.push((name.to_string(), ObjectKind::Frame(document::model::Frame {
                x: mm(30.0), y: mm(40.0), width: mm(90.0), height: mm(70.0), corner: Default::default(),
                style: Style { fill: None, stroke: None, image: None }, layout, children, turn: Default::default(),
            })));
        }
        let mut out = Vec::new();
        for (name, kind) in kinds {
            for look in ["", " turned", " mirrored"] {
                let mut doc = Document::sample();
                doc.pages[0].objects.clear();
                // (Ids inside the kinds come from the same sample: no clash.)
                for _ in 0..20 {
                    doc.new_id();
                }
                let id = doc.new_id();
                let mut o = Object::new(id, kind.clone());
                match look {
                    " turned" => crate::rotate::turn_round(&mut o, 30_000, (mm(70.0).units() as f64, mm(80.0).units() as f64)),
                    " mirrored" => crate::rotate::mirror(&mut o, true, mm(70.0).units() as f64),
                    _ => {}
                }
                doc.pages[0].objects.push(o);
                document::layout::relayout(&mut doc);
                out.push((format!("{name}{look}"), doc, id));
            }
        }
        out
    }

    #[test]
    fn typed_numbers_keep_the_chosen_grid_point_for_every_kind_of_object() {
        let mut wrong = Vec::new();
        for (name, doc, id) in one_of_each() {
            for r in RefPoint::ALL {
                let o = doc.find_object(id).unwrap();
                let (w, h) = crate::rotate::own_size(o).unwrap();
                let before = crate::rotate::anchor(o, r).unwrap();
                let (dx, dy) = (mm(7.0), mm(-3.0));
                let zero = mm(0.0);
                for (what, c, moved) in [
                    ("W", Change::W(w + mm(11.0), false), (zero, zero)),
                    ("narrower", Change::W(Length::from_units(w.units() * 6 / 10), false), (zero, zero)),
                    ("H", Change::H(h + mm(9.0), false), (zero, zero)),
                    ("W linked", Change::W(w + mm(11.0), true), (zero, zero)),
                    ("angle", Change::Angle(75.0), (zero, zero)),
                    ("X", Change::X(before.0 + dx), (dx, zero)),
                    ("Y", Change::Y(before.1 + dy), (zero, dy)),
                ] {
                    let (mut doc, mut h) = (doc.clone(), History::new());
                    if let Err(e) = apply(&mut doc, &mut h, &[id], r, c) {
                        wrong.push(format!("{name}, {what}, {}: {e:?}", r.name()));
                        continue;
                    }
                    let now = crate::rotate::anchor(doc.find_object(id).unwrap(), r).unwrap();
                    let (ex, ey) = (now.0 - before.0 - moved.0, now.1 - before.1 - moved.1);
                    if ex.units().abs() > 2 || ey.units().abs() > 2 {
                        wrong.push(format!("{name}, {what}, {}: off by {:.3}, {:.3} mm", r.name(), ex.to_mm(), ey.to_mm()));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{} cases:\n{}", wrong.len(), wrong.join("\n"));
    }
}
