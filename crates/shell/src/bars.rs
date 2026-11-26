//! The toolbar of the new window (Step 13b-1; the status line's numbers
//! live in it too), built from the `ui` widgets for every picture.

use crate::App;
use document::units::Length;
use editor::draw::Shape;
use editor::session::SaveState;
use editor::snap::RefPoint;
use ui::{icon, Button, Icon, Label, Widgets};

/// The toolbar's height, in window pixels.
pub const TOOLBAR_H: f64 = 44.0;
const BUTTON: f64 = 32.0;

/// What the buttons do (their ids).
const SELECT: u32 = 1;
const RECTANGLE: u32 = 2;
const ELLIPSE: u32 = 3;
const LINE: u32 = 4;
const TEXT: u32 = 5;
const SAVE: u32 = 10;
const UNDO: u32 = 11;
const REDO: u32 = 12;
const ZOOM: u32 = 13;
/// The reference point's nine squares: 20 .. 28, row by row.
const REFERENCE: u32 = 20;

const REF_POINTS: [RefPoint; 9] = [
    RefPoint::TopLeft,
    RefPoint::Top,
    RefPoint::TopRight,
    RefPoint::Left,
    RefPoint::Center,
    RefPoint::Right,
    RefPoint::BottomLeft,
    RefPoint::Bottom,
    RefPoint::BottomRight,
];

impl App {
    /// The window's size in window pixels.
    pub fn window_size(&self) -> (f64, f64) {
        (self.viewport.width + self.left_width() + self.right_width(), self.viewport.height + TOOLBAR_H)
    }

    /// The toolbar as it is now: tools on the left, the document's name and
    /// save state in the middle; on the right undo, redo and zoom, and before
    /// them the reference point and the numbers (selection, page, mouse).
    /// Nothing overlaps: when the window is too narrow, the mouse position
    /// goes first, then the page number, then the selection's numbers, then
    /// the name (the save icon stays).
    pub fn build_widgets(&self) -> Widgets {
        let (w, _) = self.window_size();
        let mut out = Widgets { bars: vec![([0.0, 0.0, w, TOOLBAR_H], false)], ..Widgets::default() };
        let top = (TOOLBAR_H - BUTTON) / 2.0;
        let text_y = (TOOLBAR_H - ui::TEXT_SIZE * 1.2) / 2.0;
        let button = |id, x: f64, icon_char, tip: &str, active| Button {
            id,
            rect: [x, top, x + BUTTON, top + BUTTON],
            icon: Some(icon_char),
            label: None,
            active,
            tip: tip.to_string(),
        };
        const GAP: f64 = 4.0;
        const GROUP_GAP: f64 = 20.0;

        // The tools, on the left.
        let current = self.canvas.draw.as_ref().map(|d| d.shape);
        let tools = [
            (SELECT, icon(Icon::MousePointer2), "Select and move (V)", None),
            (RECTANGLE, icon(Icon::Square), "Rectangle (R)", Some(Shape::Rectangle)),
            (ELLIPSE, icon(Icon::Circle), "Ellipse (O)", Some(Shape::Ellipse)),
            (LINE, icon(Icon::Slash), "Line (L)", Some(Shape::Line)),
            (TEXT, icon(Icon::Type), "Text (T)", Some(Shape::Text)),
        ];
        let mut left = 8.0;
        for (id, ch, tip, shape) in tools {
            out.buttons.push(button(id, left, ch, tip, current == shape));
            left += BUTTON + GAP;
        }

        // Undo, redo, zoom: at the right edge.
        let zoom = self.viewport.zoom_percent(&self.session.doc).map_or(String::new(), |z| format!("{z:.0}%"));
        let zoom_w = ui::label_width(&zoom) + 16.0;
        let mut right = w - 8.0 - zoom_w;
        out.buttons.push(Button { id: ZOOM, rect: [right, top, right + zoom_w, top + BUTTON], icon: None, label: Some(zoom), active: false, tip: "Zoom (click: fit the page, 0)".into() });
        right -= GAP + BUTTON;
        out.buttons.push(button(REDO, right, icon(Icon::Redo2), "Redo (Ctrl+Shift+Z)", false));
        right -= GAP + BUTTON;
        out.buttons.push(button(UNDO, right, icon(Icon::Undo2), "Undo (Ctrl+Z)", false));

        // The reference point: 3 x 3 small squares before them.
        let cell = 8.0;
        let gap = 2.0;
        let grid = 3.0 * cell + 2.0 * gap;
        right -= GROUP_GAP + grid;
        let grid_top = (TOOLBAR_H - grid) / 2.0;
        for (i, point) in REF_POINTS.iter().enumerate() {
            let (cx, cy) = (right + (i % 3) as f64 * (cell + gap), grid_top + (i / 3) as f64 * (cell + gap));
            out.buttons.push(Button {
                id: REFERENCE + i as u32,
                rect: [cx, cy, cx + cell, cy + cell],
                icon: None,
                label: None,
                active: self.canvas.tool.reference == *point,
                tip: "Reference point: what x and y measure".into(),
            });
        }

        // The name and save state.
        let (state_icon, state_tip) = match self.session.state() {
            SaveState::Untouched => (Icon::Circle, "New document: saved as soon as you change something".to_string()),
            SaveState::Pending => (Icon::CircleDot, "Changes not saved yet: saving in a moment (click to save now)".to_string()),
            SaveState::Saved => (Icon::Check, "Saved and checked by reading the file back".to_string()),
            SaveState::Failed(problem) => (Icon::TriangleAlert, format!("Not saved: {problem} (click to try again)")),
        };
        let name = self.session.name().to_string();
        let name_w = ui::label_width(&name) + GAP;

        // The numbers, most important first: selection, page, mouse.
        let doc = &self.session.doc;
        let unit = doc.display_unit;
        let fmt = |l: Length| format!("{} {}", unit.format(l), unit.name());
        let mut numbers = Vec::new();
        if let Some((b, count)) = self.canvas.tool.selection_bounds(doc) {
            let (rx, ry) = self.canvas.tool.reference.of(&b);
            let many = if count > 1 { format!("{count} objects   ") } else { String::new() };
            numbers.push((format!("{many}x {}   y {}   w {}   h {}", fmt(rx), fmt(ry), fmt(b.width()), fmt(b.height())), false));
        }
        numbers.push((format!("page {} of {}", self.viewport.page + 1, doc.pages.len()), true));
        if let Some((px, py)) = self.page_point_of_mouse() {
            numbers.push((format!("x {}   y {}", fmt(Length::from_pt(px)), fmt(Length::from_pt(py))), true));
        }
        let widths: Vec<f64> = numbers.iter().map(|(t, _)| ui::label_width(t)).collect();
        // Drop numbers from the end until the name fits between the tools
        // and the right side; then, if needed, the name itself.
        let fits = |n: usize, name_w: f64| {
            let used: f64 = widths[..n].iter().map(|w| w + GROUP_GAP).sum();
            left + GROUP_GAP + name_w + BUTTON + GROUP_GAP + used <= right
        };
        let mut keep = numbers.len();
        while keep > 0 && !fits(keep, name_w) {
            keep -= 1;
        }
        let show_name = fits(keep, name_w);
        for ((text, dim), width) in numbers.into_iter().zip(&widths).take(keep) {
            right -= GROUP_GAP + width;
            out.labels.push(Label { x: right, y: text_y, text, dim });
        }
        // The name in the middle of the window when there is room, else as
        // far towards it as the neighbours allow.
        let block = if show_name { name_w } else { 0.0 } + BUTTON;
        let x = ((w - block) / 2.0).min(right - GROUP_GAP - block).max(left + GROUP_GAP);
        if show_name {
            out.labels.push(Label { x, y: text_y, text: name, dim: false });
        }
        out.buttons.push(button(SAVE, x + block - BUTTON, icon(state_icon), &state_tip, false));
        // The left panel; a guide's position box, over the canvas.
        self.panel_widgets(&mut out);
        self.right_widgets(&mut out);
        self.font_list_widgets(&mut out);
        self.guide_widgets(&mut out);
        out
    }

    /// The mouse's position on the current page (points), if it is over the canvas.
    fn page_point_of_mouse(&self) -> Option<(f64, f64)> {
        let (mx, my) = self.mouse;
        let (w, h) = self.window_size();
        if my < TOOLBAR_H || my >= h || mx < self.left_width() || mx >= w - self.right_width() {
            return None;
        }
        self.viewport.page_point(&self.session.doc, self.pointer.0, self.pointer.1)
    }

    /// A button was clicked.
    pub fn button_clicked(&mut self, id: u32) {
        match id {
            SELECT => self.set_tool(None),
            RECTANGLE => self.set_tool(Some(Shape::Rectangle)),
            ELLIPSE => self.set_tool(Some(Shape::Ellipse)),
            LINE => self.set_tool(Some(Shape::Line)),
            TEXT => self.set_tool(Some(Shape::Text)),
            SAVE => self.save_now(),
            UNDO => self.undo(false),
            REDO => self.undo(true),
            ZOOM => self.viewport.fit(),
            _ if (REFERENCE..REFERENCE + 9).contains(&id) => {
                let point = REF_POINTS[(id - REFERENCE) as usize];
                self.canvas.tool.reference = point;
                self.settings.reference_point = point;
                if let Err(e) = self.settings.save() {
                    eprintln!("Could not save the settings: {e}");
                }
            }
            _ => {}
        }
        self.update_overlay();
    }
}
