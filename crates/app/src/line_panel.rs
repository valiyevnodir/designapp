//! The Line style window (Step 17b): opened by the "Line style…" button
//! under the outline width, beside the panel like the Typography window:
//! dashes (ready-made patterns that follow the width, or own lengths in
//! points), the ends of the line and of each dash, and where the outline
//! lies on a closed shape's edge (inside, centre, outside), and whether
//! dashes are fitted to the corners or keep their exact lengths. The outline's
//! corners stay with the shape's Corners setting.

use document::model::{Cap, Dash, StrokePlace};
use document::units::{Length, Unit};
use editor::props::{Change, Shared};
use ui::{tr, ChoiceOption, Control};

use crate::App;

/// The button in the panel that opens the window.
pub const OPEN: u32 = 950;
const DASHES: u32 = 951;
const DASH_LEN: u32 = 952;
const GAP_LEN: u32 = 953;
const ENDS: u32 = 954;
const PLACE: u32 = 955;
const FIT: u32 = 956;

pub fn is_line_id(id: u32) -> bool {
    (950..990).contains(&id)
}

const ROW: f64 = 32.0;
const FIELD_H: f64 = 26.0;
const LINE_W: f64 = 300.0;
const CAPS: [Cap; 3] = [Cap::Flat, Cap::Round, Cap::Square];
const PLACES: [StrokePlace; 3] = [StrokePlace::Inside, StrokePlace::Centre, StrokePlace::Outside];

/// Which dash choice (0 Solid, 1 Dashed, 2 Dotted, 3 Dash-dot, 4 Own).
fn dash_index(d: Dash) -> usize {
    match d {
        Dash::Solid => 0,
        Dash::Dashed => 1,
        Dash::Dotted => 2,
        Dash::DashDot => 3,
        Dash::Own { .. } => 4,
    }
}

fn options(names: &[String]) -> Vec<ChoiceOption> {
    names.iter().map(|t| ChoiceOption { icon: None, text: Some(t.clone()), tip: String::new() }).collect()
}

impl App {
    /// Where the window is (window pixels), when it is open: left of the
    /// panel, level with its button.
    pub fn line_rect(&self) -> Option<[f64; 4]> {
        if !self.right.line_style || self.right_width() <= 0.0 {
            return None;
        }
        let p = self.selected_props().filter(|p| !matches!(p.outline, Shared::Same(None)))?;
        let mut scratch = Vec::new();
        let height = self.line_rows(&p, &mut scratch, 0.0, 0.0, LINE_W - 24.0) + 10.0;
        let x1 = self.window_size().0 - self.right_width() - 8.0;
        let (_, h) = self.window_size();
        let lowest = (h - 8.0 - height).max(crate::bars::TOOLBAR_H + 8.0);
        let top = (self.right.line_y.get() - 6.0).clamp(crate::bars::TOOLBAR_H + 8.0, lowest);
        Some([x1 - LINE_W, top, x1, top + height])
    }

    pub fn on_line_style(&self, p: (f64, f64)) -> bool {
        self.line_rect().is_some_and(|r| p.0 >= r[0] && p.0 < r[2] && p.1 >= r[1] && p.1 < r[3])
    }

    /// Closes the window (Esc); true if it was open.
    pub fn close_line_style(&mut self) -> bool {
        std::mem::take(&mut self.right.line_style)
    }

    /// A press while the window is open (like the color picker): on it, it
    /// works; anywhere else it closes. True when the press is used up
    /// (outside the panel, or on the button, which would open it again).
    pub fn line_style_press(&mut self, p: (f64, f64)) -> bool {
        if self.line_rect().is_none() || self.on_line_style(p) {
            return false;
        }
        self.right.line_style = false;
        self.redraw();
        let on_button = self.right_controls().controls.iter().any(|c| matches!(c, Control::Button { id, .. } if *id == OPEN) && {
            let r = c.rect();
            p.0 >= r[0] && p.0 < r[2] && p.1 >= r[1] && p.1 < r[3]
        });
        on_button || !self.on_right_panel(p)
    }

    /// With nothing outlined selected the window is closed for good.
    pub fn forget_line_style(&mut self) {
        if self.right.line_style && self.line_rect().is_none() {
            self.right.line_style = false;
        }
    }

    /// The window's controls (part of the right panel's, not scrolled).
    pub fn line_controls(&self, c: &mut Vec<Control>) {
        let (Some(r), Some(p)) = (self.line_rect(), self.selected_props()) else { return };
        self.line_rows(&p, c, r[0] + 12.0, r[1] + 6.0, r[2] - 12.0);
    }

    fn line_rows(&self, p: &editor::props::Props, c: &mut Vec<Control>, left: f64, mut y: f64, right: f64) -> f64 {
        let row = |y: f64| [left, y + (ROW - FIELD_H) / 2.0, right, y + (ROW + FIELD_H) / 2.0];
        c.push(Control::Heading { rect: [left, y, right, y + ROW], text: tr!("line-style") });
        y += ROW;
        // Dashes.
        c.push(Control::Note { rect: [left, y, right, y + ROW], text: tr!("line-dashes"), dim: true });
        y += ROW - 6.0;
        let names = [tr!("line-solid"), tr!("line-dashed"), tr!("line-dotted"), tr!("line-dash-dot"), tr!("line-own")];
        let selected = match p.dash {
            Shared::Same(d) => Some(dash_index(d)),
            Shared::Mixed => None,
        };
        let r = row(y);
        c.push(Control::Choice { id: DASHES, rect: r, options: options(&names), selected });
        y += ROW;
        if let Shared::Same(Dash::Own { dash, gap }) = p.dash {
            let half = (right - left - 8.0) / 2.0;
            let r = row(y);
            for (k, (id, label, v)) in [(DASH_LEN, tr!("line-dash-length"), dash), (GAP_LEN, tr!("line-gap-length"), gap)].into_iter().enumerate() {
                let x0 = r[0] + k as f64 * (half + 8.0);
                c.push(Control::Field { id, rect: [x0 + 44.0, r[1], x0 + half, r[3]], text: Unit::Pt.format(v), label: Some((label, [x0, r[1], x0 + 42.0, r[3]])), scrub: true });
            }
            y += ROW;
        }
        // Fitted to the corners, or exact lengths (dashed only).
        if !matches!(p.dash, Shared::Same(Dash::Solid)) {
            let r = row(y);
            let selected = match p.dash_exact {
                Shared::Same(exact) => Some(usize::from(exact)),
                Shared::Mixed => None,
            };
            c.push(Control::Choice { id: FIT, rect: r, options: options(&[tr!("line-fit-corners"), tr!("line-exact")]), selected });
            y += ROW;
        }
        // Ends.
        let r = row(y);
        let selected = match p.cap {
            Shared::Same(k) => CAPS.iter().position(|x| *x == k),
            Shared::Mixed => None,
        };
        c.push(Control::Note { rect: [left, y, left + 70.0, y + ROW], text: tr!("line-ends"), dim: true });
        c.push(Control::Choice { id: ENDS, rect: [left + 80.0, r[1], right, r[3]], options: options(&[tr!("line-flat"), tr!("line-round"), tr!("line-square")]), selected });
        y += ROW;
        // Position (closed shapes only).
        if p.closed {
            let r = row(y);
            let selected = match p.place {
                Shared::Same(k) => PLACES.iter().position(|x| *x == k),
                Shared::Mixed => None,
            };
            c.push(Control::Note { rect: [left, y, left + 70.0, y + ROW], text: tr!("line-position"), dim: true });
            c.push(Control::Choice { id: PLACE, rect: [left + 80.0, r[1], right, r[3]], options: options(&[tr!("line-inside"), tr!("line-centre"), tr!("line-outside")]), selected });
            y += ROW;
        }
        y
    }

    /// The outline width now (for turning a pattern into own lengths).
    fn line_width(&self) -> Length {
        match self.selected_props().map(|p| p.width) {
            Some(Shared::Same(Some(w))) => w,
            _ => Length::from_pt(1.0),
        }
    }

    /// The own lengths now: the Own pattern's, or the current pattern's
    /// first dash and gap.
    fn own_lengths(&self) -> (Length, Length) {
        let w = self.line_width();
        let times = |n: i64| Length::from_units(w.units() * n);
        match self.selected_props().map(|p| p.dash) {
            Some(Shared::Same(Dash::Own { dash, gap })) => (dash, gap),
            Some(Shared::Same(Dash::Dotted)) => (Length::ZERO, times(2)),
            Some(Shared::Same(Dash::DashDot)) => (times(4), times(2)),
            _ => (times(3), times(3)),
        }
    }

    pub fn line_click(&mut self, id: u32) {
        if id == OPEN {
            self.right.line_style = !self.right.line_style;
            self.redraw();
        }
    }

    pub fn line_choose(&mut self, id: u32, i: usize) {
        let change = match id {
            DASHES => Change::Dash(match i {
                0 => Dash::Solid,
                1 => Dash::Dashed,
                2 => Dash::Dotted,
                3 => Dash::DashDot,
                _ => {
                    let (dash, gap) = self.own_lengths();
                    Dash::Own { dash, gap }
                }
            }),
            ENDS => Change::Cap(CAPS[i.min(2)]),
            PLACE => Change::Place(PLACES[i.min(2)]),
            FIT => Change::DashExact(i == 1),
            _ => return,
        };
        self.apply_props_change(change);
    }

    /// The own dash or gap typed (points by default, other units converted).
    pub fn line_commit(&mut self, id: u32, text: &str) {
        let Ok(v) = editor::input::parse_length(text, Unit::Pt) else { return };
        if let Some(change) = self.own_change(id, v) {
            self.apply_props_change(change);
        }
    }

    fn own_change(&self, id: u32, v: Length) -> Option<Change> {
        let v = Length::from_units(v.units().max(0));
        let (dash, gap) = self.own_lengths();
        match id {
            DASH_LEN => Some(Change::Dash(Dash::Own { dash: v, gap })),
            GAP_LEN => Some(Change::Dash(Dash::Own { dash, gap: v })),
            _ => None,
        }
    }

    pub fn line_scrub_start(&mut self, id: u32) {
        self.right.live_step = false;
        let (dash, gap) = self.own_lengths();
        self.right.line_scrub = Some(if id == DASH_LEN { dash } else { gap }.to_pt());
        self.begin_endless_drag();
    }

    /// Label drag: 1 pt per 4 pixels (Shift 10, Ctrl 0.1).
    pub fn line_scrub(&mut self, id: u32, dx: f64) {
        let Some(start) = self.right.line_scrub else { return };
        let step = if self.canvas.shift { 10.0 } else if self.canvas.ctrl { 0.1 } else { 1.0 };
        let v = (start + (dx / 4.0).round() * step).max(0.0);
        if let Some(change) = self.own_change(id, Length::from_pt(v)) {
            self.apply_props_live(change);
        }
    }

    pub fn line_scrub_end(&mut self) {
        self.right.line_scrub = None;
        self.right.live_step = false;
        self.end_endless_drag();
    }
}
