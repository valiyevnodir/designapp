//! Page numbers the app places by itself on master pages (Step 21c-3): a
//! text frame that knows WHERE it belongs (top or bottom; inside, center or
//! outside; how far from the edge) instead of only its coordinates. After
//! every change `place_all` puts it there again, so it follows the page
//! size, the margins and its own type size.
//!
//! Moved, resized or aligned by hand, a frame no longer matches the place it
//! was last given, and is left alone until a place is chosen again.
//!
//! A one-page master is shown on left AND right pages: there `mirrored`
//! gives left pages the number on their own outside (or inside) edge.

use crate::model::{Document, Margins, Object, ObjectKind, Page};
use crate::text::{TextAlign, TextFrame, TextSizing};
use crate::units::Length;
use serde::{Deserialize, Serialize};

/// Where across the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Across {
    /// Toward the spine (the left without facing pages).
    Inside,
    Center,
    /// Away from the spine (the right without facing pages).
    Outside,
}

impl Across {
    pub const ALL: [Across; 3] = [Across::Inside, Across::Center, Across::Outside];
}

/// The place of an automatic page number (`Object::auto_number`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoNumber {
    pub bottom: bool,
    pub across: Across,
    /// From the page's top (bottom) edge to the text; None = the middle of
    /// the margin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distance: Option<Length>,
    /// What the app gave it last (None: not placed yet).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placed: Option<Placed>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Placed {
    pub x: Length,
    pub y: Length,
    pub width: Length,
    pub align: TextAlign,
}

impl Placed {
    fn of(t: &TextFrame) -> Placed {
        Placed { x: t.x, y: t.y, width: t.width, align: t.story.paragraphs.first().map_or(TextAlign::Left, |p| p.align) }
    }
}

/// Used when the margin is too small to hold the number.
const SMALL_MARGIN_MM: f64 = 5.0;

/// Does the app still place this object (not moved by hand)?
pub fn is_automatic(o: &Object) -> bool {
    match (&o.kind, o.auto_number) {
        (ObjectKind::Text(t), Some(a)) => a.placed.is_none_or(|p| p == Placed::of(t)),
        _ => false,
    }
}

/// Left edge, width and alignment on a left (or other) page: the line of
/// text runs from margin to margin.
fn across_page(across: Across, left_page: bool, page: Length, m: Margins) -> (Length, Length, TextAlign) {
    let (l, r) = if left_page { (m.outside, m.inside) } else { (m.inside, m.outside) };
    let align = match (across, left_page) {
        (Across::Center, _) => TextAlign::Center,
        (Across::Outside, true) | (Across::Inside, false) => TextAlign::Left,
        _ => TextAlign::Right,
    };
    let width = page - l - r;
    // Margins that leave no room: the whole page.
    if width.units() <= page.units() / 10 {
        return (Length::from_units(0), page, align);
    }
    (l, width, align)
}

fn set_across(t: &mut TextFrame, (x, width, align): (Length, Length, TextAlign)) {
    t.x = x;
    t.width = width;
    for p in &mut t.story.paragraphs {
        p.align = align;
    }
}

/// Where the letters themselves lie in the frame, from its top: the first
/// line's capital top and the last baseline. Distances count from these, not
/// from the box (which has line spacing above and below), whatever the
/// frame's vertical trim is.
fn letters(doc: &Document, t: &TextFrame) -> (Length, Length) {
    let l = crate::text::on_page(doc, None, || crate::text::layout(doc, t));
    let trimmed = if t.trim == crate::text::VerticalTrim::CapToBaseline { l.cap_top } else { 0.0 };
    (Length::from_pt((l.cap_top - trimmed) as f64), Length::from_pt((l.last_baseline - trimmed) as f64))
}

/// The automatic numbers of a master side, each where it belongs.
fn placed_on(doc: &Document, side: &Page, left_page: bool) -> Vec<Object> {
    let m = side.margins.unwrap_or(doc.margins);
    let mut out = Vec::new();
    for o in side.objects.iter().filter(|o| is_automatic(o)) {
        let mut o = o.clone();
        let (ObjectKind::Text(t), Some(auto)) = (&mut o.kind, &mut o.auto_number) else { continue };
        set_across(t, across_page(auto.across, left_page, side.width, m));
        if t.sizing != TextSizing::Fixed {
            t.sizing = TextSizing::AutoHeight;
            t.height = Length::from_pt(crate::text::on_page(doc, None, || crate::text::layout(doc, t)).height as f64);
        }
        let (first, last) = letters(doc, t);
        let margin = if auto.bottom { m.bottom } else { m.top };
        let distance = auto.distance.unwrap_or_else(|| {
            let room = margin - (last - first);
            if room.units() > 0 { Length::from_units(room.units() / 2) } else { Length::from_mm(SMALL_MARGIN_MM) }
        });
        t.y = if auto.bottom { side.height - distance - last } else { distance - first };
        auto.placed = Some(Placed::of(t));
        out.push(o);
    }
    out
}

/// Put every automatic page number where it belongs (part of `relayout`;
/// only on the saved form, with no master being edited).
pub fn place_all(doc: &mut Document) {
    if doc.editing.is_some() {
        return;
    }
    let mut placed = Vec::new();
    for m in &doc.masters {
        // A one-page master's side counts as a right page.
        placed.extend(placed_on(doc, &m.left, !m.one_page));
        placed.extend(placed_on(doc, &m.right, false));
    }
    for o in placed {
        if let Some(old) = doc.find_master_object_mut(o.id) {
            if *old != o {
                *old = o;
            }
        }
    }
}

/// A one-page master's object as a LEFT page shows it: an automatic number
/// on that page's own outside or inside edge; everything else as it is.
pub fn mirrored(doc: &Document, side: &Page, o: &Object) -> Object {
    let mut out = o.clone();
    if is_automatic(o) {
        if let (ObjectKind::Text(t), Some(auto)) = (&mut out.kind, &mut out.auto_number) {
            set_across(t, across_page(auto.across, true, side.width, side.margins.unwrap_or(doc.margins)));
            auto.placed = Some(Placed::of(t));
        }
    }
    out
}

/// Where the number (its letters) is now: at the bottom?, and how far from
/// that edge. Moved by hand it counts from the edge it is closer to.
pub fn place_now(doc: &Document, side: &Page, o: &Object) -> Option<(bool, Length)> {
    let (ObjectKind::Text(t), Some(auto)) = (&o.kind, o.auto_number) else { return None };
    let (first, last) = letters(doc, t);
    let (above, below) = (t.y + first, side.height - t.y - last);
    let bottom = if is_automatic(o) { auto.bottom } else { below <= above };
    Some((bottom, if bottom { below } else { above }))
}

/// Do the objects hold a number that left pages show elsewhere?
pub fn any_mirrored(objects: &[Object]) -> bool {
    objects.iter().any(is_automatic)
}
