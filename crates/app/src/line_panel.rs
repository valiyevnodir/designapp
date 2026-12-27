//! The Line style window (Step 17b): opened by the "Line style…" button
//! under the outline width, beside the panel like the Typography window:
//! dashes (ready-made patterns that follow the width, or own lengths in
//! points), the ends of the line and of each dash, and where the outline
//! lies on a closed shape's edge (inside, centre, outside), and whether
//! dashes are fitted to the corners or keep their exact lengths. The outline's
//! corners stay with the shape's Corners setting.

use document::model::{Cap, Dash, Head, StrokePlace};
use document::units::{Length, Unit};
use editor::props::{Change, Shared};
use ui::{icon, tr, ChoiceOption, Control, Icon, Menu, MenuItem, MenuPicture};

use crate::App;

/// The button in the panel that opens the window.
pub const OPEN: u32 = 950;
const DASHES: u32 = 951;
const DASH_LEN: u32 = 952;
const GAP_LEN: u32 = 953;
const ENDS: u32 = 954;
const PLACE: u32 = 955;
const FIT: u32 = 956;
const PATTERN: u32 = 957;
/// The four sides' switches (960-963) and widths (964-967): top, right,
/// bottom, left.
const SIDE_ON: u32 = 960;
const SIDE_W: u32 = 964;
/// Arrowheads (Step 17c): the start's and end's buttons (970, 971) and
/// sizes (972, 973), the size link and the swap button.
const ARROW: u32 = 970;
const ARROW_SIZE: u32 = 972;
const ARROW_LINK: u32 = 974;
const ARROW_SWAP: u32 = 975;
/// The arrowhead lists' entries: 2600 + 10 x end + (0 none, 1.. the heads).
const MENU_ARROW: u32 = 2600;

pub fn is_arrow_menu(id: u32) -> bool {
    (MENU_ARROW..MENU_ARROW + 20).contains(&id)
}

fn head_name(head: Option<Head>) -> String {
    match head {
        None => tr!("arrow-none"),
        Some(Head::Arrow) => tr!("arrow-arrow"),
        Some(Head::OpenArrow) => tr!("arrow-open"),
        Some(Head::Triangle) => tr!("arrow-triangle"),
        Some(Head::Circle) => tr!("arrow-circle"),
        Some(Head::Square) => tr!("arrow-square"),
        Some(Head::Bar) => tr!("arrow-bar"),
    }
}

pub fn is_line_id(id: u32) -> bool {
    (950..990).contains(&id)
}

const ROW: f64 = 32.0;
const FIELD_H: f64 = 26.0;
const LINE_W: f64 = 300.0;
const CAPS: [Cap; 3] = [Cap::Flat, Cap::Round, Cap::Square];
const PLACES: [StrokePlace; 3] = [StrokePlace::Inside, StrokePlace::Centre, StrokePlace::Outside];

/// The ready-made patterns (the Dashed page).
const PATTERNS: [Dash; 3] = [Dash::Dashed, Dash::Dotted, Dash::DashDot];

/// Which dash page (0 Solid, 1 Dashed = a ready-made pattern, 2 Custom).
fn dash_page(d: Dash) -> usize {
    match d {
        Dash::Solid => 0,
        Dash::Dashed | Dash::Dotted | Dash::DashDot => 1,
        Dash::Own { .. } => 2,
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
        let x1 = self.window_size().0 - self.right_width() - self.story_width() - 8.0;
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
        // Dashes: Solid / Dashed (a ready-made pattern, always fitted to
        // the corners) / Custom (own lengths, fitted or exact).
        c.push(Control::Note { rect: [left, y, right, y + ROW], text: tr!("line-dashes"), dim: true });
        y += ROW - 6.0;
        let names = [tr!("line-solid"), tr!("line-dashed"), tr!("line-own")];
        let selected = match p.dash {
            Shared::Same(d) => Some(dash_page(d)),
            Shared::Mixed => None,
        };
        c.push(Control::Choice { id: DASHES, rect: row(y), options: options(&names), selected });
        y += ROW;
        match p.dash {
            Shared::Same(d @ (Dash::Dashed | Dash::Dotted | Dash::DashDot)) => {
                let selected = PATTERNS.iter().position(|x| *x == d);
                let names = [tr!("line-pattern-dash"), tr!("line-pattern-dot"), tr!("line-dash-dot")];
                c.push(Control::Choice { id: PATTERN, rect: row(y), options: options(&names), selected });
                y += ROW;
            }
            Shared::Same(Dash::Own { dash, gap }) => {
                let half = (right - left - 8.0) / 2.0;
                let r = row(y);
                for (k, (id, label, v)) in [(DASH_LEN, tr!("line-dash-length"), dash), (GAP_LEN, tr!("line-gap-length"), gap)].into_iter().enumerate() {
                    let x0 = r[0] + k as f64 * (half + 8.0);
                    c.push(Control::Field { id, rect: [x0 + 44.0, r[1], x0 + half, r[3]], text: Unit::Pt.format(v), label: Some((label, [x0, r[1], x0 + 42.0, r[3]])), scrub: true });
                }
                y += ROW;
                // Fitted to the corners, or exact lengths (own lengths only).
                let selected = match p.dash_exact {
                    Shared::Same(exact) => Some(usize::from(exact)),
                    Shared::Mixed => None,
                };
                c.push(Control::Choice { id: FIT, rect: row(y), options: options(&[tr!("line-fit-corners"), tr!("line-exact")]), selected });
                y += ROW;
            }
            _ => {}
        }
        // Ends: only where the line has ends (an open line, or dashes); a
        // solid outline round a closed shape has none.
        let r = row(y);
        let has_ends = p.open || !matches!(p.dash, Shared::Same(Dash::Solid));
        let selected = match p.cap {
            Shared::Same(k) => CAPS.iter().position(|x| *x == k),
            Shared::Mixed => None,
        };
        if has_ends {
            c.push(Control::Note { rect: [left, y, left + 70.0, y + ROW], text: tr!("line-ends"), dim: true });
            c.push(Control::Choice { id: ENDS, rect: [left + 80.0, r[1], right, r[3]], options: options(&[tr!("line-flat"), tr!("line-round"), tr!("line-square")]), selected });
            y += ROW;
        }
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
        // Arrowheads (open lines): a list for each end, a size when set.
        if p.open {
            let r = row(y);
            c.push(Control::Note { rect: [left, y, right - 60.0, y + ROW], text: tr!("line-arrows"), dim: true });
            let linked = !self.right.arrow_unlinked;
            c.push(Control::IconButton { id: ARROW_LINK, rect: [right - 56.0, r[1], right - 30.0, r[3]], icon: icon(if linked { Icon::Link } else { Icon::Unlink }), active: linked, tip: tr!("arrow-link") });
            c.push(Control::IconButton { id: ARROW_SWAP, rect: [right - 26.0, r[1], right, r[3]], icon: icon(Icon::ArrowLeftRight), active: false, tip: tr!("arrow-swap") });
            y += ROW;
            for (end, (arrow, name)) in p.arrows.into_iter().zip([tr!("arrow-start"), tr!("arrow-end")]).enumerate() {
                let r = row(y);
                c.push(Control::Note { rect: [left, y, left + 50.0, y + ROW], text: name, dim: true });
                let text = match arrow {
                    Shared::Same(a) => head_name(a.map(|a| a.head)),
                    Shared::Mixed => tr!("mixed"),
                };
                c.push(Control::Button { id: ARROW + end as u32, rect: [left + 54.0, r[1], left + 170.0, r[3]], text: format!("{text} ▾") });
                if !matches!(arrow, Shared::Same(None)) {
                    let text = match arrow {
                        Shared::Same(Some(a)) => format!("{}%", a.size),
                        _ => tr!("mixed"),
                    };
                    c.push(Control::Field { id: ARROW_SIZE + end as u32, rect: [left + 212.0, r[1], r[2], r[3]], text, label: Some((tr!("arrow-size"), [left + 176.0, r[1], left + 210.0, r[3]])), scrub: true });
                }
                y += ROW;
            }
        }
        // Sides (rectangles and frames): each side on or off, its own width.
        if let Some(sides) = p.sides {
            c.push(Control::Note { rect: [left, y, right, y + ROW], text: tr!("line-sides"), dim: true });
            y += ROW - 6.0;
            let names = [tr!("line-side-top"), tr!("line-side-right"), tr!("line-side-bottom"), tr!("line-side-left")];
            let unit = self.session.doc.unit();
            for (i, (side, name)) in sides.into_iter().zip(names).enumerate() {
                let r = row(y);
                let on = !matches!(side, Shared::Same(None));
                c.push(Control::Toggle { id: SIDE_ON + i as u32, rect: [r[0], r[1], r[0] + 110.0, r[3]], label: name, on });
                if on {
                    let text = match side {
                        Shared::Same(Some(w)) => unit.format(w),
                        _ => tr!("mixed"),
                    };
                    c.push(Control::Field { id: SIDE_W + i as u32, rect: [r[0] + 162.0, r[1], r[2], r[3]], text, label: Some((tr!("line-side-width"), [r[0] + 112.0, r[1], r[0] + 160.0, r[3]])), scrub: true });
                }
                y += ROW;
            }
        }
        y
    }

    /// One side's width now (None = off or mixed).
    fn side_width(&self, i: usize) -> Option<Length> {
        match self.selected_props()?.sides?[i] {
            Shared::Same(w) => w,
            Shared::Mixed => None,
        }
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

    /// The arrowhead's size at one end now (None = no head or mixed).
    fn arrow_size(&self, end: usize) -> Option<u16> {
        match self.selected_props()?.arrows[end] {
            Shared::Same(a) => a.map(|a| a.size),
            Shared::Mixed => None,
        }
    }

    /// Which ends a size change sets: both when linked.
    fn size_ends(&self, end: usize) -> [bool; 2] {
        if self.right.arrow_unlinked { [end == 0, end == 1] } else { [true, true] }
    }

    /// An arrowhead list entry chosen.
    pub fn arrow_menu_choose(&mut self, id: u32) {
        let (end, i) = (((id - MENU_ARROW) / 10) as usize, ((id - MENU_ARROW) % 10) as usize);
        let head = i.checked_sub(1).and_then(|i| Head::ALL.get(i).copied());
        // A new head takes the other end's size when the sizes are linked.
        let size = if self.right.arrow_unlinked { None } else { self.arrow_size(1 - end) };
        self.apply_props_change(Change::Arrow(end, head, size));
    }

    pub fn line_click(&mut self, id: u32) {
        if id == ARROW || id == ARROW + 1 {
            let end = (id - ARROW) as usize;
            let current = match self.selected_props().map(|p| p.arrows[end]) {
                Some(Shared::Same(a)) => Some(a.map(|a| a.head)),
                _ => None,
            };
            let heads = std::iter::once(None).chain(Head::ALL.into_iter().map(Some));
            let items = heads
                .enumerate()
                .map(|(i, head)| MenuItem {
                    id: MENU_ARROW + 10 * end as u32 + i as u32,
                    label: if current == Some(head) { format!("{} ✓", head_name(head)) } else { head_name(head) },
                    shortcut: String::new(),
                    enabled: true,
                    picture: Some(MenuPicture::Arrow { head, start: end == 0 }),
                })
                .collect();
            let rect = self.right_controls().controls.iter().find(|c| matches!(c, Control::Button { id: b, .. } if *b == id)).map(|c| c.rect());
            let rect = rect.unwrap_or([self.mouse.0, self.mouse.1, self.mouse.0, self.mouse.1]);
            self.pages.menu = Some(Menu::at_button(rect, items, self.window_size()));
            self.redraw();
        }
        if id == ARROW_LINK {
            self.right.arrow_unlinked = !self.right.arrow_unlinked;
            // Linking makes both sizes the start's.
            if !self.right.arrow_unlinked {
                if let Some(size) = self.arrow_size(0).or(self.arrow_size(1)) {
                    self.apply_props_change(Change::ArrowSize([true, true], size));
                }
            }
            self.redraw();
        }
        if id == ARROW_SWAP {
            self.apply_props_change(Change::SwapArrows);
        }
        if id == OPEN {
            self.right.line_style = !self.right.line_style;
            self.redraw();
        }
        if (SIDE_ON..SIDE_ON + 4).contains(&id) {
            let i = (id - SIDE_ON) as usize;
            let on = self.side_width(i).is_some();
            // A side turned on gets the outline's width (the widest side's).
            self.apply_props_change(Change::Side(i, if on { None } else { Some(self.line_width()) }));
        }
    }

    pub fn line_choose(&mut self, id: u32, i: usize) {
        let change = match id {
            DASHES => Change::Dash(match i {
                0 => Dash::Solid,
                1 => match self.selected_props().map(|p| p.dash) {
                    Some(Shared::Same(d @ (Dash::Dashed | Dash::Dotted | Dash::DashDot))) => d,
                    _ => Dash::Dashed,
                },
                _ => {
                    let (dash, gap) = self.own_lengths();
                    Dash::Own { dash, gap }
                }
            }),
            PATTERN => Change::Dash(PATTERNS[i.min(2)]),
            ENDS => Change::Cap(CAPS[i.min(2)]),
            PLACE => Change::Place(PLACES[i.min(2)]),
            FIT => Change::DashExact(i == 1),
            _ => return,
        };
        self.apply_props_change(change);
    }

    /// The own dash or gap typed (points by default, other units converted).
    pub fn line_commit(&mut self, id: u32, text: &str) {
        if id == ARROW_SIZE || id == ARROW_SIZE + 1 {
            let t = text.trim().trim_end_matches('%');
            if let Some(v) = editor::input::parse_number(t) {
                let v = v.round().clamp(1.0, 10000.0) as u16;
                self.apply_props_change(Change::ArrowSize(self.size_ends((id - ARROW_SIZE) as usize), v));
            }
            return;
        }
        if (SIDE_W..SIDE_W + 4).contains(&id) {
            let unit = self.session.doc.unit();
            if let Ok(v) = editor::input::parse_length_at(text, unit, self.session.doc.density()) {
                let v = Length::from_units(v.units().max(0));
                self.apply_props_change(Change::Side((id - SIDE_W) as usize, Some(v)));
            }
            return;
        }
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
        let start = if id == ARROW_SIZE || id == ARROW_SIZE + 1 {
            Length::from_pt(f64::from(self.arrow_size((id - ARROW_SIZE) as usize).unwrap_or(100)))
        } else if (SIDE_W..SIDE_W + 4).contains(&id) {
            self.side_width((id - SIDE_W) as usize).unwrap_or_else(|| self.line_width())
        } else {
            let (dash, gap) = self.own_lengths();
            if id == DASH_LEN { dash } else { gap }
        };
        self.right.line_scrub = Some(start.to_pt());
        self.begin_endless_drag();
    }

    /// Label drag: dash and gap 1 pt per 4 pixels (Shift 10, Ctrl 0.1); a
    /// side's width by the document unit's steps, like the outline width.
    pub fn line_scrub(&mut self, id: u32, dx: f64) {
        let Some(start) = self.right.line_scrub else { return };
        // Arrowhead size: 5% per 4 pixels (Shift 25, Ctrl 1).
        if id == ARROW_SIZE || id == ARROW_SIZE + 1 {
            let step = if self.canvas.shift { 25.0 } else if self.canvas.ctrl { 1.0 } else { 5.0 };
            let v = (start + (dx / 4.0).round() * step).clamp(1.0, 10000.0) as u16;
            self.apply_props_live(Change::ArrowSize(self.size_ends((id - ARROW_SIZE) as usize), v));
            return;
        }
        if (SIDE_W..SIDE_W + 4).contains(&id) {
            let (fine, normal, big) = self.session.doc.unit().nudges();
            let step = if self.canvas.shift { big } else if self.canvas.ctrl { fine } else { normal };
            let steps = (dx / 4.0).round() as i64;
            let v = Length::from_units((Length::from_pt(start).units() + step.units() * steps).max(0));
            self.apply_props_live(Change::Side((id - SIDE_W) as usize, Some(v)));
            return;
        }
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
