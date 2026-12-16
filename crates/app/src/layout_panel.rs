//! The auto layout section of the right panel (Step 13d-3), as decided in
//! Step 9: for one selected auto layout frame its direction (Row, Column,
//! Grid with a column count), wrap, the gaps (with Auto), the padding (two
//! fields, left-right and top-bottom, that open into four; a link sets all
//! four), each side's size (Hug, Fixed, Fill), where the contents sit (a 3 x
//! 3 square of dots), and "Remove auto layout"; for other selections an
//! "Add auto layout (Shift+A)" button. Every change is one undo step.

use crate::App;
use document::edit::Command;
use document::model::{Direction, ItemAlign, Layout, ObjectKind, Sizing};
use document::units::Length;
use editor::input::parse_length_at;
use editor::props::{Change, LayoutChange};
use ui::{icon, tr, ChoiceOption, Control, Icon};

// Control ids (400 and up).
const SECTION: u32 = 400;
const ADD: u32 = 401;
const REMOVE: u32 = 402;
const DIRECTION: u32 = 403;
const COLUMNS: u32 = 404;
const WRAP: u32 = 405;
const GAP_H: u32 = 406;
const GAP_V: u32 = 407;
const AUTO: u32 = 408;
/// Padding: left-right and top-bottom together (when folded).
const PAD_SIDES: u32 = 410;
const PAD_ENDS: u32 = 411;
/// Padding one side: top, right, bottom, left (412..415).
const PAD: u32 = 412;
const PAD_OPEN: u32 = 416;
const PAD_LINK: u32 = 417;
const WIDTH: u32 = 420;
const HEIGHT: u32 = 421;
/// Where the contents sit: 9 dots (430..438), row by row.
const ALIGN: u32 = 430;

pub fn is_layout_id(id: u32) -> bool {
    (400..500).contains(&id)
}

const ROW: f64 = 32.0;
const FIELD_H: f64 = 26.0;
const ALIGNS: [ItemAlign; 3] = [ItemAlign::Start, ItemAlign::Center, ItemAlign::End];
const SIZINGS: [Sizing; 3] = [Sizing::Hug, Sizing::Fixed, Sizing::Fill];

impl App {
    /// The selected auto layout frame's settings (one frame only).
    fn selected_layout(&self) -> Option<Layout> {
        match self.canvas.tool.selection.ids.as_slice() {
            [id] => match &self.session.doc.find_object(*id)?.kind {
                ObjectKind::Frame(f) => f.layout,
                _ => None,
            },
            _ => None,
        }
    }

    /// The section's controls from `y` down; returns where the next section starts.
    pub fn layout_controls(&self, c: &mut Vec<Control>, mut y: f64, left: f64, right: f64) -> f64 {
        let unit = self.session.doc.unit();
        let row = |y: f64| [left, y + (ROW - FIELD_H) / 2.0, right, y + (ROW + FIELD_H) / 2.0];
        let Some(l) = self.selected_layout() else {
            // Anything else selected: one button.
            c.push(Control::Button { id: ADD, rect: row(y), text: tr!("layout-add") });
            return y + ROW + 4.0;
        };
        let open = !self.settings.folded_sections.iter().any(|s| s == "layout");
        c.push(Control::Section { id: SECTION, rect: [left - 4.0, y + 2.0, right, y + ROW - 2.0], text: tr!("layout-section"), open });
        y += ROW;
        if !open {
            return y + 4.0;
        }
        let text_options = |names: &[String]| names.iter().map(|t| ChoiceOption { icon: None, text: Some(t.clone()), tip: String::new() }).collect::<Vec<_>>();
        // Two labelled fields side by side, room for buttons at the end.
        let pair = |a: (u32, &str, String), b: (u32, &str, String), y: f64, end: f64, label_w: f64, c: &mut Vec<Control>| {
            let r = row(y);
            let half = (r[2] - end - r[0] - 8.0) / 2.0;
            for (i, (id, label, text)) in [a, b].into_iter().enumerate() {
                let x0 = r[0] + i as f64 * (half + 8.0);
                c.push(Control::Field { id, rect: [x0 + label_w, r[1], x0 + half, r[3]], text, label: Some((label.to_string(), [x0, r[1], x0 + label_w - 2.0, r[3]])), scrub: true });
            }
        };

        // Direction (and the grid's columns), wrap.
        let selected = match l.direction {
            Direction::Row => 0,
            Direction::Column => 1,
            Direction::Grid { .. } => 2,
        };
        c.push(Control::Choice { id: DIRECTION, rect: row(y), options: text_options(&[tr!("layout-row"), tr!("layout-column"), tr!("layout-grid")]), selected: Some(selected) });
        y += ROW;
        match l.direction {
            Direction::Grid { columns } => {
                let r = row(y);
                c.push(Control::Field { id: COLUMNS, rect: [r[0] + 64.0, r[1], r[0] + 130.0, r[3]], text: columns.to_string(), label: Some((tr!("grid-columns"), [r[0], r[1], r[0] + 62.0, r[3]])), scrub: true });
            }
            _ => {
                let r = row(y);
                c.push(Control::Toggle { id: WRAP, rect: r, label: tr!("layout-wrap"), on: l.wrap });
            }
        }
        y += ROW;

        // Gaps: across (↔) and down (↕); "Auto" where it applies.
        let (h, v) = match l.direction {
            Direction::Column => (l.gap_cross, l.gap),
            _ => (l.gap, l.gap_cross),
        };
        let (h_main, v_main) = match l.direction {
            Direction::Row => (true, false),
            Direction::Column => (false, true),
            Direction::Grid { .. } => (true, true),
        };
        let (h_auto, v_auto) = (l.auto_gap && h_main && l.width != Sizing::Hug, l.auto_gap && v_main && l.height != Sizing::Hug);
        let shown = |auto: bool, v: Length| if auto { tr!("auto") } else { unit.format(v) };
        pair((GAP_H, &tr!("layout-gap-across"), shown(h_auto, h)), (GAP_V, &tr!("layout-gap-down"), shown(v_auto, v)), y, 64.0, 50.0, c);
        let r = row(y);
        c.push(Control::Toggle { id: AUTO, rect: [r[2] - 60.0, r[1], r[2], r[3]], label: tr!("auto"), on: l.auto_gap });
        y += ROW;

        // Padding: two fields that open into four; the link sets all four.
        let p = l.padding;
        let both = |a: Length, b: Length| if a == b { unit.format(a) } else { tr!("mixed") };
        if self.right.padding_open {
            pair((PAD, &tr!("layout-pad-top"), unit.format(p.top)), (PAD + 1, &tr!("layout-pad-right"), unit.format(p.right)), y, 60.0, 50.0, c);
            y += ROW;
            pair((PAD + 2, &tr!("layout-pad-bottom"), unit.format(p.bottom)), (PAD + 3, &tr!("layout-pad-left"), unit.format(p.left)), y, 60.0, 50.0, c);
        } else {
            pair((PAD_SIDES, &tr!("layout-pad-sides"), both(p.left, p.right)), (PAD_ENDS, &tr!("layout-pad-ends"), both(p.top, p.bottom)), y, 60.0, 50.0, c);
        }
        let r = row(y);
        c.push(Control::IconButton { id: PAD_OPEN, rect: [r[2] - 56.0, r[1], r[2] - 30.0, r[3]], icon: icon(Icon::Scan), active: self.right.padding_open, tip: tr!("layout-pad-each") });
        c.push(Control::IconButton {
            id: PAD_LINK,
            rect: [r[2] - 26.0, r[1], r[2], r[3]],
            icon: icon(if self.right.padding_linked { Icon::Link } else { Icon::Unlink }),
            active: self.right.padding_linked,
            tip: tr!("link-all-four"),
        });
        y += ROW;

        // Sizes.
        let sizing = |s: Sizing| SIZINGS.iter().position(|x| *x == s);
        for (id, label, s) in [(WIDTH, tr!("layout-width"), l.width), (HEIGHT, tr!("layout-height"), l.height)] {
            let r = row(y);
            c.push(Control::Note { rect: [r[0], y, r[0] + 60.0, y + ROW], text: label, dim: true });
            c.push(Control::Choice { id, rect: [r[0] + 64.0, r[1], r[2], r[3]], options: text_options(&[tr!("layout-hug"), tr!("layout-fixed"), tr!("layout-fill")]), selected: sizing(s) });
            y += ROW;
        }

        // Where the contents sit: 3 x 3 dots; "Remove auto layout" next to it.
        let cell = 22.0;
        let top = y + 4.0;
        for (i, (ay, ax)) in ALIGNS.iter().flat_map(|ay| ALIGNS.iter().map(move |ax| (ay, ax))).enumerate() {
            let (cx, cy) = (left + (i % 3) as f64 * cell, top + (i / 3) as f64 * cell);
            let active = l.align_x == *ax && l.align_y == *ay;
            c.push(Control::IconButton { id: ALIGN + i as u32, rect: [cx, cy, cx + cell - 2.0, cy + cell - 2.0], icon: icon(Icon::Dot), active, tip: tr!("layout-place") });
        }
        c.push(Control::Button { id: REMOVE, rect: [left + 3.0 * cell + 16.0, top, right, top + FIELD_H], text: tr!("layout-remove") });
        y = top + 3.0 * cell + 8.0;
        y
    }

    // --- Changes ---------------------------------------------------------------------

    /// A length field's value now (for dragging its label).
    pub fn layout_value(&self, id: u32) -> Option<Length> {
        let l = self.selected_layout()?;
        let (h, v) = match l.direction {
            Direction::Column => (l.gap_cross, l.gap),
            _ => (l.gap, l.gap_cross),
        };
        let p = l.padding;
        // With auto gaps the gap shown is the measured one, not the stored one.
        let seen = |axis: editor::spacing::Axis, stored: Length| {
            let measured = l.auto_gap.then(|| self.selection_spacing().and_then(|sp| sp.gaps.iter().find(|g| g.kind == editor::spacing::GapKind::Between && g.axis == axis).map(|g| g.size))).flatten();
            measured.unwrap_or(stored)
        };
        Some(match id {
            GAP_H => seen(editor::spacing::Axis::Row, h),
            GAP_V => seen(editor::spacing::Axis::Column, v),
            PAD_SIDES => p.left,
            PAD_ENDS => p.top,
            x if x == PAD => p.top,
            x if x == PAD + 1 => p.right,
            x if x == PAD + 2 => p.bottom,
            x if x == PAD + 3 => p.left,
            _ => return None,
        })
    }

    pub fn layout_count(&self, id: u32) -> Option<u32> {
        match (id, self.selected_layout()?.direction) {
            (COLUMNS, Direction::Grid { columns }) => Some(columns),
            _ => None,
        }
    }

    /// The changes for a length (one or more, applied as one step).
    pub fn layout_changes(&self, id: u32, v: Length) -> Vec<Change> {
        let Some(l) = self.selected_layout() else { return Vec::new() };
        let gap = |horizontal: bool| match (l.direction, horizontal) {
            (Direction::Column, true) | (Direction::Row | Direction::Grid { .. }, false) => LayoutChange::GapCross(v),
            _ => LayoutChange::Gap(v),
        };
        let sides: Vec<u8> = match id {
            _ if self.right.padding_linked && (id == PAD_SIDES || id == PAD_ENDS || (PAD..PAD + 4).contains(&id)) => vec![0, 1, 2, 3],
            PAD_SIDES => vec![1, 3],
            PAD_ENDS => vec![0, 2],
            x if (PAD..PAD + 4).contains(&x) => vec![(x - PAD) as u8],
            _ => Vec::new(),
        };
        match id {
            GAP_H => vec![Change::Layout(gap(true))],
            GAP_V => vec![Change::Layout(gap(false))],
            _ => sides.into_iter().map(|s| Change::Layout(LayoutChange::Padding(s, v.max(Length::from_units(0))))).collect(),
        }
    }

    /// Apply changes to the selected frame as ONE undo step: worked out on a
    /// copy, then recorded as one replacement of the frame. True if it changed.
    pub fn apply_layout_changes(&mut self, changes: Vec<Change>) -> bool {
        let [id] = self.canvas.tool.selection.ids[..] else { return false };
        let reference = self.canvas.tool.reference;
        let mut copy = self.session.doc.clone();
        let mut scratch = document::history::History::new();
        let mut any = false;
        for change in changes {
            any |= matches!(editor::props::apply(&mut copy, &mut scratch, &[id], reference, change), Ok(true));
        }
        let Some(object) = copy.find_object(id).cloned().filter(|_| any) else { return false };
        let session = &mut self.session;
        session.history.execute(&mut session.doc, Command::Replace { object }).is_ok()
    }
}

impl App {
    /// A layout field's typed text: lengths (sums allowed) or the grid's columns.
    pub fn layout_commit(&mut self, id: u32, text: &str) {
        let changes = if id == COLUMNS {
            text.trim().parse::<u32>().ok().filter(|n| (1..=1000).contains(n)).map(|n| vec![Change::Layout(LayoutChange::Columns(n))]).unwrap_or_default()
        } else {
            parse_length_at(text, self.session.doc.unit(), self.session.doc.density()).map(|v| self.layout_changes(id, v)).unwrap_or_default()
        };
        if self.apply_layout_changes(changes) {
            self.changed();
        }
        self.update_overlay();
    }

    /// The changes for a count (the grid's columns).
    pub fn layout_count_changes(&self, id: u32, n: u32) -> Vec<Change> {
        if id == COLUMNS { vec![Change::Layout(LayoutChange::Columns(n.clamp(1, 1000)))] } else { Vec::new() }
    }

    pub fn layout_click(&mut self, id: u32) {
        let Some(l) = self.selected_layout().or(None) else {
            if id == ADD {
                self.auto_layout();
            }
            return;
        };
        let changes = match id {
            SECTION => {
                let folded = &mut self.settings.folded_sections;
                match folded.iter().position(|s| s == "layout") {
                    Some(i) => {
                        folded.remove(i);
                    }
                    None => folded.push("layout".into()),
                }
                if let Err(e) = self.settings.save() {
                    eprintln!("Could not save the settings: {e}");
                }
                Vec::new()
            }
            WRAP => vec![Change::Layout(LayoutChange::Wrap(!l.wrap))],
            AUTO => vec![Change::Layout(LayoutChange::AutoGap(!l.auto_gap))],
            PAD_OPEN => {
                self.right.padding_open = !self.right.padding_open;
                Vec::new()
            }
            PAD_LINK => {
                self.right.padding_linked = !self.right.padding_linked;
                Vec::new()
            }
            REMOVE => {
                // The frame stays, as a plain frame (its contents where they are).
                let [id] = self.canvas.tool.selection.ids[..] else { return };
                if let Some(mut object) = self.session.doc.find_object(id).cloned() {
                    if let ObjectKind::Frame(f) = &mut object.kind {
                        f.layout = None;
                    }
                    let session = &mut self.session;
                    if session.history.execute(&mut session.doc, Command::Replace { object }).is_ok() {
                        self.changed();
                    }
                }
                Vec::new()
            }
            x if (ALIGN..ALIGN + 9).contains(&x) => {
                let i = (x - ALIGN) as usize;
                vec![Change::Layout(LayoutChange::Align(ALIGNS[i % 3], ALIGNS[i / 3]))]
            }
            _ => Vec::new(),
        };
        if self.apply_layout_changes(changes) {
            self.changed();
        }
        self.update_overlay();
    }

    pub fn layout_choose(&mut self, id: u32, i: usize) {
        let Some(l) = self.selected_layout() else { return };
        let changes = match id {
            DIRECTION => {
                let columns = match l.direction {
                    Direction::Grid { columns } => columns,
                    _ => 2,
                };
                let d = [Direction::Row, Direction::Column, Direction::Grid { columns }][i.min(2)];
                vec![Change::Layout(LayoutChange::Direction(d))]
            }
            WIDTH => vec![Change::Layout(LayoutChange::Width(SIZINGS[i.min(2)]))],
            HEIGHT => vec![Change::Layout(LayoutChange::Height(SIZINGS[i.min(2)]))],
            _ => Vec::new(),
        };
        if self.apply_layout_changes(changes) {
            self.changed();
        }
        self.update_overlay();
    }
}
