//! The right panel of the new window (Step 13d-1): the document's unit,
//! position and size (each object, and the selection as a whole), fill,
//! outline and corners, built from our own panel controls. Every change is
//! one undo step (`editor::props`); dragging a field's label changes the
//! number (Shift: bigger steps, Ctrl: finer) and the color picker can be
//! dragged, each drag also one undo step. Its left edge can be dragged to
//! make it wider (remembered).

use crate::bars::TOOLBAR_H;
use crate::App;
use document::edit::Command;
use document::model::{Color, Id, Join, ObjectKind};
use document::units::{Length, Unit};
use editor::input::{hex_of, parse_hex_color, parse_length_at};
use editor::props::{self, Change, Shared};
use ui::{tr, icon, ChoiceOption, Control, FieldKey, Icon, Panel, PanelEvent, PanelState, Widgets};
use winit::keyboard::{Key, NamedKey};

pub const MIN_WIDTH: f64 = 220.0;
pub const MAX_WIDTH: f64 = 480.0;
const EDGE_GRAB_PX: f64 = 4.0;
const PAD: f64 = 12.0;
const ROW: f64 = 32.0;
const FIELD_H: f64 = 26.0;
/// Dragging a label: one step of the unit per this many pixels.
const SCRUB_PX: f64 = 4.0;
const TOUCHPAD_SPEED: f64 = 2.0;
const WHEEL_STEP: f64 = 60.0;
/// A shape's fill or outline when switched on.
const NEW_FILL: Color = Color { r: 217, g: 217, b: 217 };
const NEW_OUTLINE: Color = Color { r: 0, g: 0, b: 0 };

// Control ids.
const UNITS: u32 = 1;
const X: u32 = 10;
const Y: u32 = 11;
const W: u32 = 12;
const H: u32 = 13;
const LINK: u32 = 14;
const ANGLE: u32 = 15;
const FLIP_H: u32 = 16;
const FLIP_V: u32 = 17;
const WHOLE_ANGLE: u32 = 26;
const OPACITY: u32 = 18;
const WHOLE_X: u32 = 20;
const WHOLE_Y: u32 = 21;
const WHOLE_W: u32 = 22;
const WHOLE_H: u32 = 23;
/// The gap between objects in a row or column (all gaps equal).
const GAP: u32 = 24;
const GAP_ROWS: u32 = 25;
const FILL_ON: u32 = 30;
const FILL_SWATCH: u32 = 31;
const FILL_HEX: u32 = 32;
const OUTLINE_ON: u32 = 40;
const OUTLINE_SWATCH: u32 = 41;
const OUTLINE_HEX: u32 = 42;
const OUTLINE_WIDTH: u32 = 43;
const CORNERS: u32 = 50;
const CORNER_SIZE: u32 = 51;

/// A movement of a panel drag that waits for the next picture.
pub enum Late {
    /// A label: its id, and how far it was dragged.
    Scrub(u32, f64),
    /// A slider or the colour picker: where the mouse is.
    Held((f64, f64)),
}

#[derive(Default)]
pub struct RightPanel {
    pub state: PanelState,
    /// The px document's three numbers, most recently typed first (Step 20b).
    pub px_order: crate::page_panel::PxOrder,
    /// How far the panel is scrolled down (window pixels).
    pub scroll: f64,
    /// Dragging the panel's edge: where it started and the width then.
    resizing: Option<(f64, f64)>,
    /// Width and height change together (in proportion).
    linked: bool,
    /// A label drag of a count (columns, rows): the count when it started.
    scrub_count: Option<u32>,
    /// A label drag of the angle: the angle (degrees) when it started.
    angle_scrub: Option<f64>,
    /// A label drag of the opacity: the opacity (percent) when it started.
    opacity_scrub: Option<f64>,
    /// A label drag of the picture's ppi or tile size: the value when it started.
    pub image_scrub: Option<f64>,
    /// The endless label drag: how far the mouse has moved in all, where it
    /// last was, whether the pointer is locked (hidden, moves reported as
    /// raw motion), and the drawn pointer that wraps round the window.
    scrub_dx: f64,
    scrub_last: f64,
    scrub_locked: bool,
    fake_pointer: Option<(f64, f64)>,
    /// Margins / bleed: all four sides together.
    pub margins_linked: bool,
    /// Document and page sizes: width and height keep their proportion
    /// (off by default: a side never changes by itself).
    pub size_linked: bool,
    /// A text drag (weight slider, size label): its last undo step, and the
    /// value it started from.
    pub text_step: Option<u64>,
    pub text_scrub_start: Option<f64>,
    /// The font list, open beside the panel.
    pub font_list: Option<crate::text_panel::FontList>,
    /// The Typography list, open beside the panel.
    pub typography: bool,
    /// The Line style window, open beside the panel (Step 17b); where its
    /// button was last placed; a label drag's starting length (pt).
    pub line_style: bool,
    pub line_y: std::cell::Cell<f64>,
    pub line_scrub: Option<f64>,
    /// The arrowheads' sizes are set separately (off = both together).
    pub arrow_unlinked: bool,
    /// File > Export… (Step 18a).
    pub export: crate::export::ExportState,
    /// Its page (0 Letters, 1 Paragraph), the paragraph spacing split into
    /// Before / After, and the indents shown.
    pub typo_page: usize,
    pub space_custom: bool,
    pub indents_open: bool,
    /// The tab stops part of the Paragraph page is open (Step 19a).
    pub tabs_open: bool,
    /// The Details page's full list of the font's options is open.
    pub features_open: bool,
    /// How far the Typography window's contents are scrolled (when taller than the window).
    pub typo_scroll: f64,
    /// Where the Typography button was last placed (the list opens level
    /// with it).
    pub typography_y: std::cell::Cell<f64>,
    /// Auto layout padding: four fields instead of two; all four together.
    pub padding_open: bool,
    pub padding_linked: bool,
    pub bleed_linked: bool,
    /// A label drag: the field's value when it started.
    scrub_start: Option<Length>,
    /// The last label or picker drag change is in the history; the next
    /// one replaces it (so a whole drag is one undo step).
    pub live_step: bool,
    /// Step 22: "Columns and pages" is open; the wrap distances are set
    /// one by one; a label drag's start, and the undo step of a wrap drag.
    pub flow_open: bool,
    /// A drag's latest movement, not carried out yet.
    pub late: Option<Late>,
    /// A linked frame as it was before a label drag of its place or size.
    pub frame_before: Option<editor::flow::FrameBefore>,
    /// Chosen for this text (its first frame): do frame settings change all
    /// its frames? (Not chosen: in a book yes, for frames linked by hand no.)
    pub all_frames: Option<(document::model::Id, bool)>,
    pub wrap_apart: bool,
    pub flow_scrub: Option<i64>,
    pub wrap_step: Option<u64>,
    /// The named text style being renamed (its id), Step 19c.
    pub style_rename: Option<String>,
}

/// The gap fields: which gaps they change.
fn gap_axis(id: u32) -> Option<editor::spacing::Axis> {
    match id {
        GAP => Some(editor::spacing::Axis::Row),
        GAP_ROWS => Some(editor::spacing::Axis::Column),
        _ => None,
    }
}

impl App {
    /// The right panel's width (0 when the panels are hidden).
    pub fn right_width(&self) -> f64 {
        if self.settings.panels_hidden {
            0.0
        } else {
            match self.history_width() {
                Some(w) => w,
                None => self.settings.right_panel_width.clamp(MIN_WIDTH, MAX_WIDTH),
            }
        }
    }

    /// The panel's left edge (window pixels).
    fn right_left(&self) -> f64 {
        self.window_size().0 - self.right_width()
    }

    pub fn on_right_panel(&self, p: (f64, f64)) -> bool {
        let w = self.right_width();
        (w > 0.0 && p.1 >= TOOLBAR_H && p.0 >= self.right_left() - EDGE_GRAB_PX) || self.on_typography(p) || self.on_line_style(p)
    }

    fn on_right_edge(&self, p: (f64, f64)) -> bool {
        !self.on_typography(p) && !self.on_line_style(p)
            && self.right_width() > 0.0 && p.1 >= TOOLBAR_H && (p.0 - self.right_left()).abs() <= EDGE_GRAB_PX
    }

    /// The panel holds the mouse (its edge, a label drag, a picker drag).
    pub fn right_holding(&self) -> bool {
        self.right.resizing.is_some() || self.right.state.holding()
    }

    /// Width and height are linked in the panel (handles keep the proportion).
    pub fn right_linked(&self) -> bool {
        self.right.linked
    }

    /// The color picker is open (it lies over the canvas: clicks go to it).
    pub fn picker_open(&self) -> bool {
        self.right.state.picker.is_some()
    }

    /// A field of the panel is being typed in (keys go to it).
    pub fn right_typing(&self) -> bool {
        self.right.state.editing.is_some() || self.right.state.picker.as_ref().is_some_and(|k| k.hex_focus)
    }

    fn unit(&self) -> Unit {
        self.session.doc.unit()
    }

    pub fn selected_props(&self) -> Option<props::Props> {
        props::read(&self.session.doc, &self.canvas.tool.selection.ids, self.canvas.tool.reference)
    }

    /// Any selected object with a fill and outline (text has its own styles).
    fn has_shapes(&self) -> bool {
        fn shape(o: &document::model::Object) -> bool {
            match &o.kind {
                ObjectKind::Text(_) => false,
                ObjectKind::Group(g) => g.children.iter().any(shape),
                _ => true,
            }
        }
        let doc = &self.session.doc;
        self.canvas.tool.selection.ids.iter().filter_map(|id| doc.find_object(*id)).any(shape)
    }

    /// The panel's controls as they are now (scrolled).
    pub fn right_controls(&self) -> Panel {
        if self.history_open() {
            return self.history_controls();
        }
        let mut c = Vec::new();
        let width = self.right_width();
        if width <= 0.0 {
            return Panel { controls: c };
        }
        let left = self.right_left() + PAD;
        let right = self.right_left() + width - PAD;
        let mut y = TOOLBAR_H + 8.0 - self.right.scroll;
        let unit = self.unit();
        let fmt = |v: Shared<Length>| match v {
            Shared::Same(l) => unit.format(l),
            Shared::Mixed => tr!("mixed"),
        };
        let row = |y: f64| [left, y + (ROW - FIELD_H) / 2.0, right, y + (ROW + FIELD_H) / 2.0];
        let heading = |text: &str, y: f64, c: &mut Vec<Control>| c.push(Control::Heading { rect: [left, y, right, y + ROW], text: text.into() });
        // Two labelled fields side by side (and room for a button at the end).
        let pair = |a: (u32, &str, String), b: (u32, &str, String), y: f64, end: f64, c: &mut Vec<Control>| {
            let r = row(y);
            let half = (r[2] - end - r[0] - 8.0) / 2.0;
            for (i, (id, label, text)) in [a, b].into_iter().enumerate() {
                let x0 = r[0] + i as f64 * (half + 8.0);
                c.push(Control::Field {
                    id,
                    rect: [x0 + 18.0, r[1], x0 + half, r[3]],
                    text,
                    label: Some((label.to_string(), [x0, r[1], x0 + 16.0, r[3]])),
                    scrub: true,
                });
            }
        };

        // The document's unit.
        let units: Vec<ChoiceOption> = Unit::ALL.iter().map(|u| ChoiceOption { icon: None, text: Some(u.name().into()), tip: String::new() }).collect();
        c.push(Control::Note { rect: [left, y, left + 50.0, y + ROW], text: tr!("panel-units"), dim: true });
        let r = row(y);
        c.push(Control::Choice { id: UNITS, rect: [left + 56.0, r[1], right, r[3]], options: units, selected: Unit::ALL.iter().position(|u| u.same_kind(unit)) });
        y = self.detached_rows(&mut c, crate::items::OF_UNIT, y + ROW, left, right) + 8.0;

        let Some(p) = self.selected_props() else {
            // Nothing selected: the page settings.
            self.page_controls(&mut c, y, left, right);
            self.export_section(&mut c, left, right);
            ui::fit_labels(&mut c);
            return Panel { controls: c };
        };

        if document::items::far_from_pages(&self.session.doc, &self.canvas.tool.selection.ids) {
            for line in crate::text_panel::wrap(&tr!("far-note"), right - left) {
                c.push(Control::Note { rect: [left, y, right, y + 20.0], text: line, dim: true });
                y += 20.0;
            }
            y += 8.0;
        }
        heading(&tr!("panel-position-size"), y, &mut c);
        y += ROW;
        pair((X, &tr!("size-x"), fmt(p.x)), (Y, &tr!("size-y"), fmt(p.y)), y, 0.0, &mut c);
        y += ROW;
        pair((W, &tr!("size-w"), fmt(p.w)), (H, &tr!("size-h"), fmt(p.h)), y, 30.0, &mut c);
        let r = row(y);
        c.push(Control::IconButton {
            id: LINK,
            rect: [right - 26.0, r[1], right, r[3]],
            icon: icon(if self.right.linked { Icon::Link } else { Icon::Unlink }),
            active: self.right.linked,
            tip: tr!("panel-link-size"),
        });
        y += ROW;
        // The angle (shapes and text frames) and the two flips (anything).
        let r = row(y);
        let half = (r[2] - 30.0 - r[0] - 8.0) / 2.0;
        if let Some(angle) = p.angle {
            let text = match angle {
                Shared::Same(a) => format_angle(a),
                Shared::Mixed => tr!("mixed"),
            };
            c.push(Control::Field {
                id: ANGLE,
                rect: [r[0] + 44.0, r[1], r[0] + half, r[3]],
                text,
                label: Some((tr!("size-angle"), [r[0], r[1], r[0] + 42.0, r[3]])),
                scrub: true,
            });
        }
        let fx = r[0] + half + 8.0;
        // (Lucide 1.78 draws "flip-vertical-2" with the mirror line upright,
        // which is what flipping left to right looks like, and the other way round.)
        // Lit while the selection is mirrored that way.
        let flips = [(FLIP_H, Icon::FlipVertical2, tr!("panel-flip-horizontal"), p.flipped.0), (FLIP_V, Icon::FlipHorizontal2, tr!("panel-flip-vertical"), p.flipped.1)];
        for (k, (id, glyph, tip, active)) in flips.into_iter().enumerate() {
            let x0 = fx + k as f64 * 32.0;
            c.push(Control::IconButton { id, rect: [x0, r[1], x0 + 26.0, r[3]], icon: icon(glyph), active, tip });
        }
        y += ROW;
        // Opacity (Step 17a): each object fades as one piece.
        let r = row(y);
        let text = match p.opacity {
            Shared::Same(v) => format_percent(v),
            Shared::Mixed => tr!("mixed"),
        };
        c.push(Control::Field {
            id: OPACITY,
            rect: [r[0] + 60.0, r[1], r[0] + half, r[3]],
            text,
            label: Some((tr!("panel-opacity"), [r[0], r[1], r[0] + 58.0, r[3]])),
            scrub: true,
        });
        y += ROW;
        if let Some(whole) = p.whole {
            heading(&tr!("panel-whole"), y, &mut c);
            y += ROW;
            pair((WHOLE_X, &tr!("size-x"), unit.format(whole.x)), (WHOLE_Y, &tr!("size-y"), unit.format(whole.y)), y, 0.0, &mut c);
            y += ROW;
            pair((WHOLE_W, &tr!("size-w"), unit.format(whole.w)), (WHOLE_H, &tr!("size-h"), unit.format(whole.h)), y, 30.0, &mut c);
            y += ROW;
            // Turning the selection as one.
            if p.angle.is_some() {
                let r = row(y);
                let half = (r[2] - 30.0 - r[0] - 8.0) / 2.0;
                // How far it was turned as one since it was selected (0
                // turns it back), like Figma.
                let text = format_angle(self.canvas.tool.whole_angle());
                c.push(Control::Field {
                    id: WHOLE_ANGLE,
                    rect: [r[0] + 44.0, r[1], r[0] + half, r[3]],
                    text,
                    label: Some((tr!("size-angle"), [r[0], r[1], r[0] + 42.0, r[3]])),
                    scrub: true,
                });
                y += ROW;
            }
            // The gaps between columns (↔) and between rows (↕).
            if let Some(sp) = self.selection_spacing().filter(|sp| sp.frame.is_none()) {
                use editor::spacing::Axis;
                let fields: Vec<(u32, String, Axis)> = [(GAP, tr!("layout-gap-across"), Axis::Row), (GAP_ROWS, tr!("layout-gap-down"), Axis::Column)]
                    .into_iter()
                    .filter(|f| sp.has(f.2))
                    .collect();
                let r = row(y);
                let n = fields.len() as f64;
                let w = (r[2] - r[0] - 8.0 * (n - 1.0)) / n;
                for (k, (id, label, axis)) in fields.into_iter().enumerate() {
                    let x0 = r[0] + k as f64 * (w + 8.0);
                    let text = sp.equal_gap(axis).map_or(tr!("mixed"), |g| unit.format(g));
                    c.push(Control::Field { id, rect: [x0 + 50.0, r[1], x0 + w, r[3]], text, label: Some((label, [x0, r[1], x0 + 48.0, r[3]])), scrub: true });
                }
                y += ROW;
            }
        }

        // (A canvas among them: it has a place, but no fill or outline.)
        if self.canvas.tool.selected(&self.session.doc).iter().any(|o| editor::across::is_canvas(o)) {
            ui::fit_labels(&mut c);
            return Panel { controls: c };
        }
        // Text, then auto layout (or the button that adds it).
        y = self.text_controls(&mut c, y + 4.0, left, right);
        self.typography_controls(&mut c);
        self.line_controls(&mut c);
        if !self.is_editing_text() {
            y = self.layout_controls(&mut c, y + 4.0, left, right);
            y = self.wrap_controls(&mut c, y + 4.0, left, right);
        }

        // Fill, outline and corners (not while typing).
        if self.has_shapes() && !self.is_editing_text() {
            // Fill and outline: a switch, the color square and its hex.
            let color_row = |on_id: u32, swatch_id: u32, hex_id: u32, label: &str, value: Shared<Option<Color>>, y: f64, c: &mut Vec<Control>| {
                let r = row(y);
                let on = matches!(value, Shared::Same(Some(_)) | Shared::Mixed);
                c.push(Control::Toggle { id: on_id, rect: [r[0], r[1], r[0] + 100.0, r[3]], label: label.into(), on });
                let (color, mixed, hex) = match value {
                    Shared::Same(Some(k)) => (Some([k.r, k.g, k.b]), false, hex_of(k)),
                    Shared::Same(None) => (None, false, String::new()),
                    Shared::Mixed => (None, true, tr!("mixed")),
                };
                let sx = r[0] + 104.0;
                c.push(Control::Swatch { id: swatch_id, rect: [sx, r[1], sx + FIELD_H, r[3]], color, mixed });
                c.push(Control::Field { id: hex_id, rect: [sx + FIELD_H + 6.0, r[1], r[2], r[3]], text: hex, label: None, scrub: false });
            };
            y += 4.0;
            color_row(FILL_ON, FILL_SWATCH, FILL_HEX, &tr!("panel-fill"), p.fill, y, &mut c);
            y += ROW;
            // The picture fill (Step 15b): mode, ppi, replace / remove.
            y = self.image_controls(&mut c, y, left, right);
            color_row(OUTLINE_ON, OUTLINE_SWATCH, OUTLINE_HEX, &tr!("panel-outline"), p.outline, y, &mut c);
            y += ROW;
            let width_text = match p.width {
                Shared::Same(Some(w)) => unit.format(w),
                Shared::Same(None) => String::new(),
                Shared::Mixed => tr!("mixed"),
            };
            let r = row(y);
            c.push(Control::Field {
                id: OUTLINE_WIDTH,
                rect: [r[0] + 104.0, r[1], r[2], r[3]],
                text: width_text,
                label: Some((tr!("panel-outline-width"), [r[0], r[1], r[0] + 100.0, r[3]])),
                scrub: true,
            });
            y += ROW;
            // Dashes, ends and place (Step 17b), in a window beside the panel.
            if !matches!(p.outline, Shared::Same(None)) {
                let r = row(y);
                self.right.line_y.set(r[1]);
                c.push(Control::Button { id: crate::line_panel::OPEN, rect: [r[0] + 104.0, r[1], r[2], r[3]], text: tr!("line-style-button") });
                y += ROW;
            }
            y += 4.0;
            // Corners.
            let joins = [Join::Sharp, Join::Round, Join::Cut];
            let options = [tr!("panel-sharp"), tr!("panel-round"), tr!("panel-cut")]
                .into_iter()
                .map(|t| ChoiceOption { icon: None, text: Some(t), tip: String::new() })
                .collect();
            let r = row(y);
            let selected = match p.corner {
                Shared::Same(j) => joins.iter().position(|x| *x == j),
                Shared::Mixed => None,
            };
            c.push(Control::Note { rect: [r[0], y, r[0] + 60.0, y + ROW], text: tr!("panel-corners"), dim: true });
            c.push(Control::Choice { id: CORNERS, rect: [r[0] + 104.0, r[1], r[2], r[3]], options, selected });
            if let Some(size) = p.corner_size {
                y += ROW;
                let r = row(y);
                c.push(Control::Field {
                    id: CORNER_SIZE,
                    rect: [r[0] + 104.0, r[1], r[2], r[3]],
                    text: fmt(size),
                    label: Some((tr!("panel-corner-size"), [r[0], r[1], r[0] + 100.0, r[3]])),
                    scrub: true,
                });
            }
        }
        self.export_section(&mut c, left, right);
        // Labels wider than their slots (fonts differ between systems) get room.
        ui::fit_labels(&mut c);
        Panel { controls: c }
    }

    /// The Export section below everything else in the panel (not the
    /// windows beside it: the Typography and Line style windows).
    fn export_section(&self, c: &mut Vec<Control>, left: f64, right: f64) {
        let in_panel = |r: [f64; 4]| r[0] >= left - 8.0;
        let bottom = c.iter().map(|k| k.rect()).filter(|r| in_panel(*r)).map(|r| r[3]).fold(TOOLBAR_H + 8.0 - self.right.scroll, f64::max);
        self.export_controls(c, bottom + 12.0, left, right);
    }

    // --- The mouse -------------------------------------------------------------------

    pub fn right_press(&mut self, p: (f64, f64)) {
        // (Typing goes on: the text section styles the text being typed.)
        if self.on_right_edge(p) && !self.picker_open() {
            self.right.resizing = Some((p.0, self.right_width()));
            return;
        }
        let panel = self.right_controls();
        let shift = self.canvas.shift;
        let events = panel.press(&mut self.right.state, p, shift);
        self.right_events(events);
        self.redraw();
    }

    pub fn right_moved(&mut self, p: (f64, f64)) {
        if let Some((start_x, start_w)) = self.right.resizing {
            let width = start_w - (p.0 - start_x);
            if self.history_open() {
                self.settings.history_width = Some(width.max(MIN_WIDTH));
            } else {
                self.settings.right_panel_width = width.clamp(MIN_WIDTH, MAX_WIDTH);
            }
            self.canvas_area_changed();
            return;
        }
        // A label drag never stops at the window's edge (Figma): with the
        // pointer locked the raw motion drives it (`right_motion`); else the
        // pointer jumps to the other side and the drag goes on.
        if let Some((id, _)) = self.right.state.scrub {
            if self.right.scrub_locked {
                return;
            }
            let (w, _) = self.window_size();
            self.right.scrub_dx += p.0 - self.right.scrub_last;
            self.right.scrub_last = p.0;
            let jump = if p.0 <= 1.0 { Some(w - 3.0) } else if p.0 >= w - 1.0 { Some(3.0) } else { None };
            if let (Some(x), Some(win)) = (jump, self.window()) {
                if win.set_cursor_position(winit::dpi::LogicalPosition::new(x, p.1).into()).is_ok() {
                    self.right.scrub_last = x;
                }
            }
            let dx = self.right.scrub_dx;
            self.right.late = Some(Late::Scrub(id, dx));
            self.redraw();
            return;
        }
        // A slider or the colour picker held: with the next picture too.
        if self.right.state.holding() {
            self.right.late = Some(Late::Held(p));
            self.redraw();
            return;
        }
        self.right_moved_now(p);
    }

    /// The last movement of a panel drag, once per picture (`catch_up`): a
    /// mouse reports far more often than anything can be laid out.
    pub fn right_catch_up(&mut self) {
        if self.right.late.is_some() && self.wide_now() {
            return self.across(|app| app.right_catch_up());
        }
        match self.right.late.take() {
            Some(Late::Scrub(id, dx)) => self.right_events(vec![PanelEvent::Scrub(id, dx)]),
            Some(Late::Held(p)) => self.right_moved_now(p),
            None => {}
        }
    }

    fn right_moved_now(&mut self, p: (f64, f64)) {
        let panel = self.right_controls();
        let hot = self.right.state.hot;
        let events = panel.moved(&mut self.right.state, p);
        let had = !events.is_empty() || (hot != self.right.state.hot && self.history_open());
        self.right_events(events);
        if had {
            self.redraw();
        }
    }

    pub fn right_release(&mut self) {
        if self.right.resizing.take().is_some() {
            if let Err(e) = self.settings.save() {
                eprintln!("Could not save the settings: {e}");
            }
            return;
        }
        let panel = self.right_controls();
        let events = panel.release(&mut self.right.state);
        self.right_events(events);
        self.redraw();
    }

    /// A label drag starts: lock the pointer where it is and hide it (the
    /// drawn pointer takes over), if the system allows.
    pub fn begin_endless_drag(&mut self) {
        self.right.scrub_dx = 0.0;
        self.right.scrub_last = self.mouse.0;
        self.right.fake_pointer = Some(self.mouse);
        self.right.scrub_locked = self.window().is_some_and(|w| w.set_cursor_grab(winit::window::CursorGrabMode::Locked).is_ok());
        if self.right.scrub_locked {
            if let Some(w) = self.window() {
                w.set_cursor_visible(false);
            }
        }
    }

    /// The label drag ends: the real pointer comes back where the drawn one is.
    pub fn end_endless_drag(&mut self) {
        if self.right.scrub_locked {
            if let (Some(w), Some((x, y))) = (self.window(), self.right.fake_pointer) {
                let _ = w.set_cursor_position(winit::dpi::LogicalPosition::new(x, y).into());
                let _ = w.set_cursor_grab(winit::window::CursorGrabMode::None);
                w.set_cursor_visible(true);
            }
        }
        self.right.scrub_locked = false;
        self.right.fake_pointer = None;
        self.redraw();
    }

    /// Raw pointer motion (while the pointer is locked for a label drag):
    /// the drag goes on, the drawn pointer wraps round the window.
    pub fn right_motion(&mut self, dx: f64) {
        let (Some((id, _)), true) = (self.right.state.scrub, self.right.scrub_locked) else { return };
        self.right.scrub_dx += dx;
        let (w, _) = self.window_size();
        if let Some(f) = self.right.fake_pointer.as_mut() {
            f.0 = (f.0 + dx).rem_euclid(w.max(1.0));
        }
        let total = self.right.scrub_dx;
        self.right.late = Some(Late::Scrub(id, total));
        self.redraw();
    }

    /// The pointer shape over the panel.
    pub fn right_cursor(&self, p: (f64, f64)) -> winit::cursor::CursorIcon {
        use winit::cursor::CursorIcon;
        if self.right.resizing.is_some() || self.on_right_edge(p) || self.right.state.scrub.is_some() || self.right_controls().on_scrub_label(p) {
            CursorIcon::EwResize
        } else {
            CursorIcon::Default
        }
    }

    pub fn right_scroll(&mut self, dy_lines: Option<f64>, dy_pixels: Option<f64>) {
        let dy = dy_lines.map(|l| l * WHEEL_STEP).or(dy_pixels.map(|p| p * TOUCHPAD_SPEED)).unwrap_or(0.0);
        if self.history_open() {
            self.history_scroll(-dy);
            return;
        }
        self.right.scroll = (self.right.scroll - dy).clamp(0.0, 2000.0);
        // Never further than the last control.
        let (_, h) = self.window_size();
        let controls = self.right_controls().controls;
        let bottom = controls.iter().map(|c| c.rect()[3]);
        let last = bottom.fold(0.0, f64::max);
        if last < h - 20.0 {
            self.right.scroll = (self.right.scroll - (h - 20.0 - last)).max(0.0);
        }
        self.redraw();
    }

    /// A click outside the panel while typing in a field applies the field.
    pub fn right_commit(&mut self) {
        if self.wide_now() {
            return self.across(|app| app.right_commit());
        }
        let panel = self.right_controls();
        let mut events = Vec::new();
        panel.commit(&mut self.right.state, &mut events);
        self.right_events(events);
    }

    // --- Keys ----------------------------------------------------------------------

    /// Keys while typing in a field: Enter applies, Esc drops the typing, Tab
    /// goes to the next field; Ctrl+Z drops the typing (the next one undoes).
    pub fn right_key(&mut self, key: &Key<&str>, letter: Option<char>, text: Option<&str>) {
        let (shift, ctrl) = (self.canvas.shift, self.canvas.ctrl);
        // The picker's hex field: Enter applies the color, Esc leaves it.
        if let Some(picker) = self.right.state.picker.as_mut().filter(|k| k.hex_focus) {
            let field_key = match key {
                Key::Named(NamedKey::Enter) => {
                    let (id, text) = (picker.id, picker.hex.text.clone());
                    self.right_events(vec![PanelEvent::PickerHex(id, text)]);
                    self.redraw();
                    return;
                }
                Key::Named(NamedKey::Escape) => {
                    picker.hex_focus = false;
                    self.redraw();
                    return;
                }
                Key::Named(NamedKey::ArrowLeft) => Some(FieldKey::Left),
                Key::Named(NamedKey::ArrowRight) => Some(FieldKey::Right),
                Key::Named(NamedKey::Home) => Some(FieldKey::Home),
                Key::Named(NamedKey::End) => Some(FieldKey::End),
                Key::Named(NamedKey::Backspace) => Some(FieldKey::Backspace),
                Key::Named(NamedKey::Delete) => Some(FieldKey::Delete),
                _ if ctrl && letter == Some('a') => Some(FieldKey::SelectAll),
                _ => None,
            };
            match field_key {
                Some(k) => picker.hex.key(k, shift, ctrl),
                None => {
                    if let Some(t) = text.filter(|_| !ctrl) {
                        picker.hex.insert(t);
                    }
                }
            }
            self.redraw();
            return;
        }
        let panel = self.right_controls();
        let mut events = Vec::new();
        let field_key = match key {
            Key::Named(NamedKey::Enter) => {
                panel.commit(&mut self.right.state, &mut events);
                None
            }
            Key::Named(NamedKey::Escape) => {
                self.right.state.editing = None;
                None
            }
            Key::Named(NamedKey::Tab) => {
                panel.tab(&mut self.right.state, shift, &mut events);
                None
            }
            _ if ctrl && letter == Some('z') => {
                self.right.state.editing = None;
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
                if let (Some(t), Some((_, f))) = (text.filter(|_| !ctrl), self.right.state.editing.as_mut()) {
                    f.insert(t);
                }
                None
            }
        };
        if let (Some(k), Some((_, f))) = (field_key, self.right.state.editing.as_mut()) {
            f.key(k, shift, ctrl);
        }
        self.right_events(events);
        self.redraw();
    }

    /// Esc with the picker open closes it.
    pub fn close_picker(&mut self) -> bool {
        self.right.state.picker.take().is_some()
    }

    // --- Changes -----------------------------------------------------------------------

    pub fn right_events(&mut self, events: Vec<PanelEvent>) {
        for e in events {
            if self.history_open() {
                self.history_event(e);
                continue;
            }
            match e {
                PanelEvent::Commit(id, text) if crate::page_panel::is_page_id(id) => self.page_commit(id, &text),
                PanelEvent::ScrubStart(id) if crate::page_panel::is_page_id(id) => {
                    self.page_typed(id);
                    self.right.live_step = false;
                    self.right.scrub_start = self.page_value(id);
                    self.right.scrub_count = self.page_count(id);
                    self.begin_endless_drag();
                }
                PanelEvent::Scrub(id, dx) if crate::page_panel::is_page_id(id) => {
                    // The previous change of this drag is taken back first.
                    let session = &mut self.session;
                    if self.right.live_step {
                        let _ = session.history.take_back(&mut session.doc);
                        self.right.live_step = false;
                    }
                    let command = if let Some(n0) = self.right.scrub_count {
                        // Counts: one more per 8 pixels (Shift: 10 more).
                        let steps = (dx / (2.0 * SCRUB_PX)).round() as i64 * if self.canvas.shift { 10 } else { 1 };
                        let n = (n0 as i64 + steps).clamp(1, crate::page_panel::page_count_max(id) as i64) as u32;
                        self.page_count_command(id, n)
                    } else if let Some(start) = self.right.scrub_start {
                        let (fine, normal, big) = self.page_scrub_unit(id).nudges();
                        let step = if self.canvas.shift { big } else if self.canvas.ctrl { fine } else { normal };
                        let value = Length::from_units(start.units() + step.units() * (dx / SCRUB_PX).round() as i64).max(Length::from_units(0));
                        self.page_length_command(id, value)
                    } else {
                        None
                    };
                    if let Some(c) = command {
                        let session = &mut self.session;
                        if session.history.execute(&mut session.doc, c).is_ok() {
                            self.right.live_step = true;
                        }
                    }
                    self.changed();
                }
                PanelEvent::Commit(id, text) if crate::export::is_export_id(id) => self.export_commit(id, &text),
                PanelEvent::ScrubStart(id) if crate::export::is_export_id(id) => self.export_scrub_start(id),
                PanelEvent::Scrub(id, dx) if crate::export::is_export_id(id) => self.export_scrub(id, dx),
                PanelEvent::ScrubEnd(id) if crate::export::is_export_id(id) => self.export_scrub_end(),
                PanelEvent::Click(id) if crate::export::is_export_id(id) => self.export_click(id),
                PanelEvent::Choose(id, i) if crate::export::is_export_id(id) => self.export_choose(id, i),
                PanelEvent::Commit(id, text) if crate::flow_panel::is_flow_id(id) => self.flow_commit(id, &text),
                PanelEvent::ScrubStart(id) if crate::flow_panel::is_flow_id(id) => self.flow_scrub_start(id),
                PanelEvent::Scrub(id, dx) if crate::flow_panel::is_flow_id(id) => self.flow_scrub(id, dx),
                PanelEvent::ScrubEnd(id) if crate::flow_panel::is_flow_id(id) => self.flow_scrub_end(),
                PanelEvent::Slide(id, v) if crate::flow_panel::is_flow_id(id) => self.flow_slide(v),
                PanelEvent::SlideEnd(id) if crate::flow_panel::is_flow_id(id) => self.right.wrap_step = None,
                PanelEvent::Click(id) if crate::flow_panel::is_flow_id(id) => self.flow_click(id),
                PanelEvent::Choose(id, i) if crate::flow_panel::is_flow_id(id) => self.flow_choose(id, i),
                PanelEvent::Commit(id, text) if crate::line_panel::is_line_id(id) => self.line_commit(id, &text),
                PanelEvent::ScrubStart(id) if crate::line_panel::is_line_id(id) => self.line_scrub_start(id),
                PanelEvent::Scrub(id, dx) if crate::line_panel::is_line_id(id) => self.line_scrub(id, dx),
                PanelEvent::ScrubEnd(id) if crate::line_panel::is_line_id(id) => self.line_scrub_end(),
                PanelEvent::Click(id) if crate::line_panel::is_line_id(id) => self.line_click(id),
                PanelEvent::Choose(id, i) if crate::line_panel::is_line_id(id) => self.line_choose(id, i),
                PanelEvent::Commit(id, text) if crate::image_panel::is_image_id(id) => self.image_commit(id, &text),
                PanelEvent::ScrubStart(id) if crate::image_panel::is_image_id(id) => self.image_scrub_start(id),
                PanelEvent::Slide(id, v) if crate::image_panel::is_image_id(id) => self.image_slide(v),
                PanelEvent::SlideEnd(id) if crate::image_panel::is_image_id(id) => self.right.live_step = false,
                PanelEvent::Color(crate::image_panel::CLEAR_SWATCH, rgb) => self.image_color(rgb, true),
                PanelEvent::PickerHex(crate::image_panel::CLEAR_SWATCH, text) => {
                    if let Some(c) = parse_hex_color(&text) {
                        if let Some(picker) = self.right.state.picker.as_mut() {
                            picker.set_rgb([c.r, c.g, c.b]);
                        }
                        self.right.live_step = false;
                        self.image_color([c.r, c.g, c.b], false);
                    }
                }
                PanelEvent::Scrub(id, dx) if crate::image_panel::is_image_id(id) => self.image_scrub(id, dx),
                PanelEvent::ScrubEnd(id) if crate::image_panel::is_image_id(id) => {
                    self.right.image_scrub = None;
                    self.right.live_step = false;
                    self.end_endless_drag();
                }
                PanelEvent::Click(id) if crate::image_panel::is_image_id(id) => self.image_click(id),
                PanelEvent::Choose(id, i) if crate::image_panel::is_image_id(id) => self.image_choose(id, i),
                PanelEvent::Commit(id, text) if crate::layout_panel::is_layout_id(id) => self.layout_commit(id, &text),
                PanelEvent::ScrubStart(id) if crate::layout_panel::is_layout_id(id) => {
                    self.right.live_step = false;
                    self.right.scrub_start = self.layout_value(id);
                    self.right.scrub_count = self.layout_count(id);
                    self.begin_endless_drag();
                }
                PanelEvent::Scrub(id, dx) if crate::layout_panel::is_layout_id(id) => {
                    let session = &mut self.session;
                    if self.right.live_step {
                        let _ = session.history.take_back(&mut session.doc);
                        self.right.live_step = false;
                    }
                    let changes = if let Some(n0) = self.right.scrub_count {
                        let steps = (dx / (2.0 * SCRUB_PX)).round() as i64 * if self.canvas.shift { 10 } else { 1 };
                        self.layout_count_changes(id, (n0 as i64 + steps).clamp(1, 1000) as u32)
                    } else if let Some(start) = self.right.scrub_start {
                        let (fine, normal, big) = self.unit().nudges();
                        let step = if self.canvas.shift { big } else if self.canvas.ctrl { fine } else { normal };
                        self.layout_changes(id, Length::from_units(start.units() + step.units() * (dx / SCRUB_PX).round() as i64))
                    } else {
                        Vec::new()
                    };
                    if self.apply_layout_changes(changes) {
                        self.right.live_step = true;
                    }
                    self.changed();
                }
                PanelEvent::Commit(id, text) if crate::text_panel::is_text_id(id) => self.text_commit(id, &text),
                PanelEvent::ScrubStart(id) if crate::text_panel::is_text_id(id) => {
                    self.right.text_scrub_start = None;
                    self.right.text_step = None;
                    self.begin_endless_drag();
                }
                PanelEvent::Scrub(id, dx) if crate::text_panel::is_text_id(id) => self.text_scrub(id, dx),
                PanelEvent::ScrubEnd(id) if crate::text_panel::is_text_id(id) => {
                    self.text_scrub_end();
                    self.end_endless_drag();
                }
                PanelEvent::Slide(id, v) => self.text_slide(id, v),
                PanelEvent::SlideEnd(_) => self.right.text_step = None,
                PanelEvent::Click(id) if crate::text_panel::is_text_id(id) => self.text_panel_click(id),
                PanelEvent::Choose(id, i) if crate::text_panel::is_text_id(id) => self.text_choose(id, i),
                PanelEvent::Color(crate::text_panel::TEXT_SWATCH, rgb) => self.text_color(rgb, true),
                PanelEvent::ColorDone(crate::text_panel::TEXT_SWATCH) => self.right.text_step = None,
                PanelEvent::PickerHex(crate::text_panel::TEXT_SWATCH, text) => {
                    if let Some(c) = parse_hex_color(&text) {
                        if let Some(picker) = self.right.state.picker.as_mut() {
                            picker.set_rgb([c.r, c.g, c.b]);
                        }
                        self.text_color([c.r, c.g, c.b], false);
                    }
                }
                PanelEvent::Click(id) if crate::layout_panel::is_layout_id(id) => self.layout_click(id),
                PanelEvent::Choose(id, i) if crate::layout_panel::is_layout_id(id) => self.layout_choose(id, i),
                PanelEvent::Click(id) if crate::items::is_detached_id(id) => self.detached_click(id),
                PanelEvent::Click(id) if crate::page_panel::is_page_id(id) => self.page_click(id),
                PanelEvent::Choose(id, i) if crate::page_panel::is_page_id(id) => self.page_choose(id, i),
                PanelEvent::Commit(OPACITY, text) => {
                    if let Some(v) = parse_percent(&text) {
                        self.apply_change(Change::Opacity(v));
                    }
                }
                // The opacity's label: 1% per 4 pixels (Shift 10, Ctrl 0.1).
                PanelEvent::ScrubStart(OPACITY) => {
                    self.right.live_step = false;
                    self.right.opacity_scrub = self.selected_props().map(|p| match p.opacity {
                        Shared::Same(v) => v as f64 / 10.0,
                        Shared::Mixed => 100.0,
                    });
                    self.begin_endless_drag();
                }
                PanelEvent::Scrub(OPACITY, dx) => {
                    let Some(start) = self.right.opacity_scrub else { continue };
                    let step = if self.canvas.shift { 10.0 } else if self.canvas.ctrl { 0.1 } else { 1.0 };
                    let value = (start + (dx / SCRUB_PX).round() * step).clamp(0.0, 100.0);
                    self.apply_live(Change::Opacity((value * 10.0).round() as u16));
                }
                PanelEvent::ScrubEnd(OPACITY) => {
                    self.right.opacity_scrub = None;
                    self.right.live_step = false;
                    self.end_endless_drag();
                }
                PanelEvent::Commit(ANGLE, text) => {
                    if let Some(degrees) = parse_angle(&text) {
                        self.apply_change(Change::Angle(degrees));
                    }
                }
                PanelEvent::Commit(WHOLE_ANGLE, text) => {
                    if let Some(degrees) = parse_angle(&text) {
                        let now = self.canvas.tool.whole_angle() as f64 / document::turn::DEGREE as f64;
                        self.apply_change(Change::WholeAngle(degrees - now));
                        self.canvas.tool.set_whole_angle((degrees * document::turn::DEGREE as f64).round() as i64);
                    }
                }
                // The angle's label: 1 degree per 4 pixels (Shift 15, Ctrl 0.1).
                PanelEvent::ScrubStart(WHOLE_ANGLE) => {
                    self.right.live_step = false;
                    self.right.angle_scrub = Some(self.canvas.tool.whole_angle() as f64 / document::turn::DEGREE as f64);
                    self.begin_endless_drag();
                }
                PanelEvent::ScrubStart(ANGLE) => {
                    self.right.live_step = false;
                    self.right.angle_scrub = self.selected_props().and_then(|p| match p.angle {
                        Some(Shared::Same(a)) => Some(a as f64 / document::turn::DEGREE as f64),
                        Some(Shared::Mixed) => Some(0.0),
                        None => None,
                    });
                    self.begin_endless_drag();
                }
                PanelEvent::Scrub(id @ (ANGLE | WHOLE_ANGLE), dx) => {
                    let Some(start) = self.right.angle_scrub else { continue };
                    let step = if self.canvas.shift { 15.0 } else if self.canvas.ctrl { 0.1 } else { 1.0 };
                    let steps = (dx / SCRUB_PX).round();
                    let value = if self.canvas.shift { (start / 15.0).round() * 15.0 + steps * step } else { start + steps * step };
                    if id == ANGLE {
                        self.apply_live(Change::Angle(value));
                    } else {
                        // Each step turns from where the drag started.
                        self.apply_live(Change::WholeAngle(value - start));
                        self.canvas.tool.set_whole_angle((value * document::turn::DEGREE as f64).round() as i64);
                    }
                }
                PanelEvent::ScrubEnd(ANGLE | WHOLE_ANGLE) => {
                    self.right.angle_scrub = None;
                    self.right.live_step = false;
                    self.end_endless_drag();
                }
                PanelEvent::Commit(id, text) => self.commit_field(id, &text),
                PanelEvent::ScrubStart(id) => {
                    self.right.live_step = false;
                    self.right.scrub_start = if let Some(axis) = gap_axis(id) {
                        self.selection_spacing().and_then(|sp| {
                            sp.equal_gap(axis).or(sp.gaps.iter().find(|g| g.axis == axis && g.kind == editor::spacing::GapKind::Between).map(|g| g.size))
                        })
                    } else {
                        self.field_value(id)
                    };
                    self.right.frame_before = self.frame_before();
                    self.begin_endless_drag();
                }
                PanelEvent::Scrub(id, dx) => {
                    let Some(start) = self.right.scrub_start else { continue };
                    let (fine, normal, big) = self.unit().nudges();
                    let step = if self.canvas.shift { big } else if self.canvas.ctrl { fine } else { normal };
                    let steps = (dx / SCRUB_PX).round() as i64;
                    let mut value = Length::from_units(start.units() + step.units() * steps);
                    if matches!(id, W | H | WHOLE_W | WHOLE_H | OUTLINE_WIDTH | CORNER_SIZE) {
                        value = value.max(Length::from_units(0));
                    }
                    if let Some(axis) = gap_axis(id) {
                        if let Some(sp) = self.selection_spacing() {
                            let mut live = self.right.live_step;
                            self.set_gap_live(&sp, editor::spacing::GapKind::Between, axis, value, &mut live);
                            self.right.live_step = live;
                            self.changed();
                        }
                    } else if let Some(change) = self.change_for(id, value) {
                        self.apply_live(change);
                    }
                }
                PanelEvent::ScrubEnd(_) => {
                    self.right.scrub_start = None;
                    self.right.scrub_count = None;
                    if let Some(before) = self.right.frame_before.take().filter(|_| self.right.live_step) {
                        self.follow_frame(&before);
                    }
                    self.right.live_step = false;
                    self.end_endless_drag();
                }
                PanelEvent::Click(id) => self.click(id),
                PanelEvent::Choose(UNITS, i) => {
                    if let Some(unit) = Unit::ALL.get(i).copied().filter(|u| !u.same_kind(self.unit())) {
                        let session = &mut self.session;
                        if session.history.execute(&mut session.doc, Command::SetUnit { unit }).is_ok() {
                            self.settings.last_unit = unit;
                            if let Err(e) = self.settings.save() {
                                eprintln!("Could not save the settings: {e}");
                            }
                            self.changed();
                        }
                    }
                }
                PanelEvent::Choose(CORNERS, i) => {
                    if let Some(join) = [Join::Sharp, Join::Round, Join::Cut].get(i) {
                        self.apply_change(Change::Corner(*join));
                    }
                }
                PanelEvent::Choose(..) => {}
                PanelEvent::Color(id, [r, g, b]) => {
                    let color = Color { r, g, b };
                    let change = if id == FILL_SWATCH { Change::Fill(Some(color)) } else { Change::Outline(Some(color)) };
                    self.apply_live(change);
                }
                PanelEvent::ColorDone(_) => self.right.live_step = false,
                PanelEvent::PickerHex(id, text) => {
                    if let Some(color) = parse_hex_color(&text) {
                        if let Some(picker) = self.right.state.picker.as_mut() {
                            picker.set_rgb([color.r, color.g, color.b]);
                        }
                        let change = if id == FILL_SWATCH { Change::Fill(Some(color)) } else { Change::Outline(Some(color)) };
                        self.right.live_step = false;
                        self.apply_change(change);
                    }
                }
            }
        }
    }

    /// A field's value now (for dragging its label).
    fn field_value(&self, id: u32) -> Option<Length> {
        let p = self.selected_props()?;
        let same = |v: Shared<Length>| match v {
            Shared::Same(l) => Some(l),
            Shared::Mixed => None,
        };
        match id {
            X => same(p.x),
            Y => same(p.y),
            W => same(p.w),
            H => same(p.h),
            WHOLE_X => p.whole.map(|w| w.x),
            WHOLE_Y => p.whole.map(|w| w.y),
            WHOLE_W => p.whole.map(|w| w.w),
            WHOLE_H => p.whole.map(|w| w.h),
            OUTLINE_WIDTH => match p.width {
                Shared::Same(w) => Some(w.unwrap_or_default()),
                Shared::Mixed => None,
            },
            CORNER_SIZE => p.corner_size.and_then(same),
            _ => None,
        }
    }

    fn change_for(&self, id: u32, v: Length) -> Option<Change> {
        let linked = self.right.linked;
        Some(match id {
            X => Change::X(v),
            Y => Change::Y(v),
            W => Change::W(v, linked),
            H => Change::H(v, linked),
            WHOLE_X => Change::WholeX(v),
            WHOLE_Y => Change::WholeY(v),
            WHOLE_W => Change::WholeW(v, linked),
            WHOLE_H => Change::WholeH(v, linked),
            OUTLINE_WIDTH => Change::Width(v),
            CORNER_SIZE => Change::CornerSize(v),
            _ => return None,
        })
    }

    /// A field's typed text: lengths in the unit (sums allowed), hex
    /// colors; text that is not understood changes nothing.
    fn commit_field(&mut self, id: u32, text: &str) {
        if let Some(axis) = gap_axis(id) {
            if let (Ok(v), Some(sp)) = (parse_length_at(text, self.unit(), self.session.doc.density()), self.selection_spacing()) {
                let mut live = false;
                self.set_gap_live(&sp, editor::spacing::GapKind::Between, axis, v, &mut live);
                if live {
                    self.changed();
                }
            }
            return;
        }
        let change = match id {
            FILL_HEX => parse_hex_color(text).map(|c| Change::Fill(Some(c))),
            OUTLINE_HEX => parse_hex_color(text).map(|c| Change::Outline(Some(c))),
            _ => parse_length_at(text, self.unit(), self.session.doc.density()).ok().and_then(|v| self.change_for(id, v)),
        };
        if let Some(change) = change {
            self.apply_change(change);
        }
    }

    fn click(&mut self, id: u32) {
        let Some(p) = self.selected_props() else { return };
        match id {
            LINK => self.right.linked = !self.right.linked,
            FLIP_H => self.flip_selection(true),
            FLIP_V => self.flip_selection(false),
            FILL_ON => {
                let on = matches!(p.fill, Shared::Same(Some(_)) | Shared::Mixed);
                self.apply_change(Change::Fill(if on { None } else { Some(NEW_FILL) }));
            }
            OUTLINE_ON => {
                let on = matches!(p.outline, Shared::Same(Some(_)) | Shared::Mixed);
                self.apply_change(Change::Outline(if on { None } else { Some(NEW_OUTLINE) }));
            }
            _ => {}
        }
    }

    /// Flip the selection as one (Shift+H / Shift+V, the menu, the buttons).
    pub fn flip_selection(&mut self, horizontal: bool) {
        if self.wide_now() {
            return self.across(|app| app.flip_selection(horizontal));
        }
        self.apply_change(Change::Flip(horizontal));
    }

    /// One change as one undo step (for the other panel parts).
    pub fn apply_props_change(&mut self, change: Change) {
        self.apply_change(change);
    }

    /// A change while dragging (one undo step per drag).
    pub fn apply_props_live(&mut self, change: Change) {
        self.apply_live(change);
    }

    /// One change as one undo step.
    fn apply_change(&mut self, change: Change) {
        let ids: Vec<Id> = self.canvas.tool.selection.ids.clone();
        let reference = self.canvas.tool.reference;
        let before = self.frame_before();
        let session = &mut self.session;
        match props::apply(&mut session.doc, &mut session.history, &ids, reference, change) {
            Ok(true) => {
                if let Some(before) = before {
                    self.follow_frame(&before);
                }
                self.changed();
            }
            Ok(false) => {}
            Err(e) => eprintln!("Not changed: {e}"),
        }
        self.update_overlay();
    }

    /// A change while dragging (a label or the picker): it replaces the
    /// previous change of the same drag, so the drag is one undo step.
    fn apply_live(&mut self, change: Change) {
        let ids: Vec<Id> = self.canvas.tool.selection.ids.clone();
        let reference = self.canvas.tool.reference;
        let session = &mut self.session;
        if self.right.live_step {
            let _ = session.history.take_back(&mut session.doc);
            self.right.live_step = false;
        }
        match props::apply(&mut session.doc, &mut session.history, &ids, reference, change) {
            Ok(true) => {
                self.right.live_step = true;
                self.changed();
            }
            Ok(false) => {}
            Err(_) => {}
        }
        self.update_overlay();
    }

    // --- Drawing -----------------------------------------------------------------

    pub fn right_widgets(&self, out: &mut Widgets) {
        let width = self.right_width();
        if width <= 0.0 {
            return;
        }
        let (w, h) = self.window_size();
        let x0 = w - width;
        out.bars.push(([x0, TOOLBAR_H, w, h], false));
        let edge = if self.right.resizing.is_some() { self.theme.active } else { self.theme.divider };
        out.rects.push(([x0, TOOLBAR_H, x0 + 1.0, h], edge));
        let panel = self.right_controls();
        // Controls scrolled up under the toolbar are left out.
        if let Some(r) = self.typography_rect() {
            out.popups.push(r);
        }
        if let Some(r) = self.line_rect() {
            out.popups.push(r);
        }
        let visible = Panel {
            controls: panel
                .controls
                .into_iter()
                .filter(|c| {
                    let r = c.rect();
                    r[1] >= TOOLBAR_H
                })
                .collect(),
        };
        if self.history_open() {
            self.history_lines(&mut out.panel);
        }
        out.panel.extend(visible.draw(&self.right.state, &self.theme));
        // The drawn pointer of a locked label drag.
        if let (true, Some((x, y))) = (self.right.scrub_locked, self.right.fake_pointer) {
            out.icons.push((icon(Icon::MoveHorizontal), x - 10.0, y - 10.0, 20.0, false));
        }
    }
}

/// An angle as the panel shows it: degrees with up to 3 decimals and a
/// degree sign ("30°", "-12.5°").
pub fn format_angle(angle: i64) -> String {
    let d = angle as f64 / document::turn::DEGREE as f64;
    let s = format!("{d:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    format!("{}°", if s == "-0" { "0" } else { s })
}

/// An opacity (1/1000) as the panel shows it: "50%", "33.3%".
pub fn format_percent(v: u16) -> String {
    let s = format!("{:.1}", v as f64 / 10.0);
    format!("{}%", s.trim_end_matches(".0"))
}

/// A typed opacity in percent ("50", "50%", "100-25"), limited to 0-100%,
/// in 1/1000. Text that is not understood gives None.
pub fn parse_percent(text: &str) -> Option<u16> {
    let v = editor::input::parse_number(&text.replace('%', "")).filter(|v| v.is_finite())?;
    Some((v.clamp(0.0, 100.0) * 10.0).round() as u16)
}

/// A typed angle in degrees: a number or a sum ("90+45"), the degree sign
/// allowed. Text that is not understood gives None.
pub fn parse_angle(text: &str) -> Option<f64> {
    editor::input::parse_number(&text.replace('°', "")).filter(|v| v.is_finite())
}
