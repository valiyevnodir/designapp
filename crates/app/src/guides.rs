//! Rulers and guides in the new window (Step 13b-2), as in the GTK app:
//! drag from a ruler = a new guide (Ctrl: across the spread), drag a guide
//! to move it, onto a ruler to delete it; double-click a guide to type its
//! position (and angle) in a small box with our own text fields.

use crate::App;
use document::model::{Guide, Slant};
use document::units::Length;
use editor::guides::FoundGuide;
use editor::input::{parse_length, parse_length_at};
use ui::{FieldKey, Label, TextField, Widgets};
use winit::keyboard::{Key, NamedKey};

/// A guide being placed from a ruler or moved.
pub struct GuideDrag {
    /// The guide being moved (its page and place in the list); None = a new one.
    existing: Option<(usize, usize)>,
    vertical: bool,
    /// Across the whole spread (Ctrl while placing a new guide).
    spread: bool,
    /// The page it goes on, and where (page position).
    page: usize,
    at: Length,
    /// Where the mouse went down (window pixels), and whether it moved since.
    pressed: (f64, f64),
    moved: bool,
    /// It belongs to the whole canvas: `at` is a position there, and
    /// `canvas_index` its place in that list (None: not from there).
    on_canvas: bool,
    canvas_index: Option<usize>,
    /// The item the page is in, when it is not the active one.
    other_item: Option<usize>,
    /// Over a ruler or past it (the menus, the left panel): letting go
    /// deletes it (or places nothing).
    over_ruler: bool,
    /// A diagonal guide: its line now (through the held point).
    slant: Option<Slant>,
    /// From the mouse to the point of the line it holds (points), so the
    /// line does not jump to the mouse when grabbed.
    grab: (f64, f64),
}

impl GuideDrag {
    fn guide(&self) -> Guide {
        Guide { vertical: self.vertical, at: self.at, spread: self.spread, slant: self.slant }
    }
}

/// The box for typing a guide's position: Position + Angle (straight) or
/// X + Y + Angle (diagonal).
pub struct GuideBox {
    found: FoundGuide,
    /// Where the guide was double-clicked (on its page): a new angle turns
    /// the guide around this point.
    pivot: (Length, Length),
    degrees: f64,
    /// The fields with their labels, and which one has the keyboard.
    fields: Vec<(&'static str, &'static str, TextField)>,
    focus: usize,
    /// The box's top-left (window pixels).
    at: (f64, f64),
}

#[derive(Default)]
pub struct GuideState {
    pub drag: Option<GuideDrag>,
    pub edit: Option<GuideBox>,
    /// The guide last clicked (blue): Delete or Backspace takes it away.
    pub selected: Option<(editor::guides::Home, usize)>,
}

const ROW_H: f64 = 30.0;
const LABEL_W: f64 = 62.0;
const FIELD_W: f64 = 96.0;
const UNIT_W: f64 = 30.0;
const BOX_PAD: f64 = 8.0;

impl App {
    /// Over a ruler? Some(true) = the left ruler (it makes vertical guides),
    /// Some(false) = the top ruler (horizontal guides); None elsewhere (also
    /// the corner where they meet). Canvas pixels.
    pub fn ruler_at(&self, wx: f64, wy: f64) -> Option<bool> {
        if !self.settings.show_rulers {
            return None;
        }
        let r = render::RULER_PX;
        match (wx < r, wy < r && wy >= 0.0) {
            (true, false) => Some(true),
            (false, true) => Some(false),
            _ => None,
        }
    }

    /// The canvas point as a position on page `page`.
    fn point_on_page(&self, wx: f64, wy: f64, page: usize) -> Option<(Length, Length)> {
        let doc = &self.session.doc;
        let (cx, cy) = self.viewport.canvas_view(doc)?.to_page(wx, wy);
        let (px, py) = *document::pages::canvas_positions(doc).get(page)?;
        Some((cx - px, cy - py))
    }

    /// The guide under the mouse (if guides are shown).
    fn guide_under(&self, wx: f64, wy: f64) -> Option<FoundGuide> {
        if !self.settings.show_guides || self.ruler_at(wx, wy).is_some() {
            return None;
        }
        let doc = &self.session.doc;
        let (cx, cy) = self.viewport.canvas_view(doc)?.to_page(wx, wy);
        let page = document::pages::nearest_page(doc, cx, cy)?;
        let (px, py) = document::pages::canvas_positions(doc)[page];
        let at = ((cx - px).to_pt(), (cy - py).to_pt());
        editor::guides::guide_at(doc, page, at, self.px_to_pt(3.0))
    }

    /// Is the mouse over a guide that can be moved (for the pointer shape)?
    pub fn guide_hover_cursor(&self, wx: f64, wy: f64) -> Option<winit::cursor::CursorIcon> {
        use winit::cursor::CursorIcon;
        if self.settings.lock_guides || self.canvas.draw.is_some() {
            return None;
        }
        let on_canvas = || self.canvas_guide_under(wx, wy).and_then(|i| self.session.doc.canvas_guides.get(i).copied());
        let g = self.guide_under(wx, wy).map(|f| f.guide).or_else(on_canvas)?;
        Some(match (g.slant, g.vertical) {
            (Some(_), _) => CursorIcon::Move,
            (None, true) => CursorIcon::ColResize,
            (None, false) => CursorIcon::RowResize,
        })
    }

    /// Over a ruler, or dragged on beyond it (over the menus or the left
    /// panel): a guide let go there is deleted.
    fn past_ruler(&self, wx: f64, wy: f64) -> bool {
        let r = if self.settings.show_rulers { render::RULER_PX } else { 0.0 };
        wx < r || wy < r
    }

    /// The canvas guide under the mouse (its place in the list).
    fn canvas_guide_under(&self, wx: f64, wy: f64) -> Option<usize> {
        if !self.settings.show_guides || self.ruler_at(wx, wy).is_some() {
            return None;
        }
        let doc = &self.session.doc;
        let (cx, cy) = self.viewport.canvas_view(doc)?.to_page(wx, wy);
        editor::guides::canvas_guide_at(doc, cx, cy, self.px_to_pt(3.0))
    }

    /// A press on a ruler starts a new guide; a press on a guide (not
    /// locked) starts moving it. Returns true if so.
    pub fn guide_press(&mut self, wx: f64, wy: f64) -> bool {
        if let Some(vertical) = self.ruler_at(wx, wy) {
            self.guides.drag = Some(GuideDrag {
                existing: None,
                vertical,
                spread: false,
                page: self.viewport.page,
                at: Length::from_units(0),
                pressed: (wx, wy),
                moved: false,
                on_canvas: false,
                canvas_index: None,
                other_item: None,
                over_ruler: true,
                slant: None,
                grab: (0.0, 0.0),
            });
            return true;
        }
        if self.settings.lock_guides || self.canvas.draw.is_some() {
            return false;
        }
        let Some(found) = self.guide_under(wx, wy) else {
            let Some(index) = self.canvas_guide_under(wx, wy) else { return false };
            let g = self.session.doc.canvas_guides[index];
            self.guides.drag = Some(GuideDrag {
                existing: None,
                vertical: g.vertical,
                spread: false,
                page: self.viewport.page,
                at: g.at,
                pressed: (wx, wy),
                moved: false,
                on_canvas: true,
                canvas_index: Some(index),
                other_item: None,
                over_ruler: false,
                slant: None,
                grab: (0.0, 0.0),
            });
            return true;
        };
        let grab = match (found.guide.slant, self.point_on_page(wx, wy, found.page)) {
            (Some(s), Some((x, y))) => {
                let m = (x.to_pt(), y.to_pt());
                let held = document::aids::slant_nearest(&s, m);
                (held.0 - m.0, held.1 - m.1)
            }
            _ => (0.0, 0.0),
        };
        self.guides.drag = Some(GuideDrag {
            existing: Some((found.page, found.index)),
            vertical: found.guide.vertical,
            spread: found.guide.spread,
            page: found.page,
            at: found.guide.at,
            pressed: (wx, wy),
            moved: false,
            on_canvas: false,
            canvas_index: None,
            other_item: None,
            over_ruler: false,
            slant: found.guide.slant,
            grab,
        });
        true
    }

    /// The guide follows the mouse: snapped to edges, margins, other guides
    /// and objects nearby, otherwise whole steps of the unit; it goes on the
    /// page nearest to the mouse; Ctrl makes a new one a spread guide.
    pub fn guide_drag_to(&mut self, wx: f64, wy: f64) {
        let over_ruler = self.past_ruler(wx, wy);
        let Some(mut drag) = self.guides.drag.take() else { return };
        if !drag.moved && (wx - drag.pressed.0).hypot(wy - drag.pressed.1) < 3.0 {
            self.guides.drag = Some(drag);
            return;
        }
        drag.moved = true;
        let doc = &self.session.doc;
        if let Some(view) = self.viewport.canvas_view(doc) {
            let (cx, cy) = view.to_page(wx, wy);
            drag.page = document::pages::nearest_page(doc, cx, cy).unwrap_or(drag.page);
            // Over a page: that page's guide. Outside every page: across the
            // whole canvas. (Diagonal and spread guides keep to pages.)
            let home = editor::guides::home_at(doc, cx, cy);
            let keeps = drag.slant.is_some() || (drag.existing.is_some() && drag.spread);
            drag.on_canvas = home == editor::guides::Home::Canvas && !keeps;
            drag.other_item = match home {
                editor::guides::Home::Page { item, page } if item != doc.place && !keeps => {
                    drag.page = page;
                    Some(item)
                }
                _ => None,
            };
            if drag.on_canvas || drag.other_item.is_some() {
                let raw = if drag.vertical { cx } else { cy };
                let (x, y) = document::pages::canvas_positions(doc).get(self.viewport.page).copied().unwrap_or_default();
                let origin = if drag.vertical { x } else { y };
                // (A canvas position, until it is let go.)
                drag.at = editor::guides::place_on_canvas(doc, drag.vertical, raw, self.snap_distance(), doc.unit().step(), origin, drag.canvas_index);
                drag.over_ruler = over_ruler;
                self.guides.drag = Some(drag);
                self.update_overlay();
                return;
            }
        }
        if drag.existing.is_none() && drag.canvas_index.is_none() {
            drag.spread = self.canvas.ctrl;
        }
        let (snap, step, aids) = (self.snap_distance(), doc.unit().step(), self.canvas.tool.aids);
        match (self.point_on_page(wx, wy, drag.page), drag.slant) {
            (Some((x, y)), Some(slant)) => {
                // A diagonal guide moves parallel, through the held point,
                // which snaps like a point (also onto crossings).
                let held = (Length::from_pt(x.to_pt() + drag.grab.0), Length::from_pt(y.to_pt() + drag.grab.1));
                let (hx, hy) = editor::guides::place_point(doc, drag.page, held.0, held.1, snap, step, aids, drag.existing);
                drag.slant = Some(Slant { x: hx, y: hy, ..slant });
            }
            (Some((x, y)), None) => {
                let raw = if drag.vertical { x } else { y };
                drag.at = editor::guides::place(doc, drag.page, drag.vertical, raw, snap, step, aids, drag.existing);
            }
            _ => {}
        }
        drag.over_ruler = over_ruler;
        self.guides.drag = Some(drag);
        self.update_overlay();
    }

    /// Let go: a new guide is placed (not over a ruler), a moved guide goes
    /// to its new place, or is deleted when dropped on a ruler. One undo step.
    pub fn guide_release(&mut self) {
        let Some(drag) = self.guides.drag.take() else { return };
        if !drag.moved {
            // Just clicked: selected.
            let page = drag.existing.map(|(page, index)| (editor::guides::Home::Page { item: self.session.doc.place, page }, index));
            self.guides.selected = page.or(drag.canvas_index.map(|i| (editor::guides::Home::Canvas, i)));
            if self.guides.selected.is_some() {
                self.canvas.tool.clear();
            }
            self.update_overlay();
            return;
        }
        let session = &mut self.session;
        let doc = &session.doc;
        use editor::guides::Home;
        let from = drag.existing.map(|(page, index)| (Home::Page { item: doc.place, page }, index)).or(drag.canvas_index.map(|i| (Home::Canvas, i)));
        let to = if drag.on_canvas {
            Some((Home::Canvas, Guide::straight(drag.vertical, drag.at)))
        } else if let Some(item) = drag.other_item {
            // From the canvas position to that page's.
            doc.items().nth(item).and_then(|(info, pages, facing)| document::pages::column(pages, facing).get(drag.page).map(|(x, y)| (info.x + *x, info.y + *y))).map(|(x, y)| {
                let at = drag.at - if drag.vertical { x } else { y };
                (Home::Page { item, page: drag.page }, Guide::straight(drag.vertical, at))
            })
        } else {
            Some((Home::Page { item: doc.place, page: drag.page }, drag.guide()))
        };
        let command = editor::guides::put(doc, from, to.filter(|_| !drag.over_ruler));
        if command.is_some_and(|c| session.history.execute(&mut session.doc, c).is_ok()) {
            self.changed();
        }
        self.update_overlay();
    }

    /// Esc while placing or moving a guide: nothing changes.
    pub fn guide_cancel(&mut self) -> bool {
        let had = self.guides.drag.take().is_some() | self.guides.selected.take().is_some();
        if had {
            self.update_overlay();
        }
        had
    }

    /// The guide being dragged, for drawing: in the current page's positions.
    pub fn guide_preview(&self) -> Option<Guide> {
        let drag = self.guides.drag.as_ref().filter(|d| !d.over_ruler && !d.on_canvas && d.other_item.is_none())?;
        let doc = &self.session.doc;
        let (dx, dy) = document::pages::offset_between(doc, drag.page, self.viewport.page.min(doc.pages.len().saturating_sub(1)));
        let mut g = drag.guide();
        match g.slant.as_mut() {
            Some(s) => {
                s.x = s.x + dx;
                s.y = s.y + dy;
            }
            None => g.at = g.at + if g.vertical { dx } else { dy },
        }
        Some(g)
    }

    /// A guide dragged outside the active item's pages: across the canvas.
    pub fn canvas_guide_preview(&self) -> Option<Guide> {
        let drag = self.guides.drag.as_ref().filter(|d| !d.over_ruler && (d.on_canvas || d.other_item.is_some()))?;
        Some(Guide::straight(drag.vertical, drag.at))
    }

    /// The selected guide, to draw it blue: on a page (the current page's
    /// positions), or on the canvas.
    pub fn marked_guides(&self) -> (Option<Guide>, Option<Guide>) {
        use editor::guides::Home;
        if self.guides.drag.as_ref().is_some_and(|d| d.moved) {
            return (None, None);
        }
        let doc = &self.session.doc;
        match self.guides.selected {
            Some((Home::Canvas, i)) => (None, doc.canvas_guides.get(i).copied()),
            Some((Home::Page { item, page }, i)) if item == doc.place => {
                let current = self.viewport.page.min(doc.pages.len().saturating_sub(1));
                let g = doc.pages.get(page).and_then(|p| p.guides.get(i)).copied().map(|mut g| {
                    let (dx, dy) = document::pages::offset_between(doc, page, current);
                    if let Some(s) = g.slant.as_mut() {
                        (s.x, s.y) = (s.x + dx, s.y + dy);
                    } else {
                        g.at = g.at + if g.vertical { dx } else { dy };
                    }
                    g
                });
                (g, None)
            }
            _ => (None, None),
        }
    }

    pub fn delete_selected_guide(&mut self) {
        let Some(from) = self.guides.selected.take() else { return };
        let session = &mut self.session;
        if editor::guides::put(&session.doc, Some(from), None).is_some_and(|c| session.history.execute(&mut session.doc, c).is_ok()) {
            self.changed();
        }
        self.update_overlay();
    }

    pub fn moving_canvas_guide(&self) -> Option<usize> {
        self.guides.drag.as_ref().and_then(|d| d.canvas_index)
    }

    pub fn moving_guide(&self) -> Option<(usize, usize)> {
        self.guides.drag.as_ref().and_then(|d| d.existing)
    }

    // --- Typing a guide's position ---------------------------------------------

    /// Double-click on a guide: open the box (canvas point). True if there was a guide.
    pub fn guide_edit(&mut self, wx: f64, wy: f64) -> bool {
        if self.settings.lock_guides {
            return false;
        }
        let Some(found) = self.guide_under(wx, wy) else { return false };
        let unit = self.session.doc.unit();
        let g = found.guide;
        let click = self.point_on_page(wx, wy, found.page).unwrap_or_default();
        let pivot = match g.slant {
            Some(s) => {
                let p = document::aids::slant_nearest(&s, (click.0.to_pt(), click.1.to_pt()));
                (Length::from_pt(p.0), Length::from_pt(p.1))
            }
            None if g.vertical => (g.at, click.1),
            None => (click.0, g.at),
        };
        let degrees = match g.slant {
            Some(s) => s.degrees(),
            None if g.vertical => 90.0,
            None => 0.0,
        };
        let angle = {
            let t = format!("{degrees:.3}");
            t.trim_end_matches('0').trim_end_matches('.').to_string()
        };
        let mut fields = match g.slant {
            Some(s) => vec![("guide-x", unit.name(), TextField::new(unit.format(s.x))), ("guide-y", unit.name(), TextField::new(unit.format(s.y)))],
            None => vec![("guide-position", unit.name(), TextField::new(unit.format(g.at)))],
        };
        fields.push(("guide-angle", "\u{00B0}", TextField::new(angle)));
        // Next to the double-clicked point, inside the window.
        let (w, h) = self.window_size();
        let (bw, bh) = (BOX_PAD * 2.0 + LABEL_W + FIELD_W + UNIT_W, BOX_PAD * 2.0 + ROW_H * fields.len() as f64);
        let (mx, my) = self.mouse;
        let x = (mx + 12.0).min(w - bw - 4.0).max(4.0);
        let y = (my + 12.0).min(h - bh - 4.0).max(crate::bars::TOOLBAR_H + 4.0);
        self.guides.edit = Some(GuideBox { found, pivot, degrees, fields, focus: 0, at: (x, y) });
        self.canvas.held = None;
        self.update_overlay();
        true
    }

    /// The box's outline and its rows (window pixels).
    fn guide_box_rects(b: &GuideBox) -> ([f64; 4], Vec<[f64; 4]>) {
        let (x, y) = b.at;
        let rows: Vec<[f64; 4]> = (0..b.fields.len())
            .map(|i| {
                let top = y + BOX_PAD + i as f64 * ROW_H + 2.0;
                let left = x + BOX_PAD + LABEL_W;
                [left, top, left + FIELD_W, top + ROW_H - 4.0]
            })
            .collect();
        let outline = [x, y, x + BOX_PAD * 2.0 + LABEL_W + FIELD_W + UNIT_W, y + BOX_PAD * 2.0 + ROW_H * b.fields.len() as f64];
        (outline, rows)
    }

    /// The box, added to the widgets of the picture.
    pub fn guide_widgets(&self, out: &mut Widgets) {
        let Some(b) = &self.guides.edit else { return };
        let (outline, rows) = Self::guide_box_rects(b);
        out.popups.push(outline);
        for (i, ((label, unit, field), rect)) in b.fields.iter().zip(rows).enumerate() {
            let ty = rect[1] + ((rect[3] - rect[1]) - ui::text_size() * 1.2) / 2.0;
            out.labels.push(Label { x: outline[0] + BOX_PAD, y: ty, text: ui::i18n::tr(label), dim: false });
            out.labels.push(Label { x: rect[2] + 6.0, y: ty, text: unit.to_string(), dim: true });
            out.fields.push((rect, field.clone(), i == b.focus));
        }
    }

    pub fn guide_box_open(&self) -> bool {
        self.guides.edit.is_some()
    }

    /// A press while the box is open (window point): on a field it places
    /// the cursor there, elsewhere in the box nothing; outside, the box
    /// closes without changing anything.
    pub fn guide_box_press(&mut self, p: (f64, f64)) {
        let Some(b) = self.guides.edit.as_mut() else { return };
        let (outline, rows) = Self::guide_box_rects(b);
        if let Some(i) = rows.iter().position(|r| p.0 >= r[0] && p.0 < r[2] && p.1 >= r[1] && p.1 < r[3]) {
            b.focus = i;
            let shift = self.canvas.shift;
            b.fields[i].2.click(p.0 - rows[i][0] - ui::FIELD_PAD, shift);
        } else if !(p.0 >= outline[0] && p.0 < outline[2] && p.1 >= outline[1] && p.1 < outline[3]) {
            self.guides.edit = None;
        }
        self.update_overlay();
    }

    /// Keys while the box is open: Enter applies, Esc closes, Tab moves to
    /// the next field; the rest edits the field. Always handled.
    pub fn guide_box_key(&mut self, key: &Key<&str>, letter: Option<char>, text: Option<&str>) {
        let (shift, ctrl) = (self.canvas.shift, self.canvas.ctrl);
        let Some(b) = self.guides.edit.as_mut() else { return };
        let field_key = match key {
            Key::Named(NamedKey::Enter) => {
                self.apply_guide_box();
                return;
            }
            Key::Named(NamedKey::Escape) => {
                self.guides.edit = None;
                self.update_overlay();
                return;
            }
            Key::Named(NamedKey::Tab) => {
                let n = b.fields.len();
                b.focus = if shift { (b.focus + n - 1) % n } else { (b.focus + 1) % n };
                b.fields[b.focus].2.key(FieldKey::SelectAll, false, false);
                None
            }
            Key::Named(NamedKey::ArrowLeft) => Some(FieldKey::Left),
            Key::Named(NamedKey::ArrowRight) => Some(FieldKey::Right),
            Key::Named(NamedKey::Home) => Some(FieldKey::Home),
            Key::Named(NamedKey::End) => Some(FieldKey::End),
            Key::Named(NamedKey::Backspace) => Some(FieldKey::Backspace),
            Key::Named(NamedKey::Delete) => Some(FieldKey::Delete),
            _ if ctrl && letter == Some('a') => Some(FieldKey::SelectAll),
            _ => {
                if let Some(t) = text.filter(|_| !ctrl) {
                    b.fields[b.focus].2.insert(t);
                }
                None
            }
        };
        if let Some(k) = field_key {
            b.fields[b.focus].2.key(k, shift, ctrl);
        }
        self.update_overlay();
    }

    /// Enter: the typed values become the guide's (one undo step). Sums work
    /// like in the size fields (90+45, 360/7, ...); text that is not
    /// understood changes nothing.
    fn apply_guide_box(&mut self) {
        let Some(b) = self.guides.edit.take() else { return };
        let unit = self.session.doc.unit();
        let (found, g) = (b.found, b.found.guide);
        let text = |i: usize| b.fields[i].2.text.as_str();
        let new_angle = parse_length(text(b.fields.len() - 1), document::units::Unit::Mm).ok().map(|l| l.to_mm());
        let doc = &self.session.doc;
        let command = match g.slant {
            // Diagonal: the point and the angle.
            Some(_) => match (parse_length_at(text(0), unit, self.session.doc.density()).ok(), parse_length_at(text(1), unit, self.session.doc.density()).ok(), new_angle) {
                (Some(x), Some(y), Some(a)) => {
                    editor::guides::replace(doc, found.page, found.index, found.page, Guide::at_angle(x, y, a, g.spread))
                }
                _ => None,
            },
            // Straight: a new angle turns it around the double-clicked point;
            // otherwise the position.
            None => {
                let at = parse_length_at(text(0), unit, self.session.doc.density()).ok();
                match (at, new_angle.filter(|a| (a - b.degrees).abs() > 1e-9)) {
                    (Some(at), Some(a)) => {
                        let p = if g.vertical { (at, b.pivot.1) } else { (b.pivot.0, at) };
                        editor::guides::replace(doc, found.page, found.index, found.page, Guide::at_angle(p.0, p.1, a, g.spread))
                    }
                    (Some(at), None) => editor::guides::set_position(doc, found.page, found.index, at),
                    _ => None,
                }
            }
        };
        let session = &mut self.session;
        if command.is_some_and(|c| session.history.execute(&mut session.doc, c).is_ok()) {
            self.changed();
        }
        self.update_overlay();
    }

    /// Shift+R: hide the rulers and the guides together, or show both
    /// again (remembered).
    pub fn toggle_rulers_and_guides(&mut self) {
        let show = !(self.settings.show_rulers || self.settings.show_guides);
        self.settings.show_rulers = show;
        self.settings.show_guides = show;
        self.guides.drag = None;
        if let Err(e) = self.settings.save() {
            eprintln!("Could not save the settings: {e}");
        }
        self.apply_aid_settings();
        self.update_overlay();
    }

    /// Guides and rulers both on (guides without rulers cannot be placed
    /// or read; owner, 25 Nov 2026). Remembered.
    pub fn show_guides_and_rulers(&mut self) {
        if self.settings.show_guides && self.settings.show_rulers {
            return;
        }
        self.settings.show_guides = true;
        self.settings.show_rulers = true;
        if let Err(e) = self.settings.save() {
            eprintln!("Could not save the settings: {e}");
        }
        self.apply_aid_settings();
        self.update_overlay();
    }

    /// Ctrl+; : show or hide the guides (remembered).
    pub fn toggle_guides(&mut self) {
        self.settings.show_guides = !self.settings.show_guides;
        // Guides on: the rulers come on too.
        if self.settings.show_guides {
            self.settings.show_rulers = true;
        }
        if let Err(e) = self.settings.save() {
            eprintln!("Could not save the settings: {e}");
        }
        self.apply_aid_settings();
        self.update_overlay();
    }
}

impl App {
    /// The guide box's field that has the keyboard (for Ctrl+C / X / V).
    pub fn guide_box_field(&mut self) -> Option<&mut ui::TextField> {
        let b = self.guides.edit.as_mut()?;
        let i = b.focus;
        b.fields.get_mut(i).map(|f| &mut f.2)
    }
}
