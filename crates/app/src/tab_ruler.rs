//! The tab ruler (Step 19a): a strip right above the text frame being
//! typed in, showing the paragraph's tab stops. A click adds a stop (of the
//! kind chosen in the four small buttons at its left), a drag moves one,
//! dragging it away from the ruler removes it. Each drag is one undo step.

use document::text::{TabKind, TabStop, DEFAULT_TAB};
use document::units::{Length, Unit};
use editor::text_style::ParagraphChange;
use render::ui::{Rgba, UiItem};
use ui::Widgets;

use crate::text_panel::TextWhat;
use crate::App;

/// The ruler's height and its kind buttons' size (window pixels).
const RULER_H: f64 = 22.0;
const KIND_W: f64 = 20.0;
/// A stop this close to the mouse (pixels) is grabbed.
const GRAB_PX: f64 = 6.0;
/// Dragged this far above or below the ruler, a stop is removed.
const REMOVE_PX: f64 = 24.0;

/// The kinds in the buttons' order.
pub const KINDS: [TabKind; 4] = [TabKind::Left, TabKind::Center, TabKind::Right, TabKind::Decimal('.')];

#[derive(Default)]
pub struct TabRuler {
    /// The kind new stops get (and the selected stop has).
    pub kind: TabKind,
    /// The stop last clicked (its place in the paragraph's list).
    pub selected: Option<usize>,
    pub drag: Option<TabDrag>,
}

/// A stop being dragged: the list without it, and where it is now.
pub struct TabDrag {
    others: Vec<TabStop>,
    stop: TabStop,
    removing: bool,
}

/// Where the ruler is (window pixels).
struct Geometry {
    /// The window x of the text's 0 (the frame's left edge) and pixels per point.
    zero: f64,
    scale: f64,
    rect: [f64; 4],
    buttons: [[f64; 4]; 4],
}

impl App {
    /// The paragraph's stops shown on the ruler: the first selected paragraph's.
    pub fn ruler_stops(&self) -> Option<Vec<TabStop>> {
        let edit = self.typing.edit.as_ref()?;
        let frame = edit.frame(&self.session.doc)?;
        let i = frame.story.paragraph_index(edit.selection().start);
        Some(frame.story.paragraphs.get(i).map(|p| p.tabs.clone()).unwrap_or_default())
    }

    /// View > Tab ruler (also the switch in Typography > Paragraph).
    pub fn toggle_tab_ruler(&mut self) {
        self.settings.show_tab_ruler = !self.settings.show_tab_ruler;
        if let Err(e) = self.settings.save() {
            eprintln!("Could not save the settings: {e}");
        }
        self.typing.tab_ruler.drag = None;
        self.redraw();
    }

    fn ruler_geometry(&self) -> Option<Geometry> {
        if !self.settings.show_tab_ruler {
            return None;
        }
        let edit = self.typing.edit.as_ref()?;
        let doc = &self.session.doc;
        let frame = edit.frame(doc)?;
        // A turned frame gets no ruler (its stops are still set in the panel).
        if !frame.turn.is_none() {
            return None;
        }
        let view = self.viewport.view(doc)?;
        let (ox, oy) = self.canvas_origin();
        let (x0, y0) = view.to_window(frame.x, frame.y);
        let (x0, y0) = (x0 + ox, y0 + oy);
        let laid = document::text::layout(doc, frame);
        let width = frame.width.to_pt().max(laid.width as f64) * view.scale;
        // Kept inside the canvas (never over the panels).
        let (min, max) = (ox + 4.0, ox + self.viewport.width - 4.0);
        // The frame scrolled out of view: no ruler.
        let height = frame.height.to_pt().max(laid.height as f64) * view.scale;
        if y0 + height < oy + 26.0 || y0 > oy + self.viewport.height || x0 + width < ox || x0 > max {
            return None;
        }
        let buttons_w = 4.0 * KIND_W + 4.0;
        let mut left = x0.max(min);
        let mut right = (x0 + width.max(240.0)).min(max);
        // The kind buttons at its left; when there is no room there, inside
        // the canvas at the ruler's right end (never over the panels).
        let start = if left - buttons_w >= min {
            left - buttons_w
        } else {
            left = left.max(min + buttons_w);
            right = right.min(max);
            min
        };
        if right - left < 60.0 {
            return None;
        }
        let top = (y0 - RULER_H - 6.0).max(oy + 26.0);
        let rect = [left, top, right, top + RULER_H];
        let mut buttons = [[0.0; 4]; 4];
        for (i, b) in buttons.iter_mut().enumerate() {
            let l = start + i as f64 * KIND_W;
            *b = [l, top, l + KIND_W, top + RULER_H];
        }
        Some(Geometry { zero: x0, scale: view.scale, rect, buttons })
    }

    pub fn tab_ruler_dragging(&self) -> bool {
        self.typing.tab_ruler.drag.is_some()
    }

    /// A press: on a kind button, a stop or the ruler. False when elsewhere.
    pub fn tab_ruler_press(&mut self, p: (f64, f64)) -> bool {
        let Some(g) = self.ruler_geometry() else { return false };
        let inside = |r: &[f64; 4]| p.0 >= r[0] && p.0 < r[2] && p.1 >= r[1] && p.1 < r[3];
        if let Some(i) = g.buttons.iter().position(inside) {
            let kind = KINDS[i];
            self.typing.tab_ruler.kind = kind;
            // The selected stop takes the kind too.
            if let (Some(mut stops), Some(s)) = (self.ruler_stops(), self.typing.tab_ruler.selected) {
                if let Some(stop) = stops.get_mut(s) {
                    if stop.kind != kind {
                        stop.kind = kind;
                        self.set_paragraph_tabs(stops, false);
                    }
                }
            }
            self.redraw();
            return true;
        }
        if !inside(&g.rect) {
            return false;
        }
        let Some(mut stops) = self.ruler_stops() else { return false };
        let at_x = |s: &TabStop| g.zero + s.at.to_pt() * g.scale;
        let near = stops
            .iter()
            .enumerate()
            .map(|(i, s)| (i, (at_x(s) - p.0).abs()))
            .filter(|(_, d)| *d <= GRAB_PX)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i);
        let stop = match near {
            Some(i) => {
                self.typing.tab_ruler.kind = stops[i].kind;
                stops.remove(i)
            }
            None => TabStop { at: self.ruler_place(&g, p.0), kind: self.typing.tab_ruler.kind, leader: String::new() },
        };
        self.right.text_step = None;
        self.typing.tab_ruler.drag = Some(TabDrag { others: stops, stop, removing: false });
        self.tab_ruler_apply(true);
        true
    }

    /// A window x as a stop's place: whole steps of the document's unit
    /// (Ctrl: free), never left of the frame.
    fn ruler_place(&self, g: &Geometry, x: f64) -> Length {
        let pt = ((x - g.zero) / g.scale).max(0.0);
        let at = Length::from_pt(pt);
        if self.canvas.ctrl {
            return at;
        }
        let step = self.session.doc.display_unit.step().units();
        Length::from_units((at.units() + step / 2) / step * step)
    }

    pub fn tab_ruler_move(&mut self) {
        let Some(g) = self.ruler_geometry() else { return };
        let p = self.mouse;
        let at = self.ruler_place(&g, p.0);
        let removing = p.1 < g.rect[1] - REMOVE_PX || p.1 > g.rect[3] + REMOVE_PX;
        let Some(drag) = self.typing.tab_ruler.drag.as_mut() else { return };
        if drag.stop.at == at && drag.removing == removing {
            return;
        }
        drag.stop.at = at;
        drag.removing = removing;
        self.tab_ruler_apply(true);
    }

    pub fn tab_ruler_release(&mut self) {
        self.tab_ruler_apply(true);
        self.typing.tab_ruler.drag = None;
        self.right.text_step = None;
        if let Some(e) = self.typing.edit.as_mut() {
            e.break_burst();
        }
        self.redraw();
    }

    /// The dragged stop put into the list (sorted), applied as this drag's step.
    fn tab_ruler_apply(&mut self, live: bool) {
        let Some(drag) = &self.typing.tab_ruler.drag else { return };
        let mut stops = drag.others.clone();
        let mut selected = None;
        if !drag.removing {
            let stop = drag.stop.clone();
            // A stop on the same place is replaced.
            stops.retain(|s| s.at != stop.at);
            stops.push(stop.clone());
            stops.sort_by_key(|s| s.at.units());
            selected = stops.iter().position(|s| *s == stop);
        }
        self.typing.tab_ruler.selected = selected;
        self.set_paragraph_tabs(stops, live);
    }

    /// The selected paragraphs' stops (one undo step; `live`: joined to the
    /// drag's earlier change).
    pub fn set_paragraph_tabs(&mut self, stops: Vec<TabStop>, live: bool) {
        if self.ruler_stops().as_ref() == Some(&stops) && !live {
            return;
        }
        self.style_text(TextWhat::Paragraphs(ParagraphChange::Tabs(stops)), live);
    }

    /// The ruler over the canvas while typing.
    pub fn tab_ruler_widgets(&self, out: &mut Widgets) {
        let Some(g) = self.ruler_geometry() else { return };
        let Some(stops) = self.ruler_stops() else { return };
        let theme = &self.theme;
        let r = g.rect;
        let items = &mut out.panel;
        items.push(UiItem::Rect { rect: [r[0] - 1.0, r[1] - 1.0, r[2] + 1.0, r[3] + 1.0], color: theme.divider, radius: 3.0 });
        items.push(UiItem::Rect { rect: r, color: theme.popup, radius: 3.0 });
        // Ticks in the document's unit, a number at each long one.
        let unit = self.session.doc.display_unit;
        let unit_pt = unit_length(unit).to_pt();
        let mut major = unit_pt;
        for m in [1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1000.0] {
            major = unit_pt * m;
            if major * g.scale >= 50.0 {
                break;
            }
        }
        let minor = [10.0, 5.0, 2.0].into_iter().map(|d| major / d).find(|m| m * g.scale >= 5.0).unwrap_or(major);
        let size = ui::small_text_size();
        // Only the ticks inside the ruler (the frame's left edge may lie
        // far outside it when zoomed in).
        let step_px = minor * g.scale;
        let first = (((r[0] - g.zero) / step_px).floor() as i64).max(0);
        let last = ((r[2] - g.zero) / step_px).ceil() as i64;
        for k in first..=last {
            let pt = k as f64 * minor;
            let x = (g.zero + pt * g.scale).round();
            if x > r[2] {
                break;
            }
            if x < r[0] {
                continue;
            }
            let long = (pt / major - (pt / major).round()).abs() < 1e-6;
            let h = if long { 8.0 } else { 3.0 };
            items.push(UiItem::Rect { rect: [x, r[1], x + 1.0, r[1] + h], color: theme.dim, radius: 0.0 });
            if long && k > 0 {
                let value = pt / unit_pt;
                let text = format!("{}", (value * 1000.0).round() / 1000.0);
                // A number that would run past the ruler's end is left out.
                if x + 2.0 + render::ui::text_width(&text, size * 0.85, 400) > r[2] - 2.0 {
                    continue;
                }
                items.push(UiItem::Text { x: x + 2.0, y: r[1] - 1.0, size: size * 0.85, weight: 400, color: theme.dim, text });
            }
        }
        // Default stops after the own ones: small dim marks.
        let last = stops.iter().map(|s| s.at.to_pt()).fold(0.0, f64::max);
        let step = DEFAULT_TAB.to_pt();
        let mut d = ((last / step).floor() + 1.0) * step;
        while g.zero + d * g.scale < r[2] {
            let x = (g.zero + d * g.scale).round();
            if x < r[0] {
                d += step;
                continue;
            }
            items.push(UiItem::Rect { rect: [x, r[3] - 4.0, x + 1.0, r[3]], color: theme.dim, radius: 0.0 });
            d += step;
        }
        // The stops (the dragged one too, unless it is being removed).
        let mut shown: Vec<(TabStop, bool)> = Vec::new();
        match &self.typing.tab_ruler.drag {
            Some(drag) => {
                shown.extend(drag.others.iter().map(|s| (s.clone(), false)));
                if !drag.removing {
                    shown.push((drag.stop.clone(), true));
                }
            }
            None => {
                let sel = self.typing.tab_ruler.selected;
                shown.extend(stops.iter().enumerate().map(|(i, s)| (s.clone(), Some(i) == sel)));
            }
        }
        for (stop, selected) in shown {
            let x = (g.zero + stop.at.to_pt() * g.scale).round();
            if x < r[0] - 1.0 || x > r[2] + 1.0 {
                continue;
            }
            let color = if selected { theme.active } else { theme.text };
            marker(items, x, r[3] - 2.0, stop.kind, color);
        }
        // The kind buttons.
        for (i, b) in g.buttons.iter().enumerate() {
            let chosen = self.typing.tab_ruler.kind == KINDS[i];
            items.push(UiItem::Rect { rect: [b[0] - 1.0, b[1] - 1.0, b[2] + 1.0, b[3] + 1.0], color: theme.divider, radius: 3.0 });
            items.push(UiItem::Rect { rect: *b, color: if chosen { theme.active } else { theme.popup }, radius: 3.0 });
            let color = if chosen { theme.active_text } else { theme.text };
            marker(items, ((b[0] + b[2]) / 2.0).round(), b[3] - 6.0, KINDS[i], color);
        }
    }
}

/// One of the document's units in points' terms (1 mm, 1 cm, 1 pt, 1 in, 1 px).
fn unit_length(unit: Unit) -> Length {
    match unit {
        Unit::Mm => Length::from_mm(1.0),
        Unit::Cm => Length::from_mm(10.0),
        Unit::Pt => Length::from_pt(1.0),
        Unit::In => Length::from_pt(72.0),
        Unit::Px => unit.step(),
    }
}

/// A stop's mark: a short upright line with a foot showing its kind
/// (left: foot to the right, right: to the left, center: both sides,
/// decimal: both sides and a dot).
fn marker(items: &mut Vec<UiItem>, x: f64, bottom: f64, kind: TabKind, color: Rgba) {
    let rect = |items: &mut Vec<UiItem>, r: [f64; 4]| items.push(UiItem::Rect { rect: r, color, radius: 0.0 });
    rect(items, [x - 1.0, bottom - 10.0, x + 1.0, bottom]);
    match kind {
        TabKind::Left => rect(items, [x - 1.0, bottom - 2.0, x + 6.0, bottom]),
        TabKind::Right => rect(items, [x - 6.0, bottom - 2.0, x + 1.0, bottom]),
        TabKind::Center => rect(items, [x - 5.0, bottom - 2.0, x + 5.0, bottom]),
        TabKind::Decimal(_) => {
            rect(items, [x - 5.0, bottom - 2.0, x + 5.0, bottom]);
            rect(items, [x + 3.0, bottom - 7.0, x + 5.0, bottom - 5.0]);
        }
    }
}
