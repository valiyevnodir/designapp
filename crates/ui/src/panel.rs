//! Controls for the side panels (Step 13d-1): text fields whose label can be
//! dragged to change the number (Figma), switches, rows of choice buttons,
//! color swatches with our own color picker, and icon buttons. The window
//! lays them out (`Control`s with their places) for every picture; the
//! state between pictures (the field being typed in, a label being dragged,
//! the open picker) lives in `PanelState`. What the user did comes back as
//! `PanelEvent`s; the controls know nothing about the document.

use crate::{small_label_width as label_width, TextField, Theme, FIELD_PAD, small_text_size as text_size};
use render::ui::{hue_rgb, UiItem};

/// One choice of a row of choice buttons: an icon or a short text.
#[derive(Debug, Clone, PartialEq)]
pub struct ChoiceOption {
    pub icon: Option<char>,
    pub text: Option<String>,
    pub tip: String,
}

/// One control and where it is (window pixels).
#[derive(Debug, Clone, PartialEq)]
pub enum Control {
    /// A section title.
    Heading { rect: [f64; 4], text: String },
    /// A line of text (a note, a label without a field).
    Note { rect: [f64; 4], text: String, dim: bool },
    /// A text field, maybe with a label in front of it; dragging a
    /// `scrub` label left or right changes the number.
    Field { id: u32, rect: [f64; 4], text: String, label: Option<(String, [f64; 4])>, scrub: bool },
    /// A switch with its label to the right.
    Toggle { id: u32, rect: [f64; 4], label: String, on: bool },
    /// Buttons side by side, one chosen (None = mixed).
    Choice { id: u32, rect: [f64; 4], options: Vec<ChoiceOption>, selected: Option<usize> },
    /// A color square (None = no color; `mixed` = different colors); a
    /// click opens the color picker.
    Swatch { id: u32, rect: [f64; 4], color: Option<[u8; 3]>, mixed: bool },
    /// A small button with an icon (pressed in = active).
    IconButton { id: u32, rect: [f64; 4], icon: char, active: bool, tip: String },
    /// A section title that folds the section away when clicked (▾ open, ▸ closed).
    Section { id: u32, rect: [f64; 4], text: String, open: bool },
    /// A button with a short text (also a list opener: "A4 · 210 × 297 mm ▾").
    Button { id: u32, rect: [f64; 4], text: String },
    /// A row of a list: a text, a dim note at its right end; the current one
    /// is marked, a `strong` one stands out.
    /// `spoken`: what only screen readers add. `dot`: a mark beside it that
    /// can be pressed like the row (the window draws it).
    Row { id: u32, rect: [f64; 4], dot: Option<[f64; 4]>, text: String, note: String, spoken: String, current: bool, strong: bool },
    /// A slider from `min` to `max` (None = mixed values: no knob).
    Slider { id: u32, rect: [f64; 4], min: f64, max: f64, value: Option<f64> },
}

impl Control {
    pub fn id(&self) -> Option<u32> {
        match self {
            Control::Field { id, .. }
            | Control::Toggle { id, .. }
            | Control::Choice { id, .. }
            | Control::Swatch { id, .. }
            | Control::IconButton { id, .. }
            | Control::Section { id, .. }
            | Control::Button { id, .. }
            | Control::Row { id, .. }
            | Control::Slider { id, .. } => Some(*id),
            _ => None,
        }
    }

    /// Is a point on it (of a row: also on its dot)?
    pub fn holds(&self, p: (f64, f64)) -> bool {
        inside(&self.rect(), p) || matches!(self, Control::Row { dot: Some(d), .. } if inside(d, p))
    }

    pub fn rect(&self) -> [f64; 4] {
        match self {
            Control::Heading { rect, .. }
            | Control::Note { rect, .. }
            | Control::Field { rect, .. }
            | Control::Toggle { rect, .. }
            | Control::Choice { rect, .. }
            | Control::Swatch { rect, .. }
            | Control::IconButton { rect, .. }
            | Control::Section { rect, .. }
            | Control::Button { rect, .. }
            | Control::Row { rect, .. }
            | Control::Slider { rect, .. } => *rect,
        }
    }
}

/// What the user did with the controls.
#[derive(Debug, Clone, PartialEq)]
pub enum PanelEvent {
    /// A field's typed text (Enter, Tab, or a click elsewhere).
    Commit(u32, String),
    /// A label is being dragged: `dx` pixels from where it started; Shift
    /// and Ctrl are read by the window.
    ScrubStart(u32),
    Scrub(u32, f64),
    ScrubEnd(u32),
    /// A switch or button was clicked.
    Click(u32),
    /// A choice button was clicked.
    Choose(u32, usize),
    /// The picker shows a new color (while dragging, many of these), and
    /// the picker's drag ended.
    Color(u32, [u8; 3]),
    ColorDone(u32),
    /// Text typed into the picker's hex field (Enter): for swatch `u32`.
    PickerHex(u32, String),
    /// A slider moved to a value (while dragging, many of these), and let go.
    Slide(u32, f64),
    SlideEnd(u32),
}

/// The color picker, open next to a swatch.
#[derive(Debug, Clone, PartialEq)]
pub struct Picker {
    pub id: u32,
    pub at: (f64, f64),
    /// Hue in degrees, saturation and brightness 0..1.
    pub hue: f64,
    pub sat: f64,
    pub val: f64,
    dragging: Option<PickerPart>,
    /// The hex field under the square, and whether it has the keyboard.
    pub hex: TextField,
    pub hex_focus: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum PickerPart {
    Square,
    Hue,
}

const PICKER_W: f64 = 208.0;
const PICKER_PAD: f64 = 8.0;
const SQUARE_H: f64 = 150.0;
const HUE_H: f64 = 14.0;
const HEX_H: f64 = 26.0;

impl Picker {
    pub fn rect(&self) -> [f64; 4] {
        let h = PICKER_PAD * 4.0 + SQUARE_H + HUE_H + HEX_H;
        [self.at.0, self.at.1, self.at.0 + PICKER_W, self.at.1 + h]
    }

    fn square(&self) -> [f64; 4] {
        let r = self.rect();
        [r[0] + PICKER_PAD, r[1] + PICKER_PAD, r[2] - PICKER_PAD, r[1] + PICKER_PAD + SQUARE_H]
    }

    fn hue_strip(&self) -> [f64; 4] {
        let s = self.square();
        [s[0], s[3] + PICKER_PAD, s[2], s[3] + PICKER_PAD + HUE_H]
    }

    /// The hex field's place, under the hue strip.
    pub fn hex_rect(&self) -> [f64; 4] {
        let h = self.hue_strip();
        [h[0], h[3] + PICKER_PAD, h[2], h[3] + PICKER_PAD + HEX_H]
    }

    /// Show a color (typed in the hex field, or the swatch's).
    pub fn set_rgb(&mut self, c: [u8; 3]) {
        let (hue, sat, val) = rgb_to_hsv(c);
        // A grey has no hue of its own: keep the one shown.
        if sat > 0.0 {
            self.hue = hue;
        }
        self.sat = sat;
        self.val = val;
        self.hex = TextField::small(hex_text(c));
        self.hex.caret = self.hex.text.len();
        self.hex.anchor = self.hex.caret;
    }

    pub fn rgb(&self) -> [u8; 3] {
        hsv_to_rgb(self.hue, self.sat, self.val)
    }

    /// The mouse at `p` changes the part being dragged.
    fn drag_to(&mut self, p: (f64, f64)) {
        let t = |v: f64, a: f64, b: f64| ((v - a) / (b - a)).clamp(0.0, 1.0);
        match self.dragging {
            Some(PickerPart::Square) => {
                let s = self.square();
                self.sat = t(p.0, s[0], s[2]);
                self.val = 1.0 - t(p.1, s[1], s[3]);
            }
            Some(PickerPart::Hue) => {
                let h = self.hue_strip();
                self.hue = t(p.0, h[0], h[2]) * 360.0;
            }
            None => {}
        }
    }
}

/// The value of a slider at window x.
fn slider_value(rect: &[f64; 4], min: f64, max: f64, x: f64) -> f64 {
    let t = ((x - rect[0]) / (rect[2] - rect[0]).max(1.0)).clamp(0.0, 1.0);
    min + t * (max - min)
}

/// A color as #RRGGBB.
pub fn hex_text(c: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

/// Hue (degrees), saturation and brightness (0..1) as RGB.
pub fn hsv_to_rgb(hue: f64, sat: f64, val: f64) -> [u8; 3] {
    let (r, g, b) = hue_rgb(hue);
    let mix = |c: u8| ((1.0 - sat + sat * c as f64 / 255.0) * val * 255.0).round().clamp(0.0, 255.0) as u8;
    [mix(r), mix(g), mix(b)]
}

/// RGB as hue (degrees), saturation and brightness (0..1).
pub fn rgb_to_hsv(c: [u8; 3]) -> (f64, f64, f64) {
    let [r, g, b] = c.map(|v| v as f64 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let hue = if d == 0.0 {
        0.0
    } else if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    let sat = if max == 0.0 { 0.0 } else { d / max };
    (hue, sat, max)
}

/// What the controls remember between pictures.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PanelState {
    /// The field being typed in, and its text.
    pub editing: Option<(u32, TextField)>,
    /// A label being dragged, and where the drag started (x).
    pub scrub: Option<(u32, f64)>,
    /// The open color picker.
    pub picker: Option<Picker>,
    /// A slider being dragged.
    pub slide: Option<u32>,
    /// The control the mouse is over.
    pub hot: Option<u32>,
}

impl PanelState {
    /// Something holds the mouse (a label drag, a picker drag). Asked at
    /// every mouse movement, so it must not need the controls: making them
    /// reads all the selected text.
    pub fn holding(&self) -> bool {
        self.scrub.is_some() || self.slide.is_some() || self.picker.as_ref().is_some_and(|k| k.dragging.is_some())
    }
}

/// The controls of one picture.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Panel {
    pub controls: Vec<Control>,
}

fn inside(r: &[f64; 4], p: (f64, f64)) -> bool {
    p.0 >= r[0] && p.0 < r[2] && p.1 >= r[1] && p.1 < r[3]
}

impl Panel {
    fn field_text(&self, id: u32) -> Option<&str> {
        self.controls.iter().find_map(|c| match c {
            Control::Field { id: i, text, .. } if *i == id => Some(text.as_str()),
            _ => None,
        })
    }

    /// The ids of the fields, in order (for Tab).
    fn field_ids(&self) -> Vec<u32> {
        self.controls.iter().filter_map(|c| matches!(c, Control::Field { .. }).then(|| c.id()).flatten()).collect()
    }

    /// Is a point on the picker (it lies over the canvas)?
    pub fn on_picker(&self, state: &PanelState, p: (f64, f64)) -> bool {
        state.picker.as_ref().is_some_and(|k| inside(&k.rect(), p))
    }

    /// Finish typing in a field: its text goes out as a Commit.
    pub fn commit(&self, state: &mut PanelState, out: &mut Vec<PanelEvent>) {
        if let Some((id, field)) = state.editing.take() {
            if self.field_text(id) != Some(field.text.as_str()) {
                out.push(PanelEvent::Commit(id, field.text));
            }
        }
    }

    /// Start typing in a field, all of its text selected.
    pub fn focus(&self, state: &mut PanelState, id: u32) {
        if let Some(text) = self.field_text(id) {
            state.editing = Some((id, TextField::small(text)));
        }
    }

    /// Tab: commit this field and go to the next one (Shift: the previous).
    pub fn tab(&self, state: &mut PanelState, back: bool, out: &mut Vec<PanelEvent>) {
        let Some(current) = state.editing.as_ref().map(|(id, _)| *id) else { return };
        let ids = self.field_ids();
        self.commit(state, out);
        if let Some(i) = ids.iter().position(|&x| x == current) {
            let n = ids.len();
            let next = if back { ids[(i + n - 1) % n] } else { ids[(i + 1) % n] };
            self.focus(state, next);
        }
    }

    /// A press at `p` (window pixels).
    pub fn press(&self, state: &mut PanelState, p: (f64, f64), shift: bool) -> Vec<PanelEvent> {
        let mut out = Vec::new();
        // The picker: a press on it picks; outside, it closes.
        if let Some(picker) = state.picker.as_mut() {
            if inside(&picker.square(), p) {
                picker.dragging = Some(PickerPart::Square);
            } else if inside(&picker.hue_strip(), p) {
                picker.dragging = Some(PickerPart::Hue);
            }
            if picker.dragging.is_some() {
                picker.drag_to(p);
                picker.hex_focus = false;
                picker.hex = TextField::small(hex_text(picker.rgb()));
                out.push(PanelEvent::Color(picker.id, picker.rgb()));
                return out;
            }
            let hr = picker.hex_rect();
            if inside(&hr, p) {
                if picker.hex_focus {
                    picker.hex.click(p.0 - hr[0] - FIELD_PAD, shift);
                } else {
                    picker.hex_focus = true;
                    picker.hex = TextField::small(picker.hex.text.clone());
                }
                return out;
            }
            if inside(&picker.rect(), p) {
                return out;
            }
            state.picker = None;
        }
        // A press in the field being typed in places its cursor; anywhere
        // else, the typing is finished first.
        if let Some((id, field)) = state.editing.as_mut() {
            let rect = self.controls.iter().find(|c| c.id() == Some(*id) && matches!(c, Control::Field { .. })).map(Control::rect);
            if let Some(r) = rect.filter(|r| inside(r, p)) {
                field.click(p.0 - r[0] - FIELD_PAD, shift);
                return out;
            }
            self.commit(state, &mut out);
        }
        for c in &self.controls {
            match c {
                Control::Field { id, rect, label, scrub, .. } => {
                    if inside(rect, p) {
                        self.focus(state, *id);
                        return out;
                    }
                    if let Some((_, lr)) = label.as_ref().filter(|_| *scrub) {
                        if inside(lr, p) {
                            state.scrub = Some((*id, p.0));
                            out.push(PanelEvent::ScrubStart(*id));
                            return out;
                        }
                    }
                }
                Control::Toggle { id, rect, .. }
                | Control::IconButton { id, rect, .. }
                | Control::Section { id, rect, .. }
                | Control::Button { id, rect, .. }
                    if inside(rect, p) =>
                {
                    out.push(PanelEvent::Click(*id));
                    return out;
                }
                Control::Row { id, .. } if c.holds(p) => {
                    out.push(PanelEvent::Click(*id));
                    return out;
                }
                Control::Slider { id, rect, min, max, .. } if inside(rect, p) => {
                    state.slide = Some(*id);
                    out.push(PanelEvent::Slide(*id, slider_value(rect, *min, *max, p.0)));
                    return out;
                }
                Control::Choice { id, rect, options, .. } if inside(rect, p) && !options.is_empty() => {
                    let segments = choice_segments(*rect, options);
                    let i = segments.iter().position(|s| p.0 < s[2]).unwrap_or(options.len() - 1);
                    out.push(PanelEvent::Choose(*id, i));
                    return out;
                }
                Control::Swatch { id, rect, color, .. } if inside(rect, p) => {
                    let (hue, sat, val) = rgb_to_hsv(color.unwrap_or([128, 128, 128]));
                    // Left of the whole panel, so it covers none of it.
                    let panel_left = self.controls.iter().map(|c| c.rect()[0]).fold(rect[0], f64::min);
                    let at = ((panel_left - PICKER_W - 16.0).max(4.0), rect[1]);
                    let hex = TextField::small(color.map(hex_text).unwrap_or_default());
                    state.picker = Some(Picker { id: *id, at, hue, sat, val, dragging: None, hex, hex_focus: false });
                    return out;
                }
                _ => {}
            }
        }
        out
    }

    /// The mouse moved (also while a button is held).
    pub fn moved(&self, state: &mut PanelState, p: (f64, f64)) -> Vec<PanelEvent> {
        let mut out = Vec::new();
        if let Some((id, start)) = state.scrub {
            out.push(PanelEvent::Scrub(id, p.0 - start));
            return out;
        }
        if let Some(id) = state.slide {
            if let Some(Control::Slider { rect, min, max, .. }) = self.controls.iter().find(|c| c.id() == Some(id)) {
                out.push(PanelEvent::Slide(id, slider_value(rect, *min, *max, p.0)));
            }
            return out;
        }
        if let Some(picker) = state.picker.as_mut().filter(|k| k.dragging.is_some()) {
            picker.drag_to(p);
            picker.hex = TextField::small(hex_text(picker.rgb()));
            out.push(PanelEvent::Color(picker.id, picker.rgb()));
            return out;
        }
        state.hot = self.controls.iter().find(|c| c.holds(p)).and_then(Control::id);
        out
    }

    /// The button was let go.
    pub fn release(&self, state: &mut PanelState) -> Vec<PanelEvent> {
        let mut out = Vec::new();
        if let Some((id, _)) = state.scrub.take() {
            out.push(PanelEvent::ScrubEnd(id));
        }
        if let Some(id) = state.slide.take() {
            out.push(PanelEvent::SlideEnd(id));
        }
        if let Some(picker) = state.picker.as_mut().filter(|k| k.dragging.is_some()) {
            picker.dragging = None;
            out.push(PanelEvent::ColorDone(picker.id));
        }
        out
    }

    /// Is a point over a draggable label (for the pointer shape)?
    pub fn on_scrub_label(&self, p: (f64, f64)) -> bool {
        self.controls.iter().any(|c| matches!(c, Control::Field { label: Some((_, lr)), scrub: true, .. } if inside(lr, p)))
    }

    pub fn draw(&self, state: &PanelState, theme: &Theme) -> Vec<UiItem> {
        let mut out = Vec::new();
        let text_y = |r: &[f64; 4]| r[1] + ((r[3] - r[1]) - text_size() * 1.2) / 2.0;
        for c in &self.controls {
            match c {
                Control::Heading { rect, text } => {
                    out.push(UiItem::Text { x: rect[0], y: text_y(rect), size: text_size(), weight: 400, color: theme.text, text: text.clone() });
                }
                Control::Note { rect, text, dim } => {
                    let color = if *dim { theme.dim } else { theme.text };
                    out.push(UiItem::Text { x: rect[0], y: text_y(rect), size: text_size(), weight: 400, color, text: text.clone() });
                }
                Control::Field { id, rect, text, label, .. } => {
                    if let Some((l, lr)) = label {
                        out.push(UiItem::Text { x: lr[0], y: text_y(lr), size: text_size(), weight: 400, color: theme.dim, text: l.clone() });
                    }
                    match state.editing.as_ref().filter(|(e, _)| e == id) {
                        Some((_, field)) => out.extend(field.draw(*rect, true, theme)),
                        None => out.extend(TextField::small(text.clone()).draw(*rect, false, theme)),
                    }
                }
                Control::Row { id, rect, text, note, current, strong, .. } => {
                    if *current {
                        out.push(UiItem::Rect { rect: *rect, color: theme.active, radius: 5.0 });
                    } else if state.hot == Some(*id) {
                        out.push(UiItem::Rect { rect: *rect, color: theme.hover, radius: 5.0 });
                    }
                    let (main, dim) = if *current { (theme.active_text, theme.active_text) } else { (theme.text, theme.dim) };
                    let note_w = label_width(note);
                    let x = rect[2] - 6.0 - note_w;
                    out.push(UiItem::Text { x, y: text_y(rect), size: text_size(), weight: 400, color: dim, text: note.clone() });
                    let weight = if *strong { 700 } else { 400 };
                    let text = fit(text, x - 8.0 - rect[0] - 6.0, text_size(), weight as _);
                    out.push(UiItem::Text { x: rect[0] + 6.0, y: text_y(rect), size: text_size(), weight, color: main, text });
                }
                Control::Toggle { rect, label, on, .. } => {
                    // A small switch: a rounded track with a knob.
                    let (tw, th) = (28.0, 16.0);
                    let ty = rect[1] + ((rect[3] - rect[1]) - th) / 2.0;
                    let track = [rect[0], ty, rect[0] + tw, ty + th];
                    out.push(UiItem::Rect { rect: track, color: if *on { theme.active } else { theme.divider }, radius: th / 2.0 });
                    let kx = if *on { track[2] - th + 2.0 } else { track[0] + 2.0 };
                    out.push(UiItem::Rect { rect: [kx, ty + 2.0, kx + th - 4.0, ty + th - 2.0], color: theme.active_text, radius: (th - 4.0) / 2.0 });
                    let x = rect[0] + tw + 8.0;
                    out.push(UiItem::Text { x, y: text_y(rect), size: text_size(), weight: 400, color: theme.text, text: fit(label, rect[2] - x, text_size(), 400) });
                }
                Control::Choice { id, rect, options, selected } => {
                    out.push(UiItem::Rect { rect: *rect, color: theme.divider, radius: 5.0 });
                    for (i, (o, s)) in options.iter().zip(choice_segments(*rect, options)).enumerate() {
                        let r = [s[0] + 2.0, s[1] + 2.0, s[2] - 2.0, s[3] - 2.0];
                        let chosen = *selected == Some(i);
                        if chosen {
                            out.push(UiItem::Rect { rect: r, color: theme.field, radius: 4.0 });
                        } else if state.hot == Some(*id) {
                            out.push(UiItem::Rect { rect: r, color: theme.hover, radius: 4.0 });
                        }
                        let ink = if chosen { theme.text } else { theme.dim };
                        if let Some(ch) = o.icon {
                            let s = ((r[3] - r[1]) * 0.6).round();
                            out.push(UiItem::Icon { x: (r[0] + r[2] - s) / 2.0, y: (r[1] + r[3] - s) / 2.0, size: s, color: ink, ch, font: crate::icon_font() });
                        } else if let Some(t) = &o.text {
                            let t = fit(t, r[2] - r[0] - 6.0, text_size(), 400);
                            let tw = label_width(&t);
                            out.push(UiItem::Text { x: (r[0] + r[2] - tw) / 2.0, y: text_y(&r), size: text_size(), weight: 400, color: ink, text: t });
                        }
                    }
                }
                Control::Swatch { rect, color, mixed, .. } => {
                    out.push(UiItem::Rect { rect: *rect, color: theme.divider, radius: 4.0 });
                    let inner = [rect[0] + 1.0, rect[1] + 1.0, rect[2] - 1.0, rect[3] - 1.0];
                    match (color, mixed) {
                        (Some([r, g, b]), false) => out.push(UiItem::Rect { rect: inner, color: render::ui::Rgba(*r, *g, *b, 255), radius: 3.0 }),
                        _ => {
                            out.push(UiItem::Rect { rect: inner, color: theme.field, radius: 3.0 });
                            // A red slash: no color (or several).
                            let mid = (inner[1] + inner[3]) / 2.0;
                            out.push(UiItem::Rect { rect: [inner[0] + 3.0, mid - 0.5, inner[2] - 3.0, mid + 0.5], color: render::ui::Rgba(220, 50, 50, 255), radius: 0.0 });
                        }
                    }
                }
                Control::Section { id, rect, text, open } => {
                    if state.hot == Some(*id) {
                        out.push(UiItem::Rect { rect: *rect, color: theme.hover, radius: 4.0 });
                    }
                    let ch = crate::icon(if *open { crate::Icon::ChevronDown } else { crate::Icon::ChevronRight });
                    let s = 14.0;
                    out.push(UiItem::Icon { x: rect[0], y: rect[1] + ((rect[3] - rect[1]) - s) / 2.0, size: s, color: theme.dim, ch, font: crate::icon_font() });
                    out.push(UiItem::Text { x: rect[0] + s + 4.0, y: text_y(rect), size: text_size(), weight: 400, color: theme.text, text: text.clone() });
                }
                Control::Button { id, rect, text } => {
                    out.push(UiItem::Rect { rect: *rect, color: theme.divider, radius: 5.0 });
                    let fill = if state.hot == Some(*id) { theme.hover } else { theme.field };
                    out.push(UiItem::Rect { rect: [rect[0] + 1.0, rect[1] + 1.0, rect[2] - 1.0, rect[3] - 1.0], color: theme.field, radius: 4.0 });
                    out.push(UiItem::Rect { rect: [rect[0] + 1.0, rect[1] + 1.0, rect[2] - 1.0, rect[3] - 1.0], color: fill, radius: 4.0 });
                    out.push(UiItem::Text { x: rect[0] + FIELD_PAD + 2.0, y: text_y(rect), size: text_size(), weight: 400, color: theme.text, text: text.clone() });
                }
                Control::Slider { rect, min, max, value, .. } => {
                    let cy = (rect[1] + rect[3]) / 2.0;
                    out.push(UiItem::Rect { rect: [rect[0], cy - 2.0, rect[2], cy + 2.0], color: theme.divider, radius: 2.0 });
                    if let Some(v) = value {
                        let t = ((v - min) / (max - min).max(1e-9)).clamp(0.0, 1.0);
                        let kx = rect[0] + t * (rect[2] - rect[0]);
                        out.push(UiItem::Rect { rect: [rect[0], cy - 2.0, kx, cy + 2.0], color: theme.active, radius: 2.0 });
                        out.push(UiItem::Rect { rect: [kx - 7.0, cy - 7.0, kx + 7.0, cy + 7.0], color: theme.active_text, radius: 7.0 });
                        out.push(UiItem::Rect { rect: [kx - 5.0, cy - 5.0, kx + 5.0, cy + 5.0], color: theme.active, radius: 5.0 });
                    }
                }
                Control::IconButton { rect, icon, active, .. } => {
                    if *active {
                        out.push(UiItem::Rect { rect: *rect, color: theme.active, radius: 4.0 });
                    }
                    let s = ((rect[3] - rect[1]) * 0.6).round();
                    let ink = if *active { theme.active_text } else { theme.dim };
                    out.push(UiItem::Icon { x: (rect[0] + rect[2] - s) / 2.0, y: (rect[1] + rect[3] - s) / 2.0, size: s, color: ink, ch: *icon, font: crate::icon_font() });
                }
            }
        }
        // The color picker, over everything.
        if let Some(k) = &state.picker {
            let r = k.rect();
            out.push(UiItem::Rect { rect: [r[0] - 1.0, r[1] - 1.0, r[2] + 1.0, r[3] + 1.0], color: theme.divider, radius: 7.0 });
            out.push(UiItem::Rect { rect: r, color: theme.popup, radius: 6.0 });
            let sq = k.square();
            out.push(UiItem::ColorSquare { rect: sq, hue: k.hue });
            let hs = k.hue_strip();
            out.push(UiItem::HueStrip { rect: hs });
            // The chosen point and hue: small rings.
            let (px, py) = (sq[0] + k.sat * (sq[2] - sq[0]), sq[1] + (1.0 - k.val) * (sq[3] - sq[1]));
            let ring = |x: f64, y: f64, out: &mut Vec<UiItem>| {
                out.push(UiItem::Rect { rect: [x - 6.0, y - 6.0, x + 6.0, y + 6.0], color: render::ui::Rgba(255, 255, 255, 255), radius: 6.0 });
                out.push(UiItem::Rect { rect: [x - 4.0, y - 4.0, x + 4.0, y + 4.0], color: render::ui::Rgba(0, 0, 0, 255), radius: 4.0 });
            };
            ring(px, py, &mut out);
            let [cr, cg, cb] = k.rgb();
            out.push(UiItem::Rect { rect: [px - 3.0, py - 3.0, px + 3.0, py + 3.0], color: render::ui::Rgba(cr, cg, cb, 255), radius: 3.0 });
            out.extend(k.hex.draw(k.hex_rect(), k.hex_focus, theme));
            let hx = hs[0] + k.hue / 360.0 * (hs[2] - hs[0]);
            out.push(UiItem::Rect { rect: [hx - 2.0, hs[1] - 2.0, hx + 2.0, hs[3] + 2.0], color: render::ui::Rgba(255, 255, 255, 255), radius: 1.0 });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel() -> Panel {
        Panel {
            controls: vec![
                Control::Field { id: 1, rect: [40.0, 0.0, 100.0, 24.0], text: "10".into(), label: Some(("X".into(), [20.0, 0.0, 38.0, 24.0])), scrub: true },
                Control::Field { id: 2, rect: [140.0, 0.0, 200.0, 24.0], text: "20".into(), label: None, scrub: false },
                Control::Choice { id: 3, rect: [0.0, 30.0, 90.0, 54.0], options: vec![ChoiceOption { icon: None, text: Some("a".into()), tip: String::new() }; 3], selected: Some(0) },
                Control::Swatch { id: 4, rect: [0.0, 60.0, 24.0, 84.0], color: Some([255, 0, 0]), mixed: false },
            ],
        }
    }

    #[test]
    fn fields_scrub_choices_and_the_picker() {
        let p = panel();
        let mut st = PanelState::default();
        // Typing in a field, then Tab commits it and goes to the next.
        assert!(p.press(&mut st, (50.0, 10.0), false).is_empty());
        st.editing.as_mut().unwrap().1.insert("12+3");
        let mut out = Vec::new();
        p.tab(&mut st, false, &mut out);
        assert_eq!(out, vec![PanelEvent::Commit(1, "12+3".into())]);
        assert_eq!(st.editing.as_ref().map(|e| e.0), Some(2));
        // A click elsewhere commits only a changed text.
        assert!(p.press(&mut st, (300.0, 300.0), false).is_empty());
        assert!(st.editing.is_none());
        // Dragging the label.
        assert_eq!(p.press(&mut st, (25.0, 10.0), false), vec![PanelEvent::ScrubStart(1)]);
        assert_eq!(p.moved(&mut st, (35.0, 10.0)), vec![PanelEvent::Scrub(1, 10.0)]);
        assert_eq!(p.release(&mut st), vec![PanelEvent::ScrubEnd(1)]);
        // The third choice.
        assert_eq!(p.press(&mut st, (80.0, 40.0), false), vec![PanelEvent::Choose(3, 2)]);
        // The swatch opens the picker with its color; dragging picks.
        assert!(p.press(&mut st, (10.0, 70.0), false).is_empty());
        let k = st.picker.clone().unwrap();
        assert!((k.hue, k.sat, k.val) == (0.0, 1.0, 1.0));
        let sq = k.square();
        let ev = p.press(&mut st, (sq[0], sq[3] - 0.1), false);
        assert!(matches!(ev.as_slice(), [PanelEvent::Color(4, [r, g, b])] if r == g && g == b && *r < 3), "{ev:?}");
        assert_eq!(p.release(&mut st), vec![PanelEvent::ColorDone(4)]);
    }

    #[test]
    fn colors_go_round_trip() {
        for c in [[255, 0, 0], [12, 200, 99], [128, 128, 128], [0, 0, 0], [255, 255, 255], [250, 120, 30]] {
            let (h, s, v) = rgb_to_hsv(c);
            assert_eq!(hsv_to_rgb(h, s, v), c);
        }
    }
}

/// A text cut with "…" so that it is at most `width` pixels wide.
pub fn fit(text: &str, width: f64, size: f64, weight: u16) -> String {
    if render::ui::text_width(text, size, weight) <= width {
        return text.to_string();
    }
    let mut chars: Vec<char> = text.chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let cut: String = chars.iter().collect::<String>().trim_end().to_string() + "\u{2026}";
        if render::ui::text_width(&cut, size, weight) <= width {
            return cut;
        }
    }
    "\u{2026}".into()
}

/// Where each option of a choice sits: every option gets the room its words
/// need, and what is left over is shared out evenly (so longer words never
/// collide; when there is not enough room, each shrinks in proportion).
pub fn choice_segments(rect: [f64; 4], options: &[ChoiceOption]) -> Vec<[f64; 4]> {
    let n = options.len();
    if n == 0 {
        return Vec::new();
    }
    let total = rect[2] - rect[0];
    let need: Vec<f64> = options
        .iter()
        .map(|o| match &o.text {
            Some(t) => label_width(t) + 16.0,
            None => (rect[3] - rect[1]).max(20.0),
        })
        .collect();
    let sum: f64 = need.iter().sum();
    let widths: Vec<f64> = if sum <= total {
        let extra = (total - sum) / n as f64;
        need.iter().map(|w| w + extra).collect()
    } else {
        need.iter().map(|w| w * total / sum).collect()
    };
    let mut x = rect[0];
    widths
        .into_iter()
        .map(|w| {
            let r = [x, rect[1], x + w, rect[3]];
            x += w;
            r
        })
        .collect()
}

/// Makes room for labels wider than their slot (fonts differ between
/// systems): a field's label slot grows to its words and the field starts
/// after it; a note followed by a control on the same row pushes that
/// control's start past its words. Fields never shrink below 36 px.
pub fn fit_labels(controls: &mut [Control]) {
    const GAP: f64 = 6.0;
    for i in 0..controls.len() {
        // A field's own label.
        if let Control::Field { rect, label: Some((text, lr)), .. } = &mut controls[i] {
            let need = lr[0] + label_width(text) + GAP;
            let beside = lr[1] < rect[3] && lr[3] > rect[1];
            if beside && need > rect[0] {
                let start = need.min(rect[2] - 36.0);
                lr[2] = start - 2.0;
                rect[0] = start;
            }
        }
        // A note, and the control beside it on the same row.
        let (note_start, note_end, row) = match &controls[i] {
            Control::Note { rect, text, .. } => (rect[0], rect[0] + label_width(text) + GAP, (rect[1], rect[3])),
            _ => continue,
        };
        if let Some(next) = controls.get_mut(i + 1) {
            let r = next.rect();
            let same_row = r[1] < row.1 && r[3] > row.0;
            if same_row && r[0] > note_start && r[0] < note_end {
                let shift = note_end.min(r[2] - 36.0) - r[0];
                if shift > 0.0 {
                    next.shift_left_edge(shift);
                }
            }
        }
    }
}

impl Control {
    /// Moves the control's left edge right by `by` (its right edge stays).
    fn shift_left_edge(&mut self, by: f64) {
        match self {
            Control::Field { rect, .. }
            | Control::Toggle { rect, .. }
            | Control::Choice { rect, .. }
            | Control::Swatch { rect, .. }
            | Control::IconButton { rect, .. }
            | Control::Button { rect, .. }
            | Control::Slider { rect, .. } => rect[0] += by,
            _ => {}
        }
    }
}
