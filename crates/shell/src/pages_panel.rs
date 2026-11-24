//! The left panel of the new window (Step 13c-1): the pages as small
//! pictures, one per row, with their numbers. A click goes to a page and
//! fits it; dragging a page moves it between two others (a blue line shows
//! where); right-click opens the page menu; the panel's right edge can be
//! dragged to make it wider (remembered); Ctrl+\ hides the side panels.

use crate::bars::TOOLBAR_H;
use crate::App;
use document::edit::Command;
use document::model::Document;
use std::time::Instant;
use ui::{Label, Menu, MenuItem, Widgets};

/// The panel's title row.
const HEADER_H: f64 = 32.0;
/// Space above each picture, between it and its number, and below.
const ROW_TOP: f64 = 10.0;
const NUMBER_H: f64 = 20.0;
const ROW_BOTTOM: f64 = 2.0;
/// The pictures leave this much room at the panel's sides.
const SIDE: f64 = 24.0;
/// The tallest picture is at most this many times the widest's width.
const TALL: f64 = 1.25;
/// How far the mouse must move before a page is dragged.
const DRAG_START_PX: f64 = 8.0;
/// The width handle: this close to the panel's edge.
const EDGE_GRAB_PX: f64 = 4.0;
pub const MIN_WIDTH: f64 = 140.0;
pub const MAX_WIDTH: f64 = 420.0;
/// Scrolling the list while a page is dragged near its top or bottom.
const EDGE_ZONE_PX: f64 = 40.0;
const EDGE_SPEED_MIN: f64 = 60.0;
const EDGE_SPEED_MAX: f64 = 1400.0;
/// Two-finger scrolling speed in the list (like the canvas).
const TOUCHPAD_SPEED: f64 = 2.0;
const WHEEL_STEP: f64 = 60.0;

/// Page menu entries.
const ADD: u32 = 1;
const DUPLICATE: u32 = 2;
const DELETE: u32 = 3;

/// A press on a page picture: maybe the start of a drag.
struct PagePress {
    page: usize,
    start: (f64, f64),
    dragging: bool,
}

#[derive(Default)]
pub struct PagesPanel {
    /// How far the list is scrolled down (window pixels).
    scroll: f64,
    press: Option<PagePress>,
    /// Dragging the panel's edge: where it started and the width then.
    resizing: Option<(f64, f64)>,
    /// The page list has the keyboard (Delete deletes the current page).
    pub focused: bool,
    /// The right-click menu, open.
    pub menu: Option<Menu>,
    /// The current page the list last showed (to scroll to a new one).
    shown_current: Option<usize>,
    /// Edge scrolling while dragging a page: when the list last moved.
    edge_last: Option<Instant>,
    /// The panel width the canvas was last laid out for.
    pub applied_width: Option<f64>,
}

/// One page's row in the list (window pixels).
struct Row {
    /// The whole row, the picture, and the number's top.
    row: [f64; 4],
    picture: [f64; 4],
}

impl App {
    /// The left panel's width (0 when the panels are hidden).
    pub fn left_width(&self) -> f64 {
        if self.settings.panels_hidden {
            0.0
        } else {
            self.settings.left_panel_width.clamp(MIN_WIDTH, MAX_WIDTH)
        }
    }

    /// One picture scale for all pages, so their sizes compare: the largest
    /// page fits the panel's width (and is never taller than 1.25 times it).
    fn thumb_scale(&self) -> f64 {
        let doc = &self.session.doc;
        let box_w = (self.left_width() - 2.0 * SIDE).max(20.0);
        let max_w = doc.pages.iter().map(|p| p.width.to_pt()).fold(1.0, f64::max);
        let max_h = doc.pages.iter().map(|p| p.height.to_pt()).fold(1.0, f64::max);
        (box_w / max_w).min(box_w * TALL / max_h)
    }

    /// The list's top and bottom (window pixels).
    fn list_area(&self) -> (f64, f64) {
        let (_, h) = self.window_size();
        (TOOLBAR_H + HEADER_H, h)
    }

    /// Where every page's row is now (scrolled), and the list's full height.
    fn page_rows(&self) -> (Vec<Row>, f64) {
        let scale = self.thumb_scale();
        let width = self.left_width();
        let (top, _) = self.list_area();
        let mut y = top - self.pages.scroll;
        let mut rows = Vec::new();
        for page in &self.session.doc.pages {
            let (w, h) = ((page.width.to_pt() * scale).round().max(4.0), (page.height.to_pt() * scale).round().max(4.0));
            let row_h = ROW_TOP + h + NUMBER_H + ROW_BOTTOM;
            let x = ((width - w) / 2.0).round();
            rows.push(Row { row: [0.0, y, width, y + row_h], picture: [x, y + ROW_TOP, x + w, y + ROW_TOP + h] });
            y += row_h;
        }
        let total = y + self.pages.scroll - top + ROW_TOP;
        (rows, total)
    }

    fn clamp_page_scroll(&mut self) {
        let (top, bottom) = self.list_area();
        let (_, total) = self.page_rows();
        self.pages.scroll = self.pages.scroll.clamp(0.0, (total - (bottom - top)).max(0.0));
    }

    /// Is a window point on the left panel (or on its width handle)?
    pub fn on_left_panel(&self, p: (f64, f64)) -> bool {
        let w = self.left_width();
        w > 0.0 && p.1 >= TOOLBAR_H && p.0 < w + EDGE_GRAB_PX
    }

    fn on_width_handle(&self, p: (f64, f64)) -> bool {
        let w = self.left_width();
        w > 0.0 && p.1 >= TOOLBAR_H && (p.0 - w).abs() <= EDGE_GRAB_PX
    }

    /// The page whose picture (or row) is under a window point.
    fn page_at(&self, p: (f64, f64)) -> Option<usize> {
        let (top, _) = self.list_area();
        if p.1 < top {
            return None;
        }
        let (rows, _) = self.page_rows();
        rows.iter().position(|r| p.1 >= r.row[1] && p.1 < r.row[3] && p.0 < r.row[2])
    }

    /// The gap a dragged page would land in: the number of pages whose
    /// middle is above the mouse.
    fn gap_at(&self, y: f64) -> usize {
        let (rows, _) = self.page_rows();
        rows.iter().filter(|r| (r.row[1] + r.row[3]) / 2.0 < y).count()
    }

    /// Something holds the panel (a page drag, the width handle).
    pub fn panel_holding(&self) -> bool {
        self.pages.press.is_some() || self.pages.resizing.is_some()
    }

    /// The pointer shape over the panel.
    pub fn panel_cursor(&self, p: (f64, f64)) -> winit::cursor::CursorIcon {
        use winit::cursor::CursorIcon;
        if self.pages.resizing.is_some() || self.on_width_handle(p) {
            CursorIcon::ColResize
        } else if self.pages.press.as_ref().is_some_and(|d| d.dragging) {
            CursorIcon::Grabbing
        } else {
            CursorIcon::Default
        }
    }

    // --- The mouse ---------------------------------------------------------------

    /// A press on the panel (window point): `right` = the right button.
    pub fn panel_press(&mut self, p: (f64, f64), right: bool) {
        self.finish_text_edit();
        if !right && self.on_width_handle(p) {
            self.pages.resizing = Some((p.0, self.left_width()));
            return;
        }
        self.pages.focused = true;
        let Some(page) = self.page_at(p) else { return };
        if right {
            // The page becomes current, then its menu opens.
            self.go_to_page_from_list(page, false);
            let last = self.session.doc.pages.len() > 1;
            let items = vec![
                MenuItem { id: ADD, label: "Add page after".into(), shortcut: "Ctrl+Shift+N".into(), enabled: true },
                MenuItem { id: DUPLICATE, label: "Duplicate page".into(), shortcut: "Ctrl+Shift+D".into(), enabled: true },
                MenuItem { id: DELETE, label: "Delete page".into(), shortcut: "Delete".into(), enabled: last },
            ];
            self.pages.menu = Some(Menu::new(p, items, self.window_size()));
            self.update_overlay();
            return;
        }
        self.pages.press = Some(PagePress { page, start: p, dragging: false });
        self.update_overlay();
    }

    /// The mouse moved while the panel holds it.
    pub fn panel_moved(&mut self, p: (f64, f64)) {
        if let Some((start_x, start_w)) = self.pages.resizing {
            self.settings.left_panel_width = (start_w + p.0 - start_x).clamp(MIN_WIDTH, MAX_WIDTH);
            self.canvas_area_changed();
            return;
        }
        if let Some(press) = self.pages.press.as_mut() {
            if !press.dragging && (p.0 - press.start.0).hypot(p.1 - press.start.1) >= DRAG_START_PX {
                press.dragging = true;
            }
            if press.dragging && self.pages.edge_last.is_none() && self.page_edge_speed() != 0.0 {
                self.pages.edge_last = Some(Instant::now());
            }
            self.redraw();
        }
    }

    /// Let go: the end of a width change (remembered), a click on a page
    /// (go there and fit it), or a dragged page dropped between two others.
    pub fn panel_release(&mut self) {
        if self.pages.resizing.take().is_some() {
            if let Err(e) = self.settings.save() {
                eprintln!("Could not save the settings: {e}");
            }
            return;
        }
        self.pages.edge_last = None;
        let Some(press) = self.pages.press.take() else { return };
        if !press.dragging {
            self.go_to_page_from_list(press.page, true);
            return;
        }
        let gap = self.gap_at(self.mouse.1);
        if gap != press.page && gap != press.page + 1 {
            let to = if gap > press.page { gap - 1 } else { gap };
            self.move_page(press.page, to);
        }
        self.update_overlay();
    }

    /// Esc while dragging a page: nothing changes.
    pub fn panel_cancel(&mut self) -> bool {
        self.pages.edge_last = None;
        let had = self.pages.press.take().is_some();
        if had {
            self.update_overlay();
        }
        had
    }

    /// Two-finger scrolling or the wheel over the list.
    pub fn panel_scroll(&mut self, dy_lines: Option<f64>, dy_pixels: Option<f64>) {
        let dy = dy_lines.map(|l| l * WHEEL_STEP).or(dy_pixels.map(|p| p * TOUCHPAD_SPEED)).unwrap_or(0.0);
        self.pages.scroll -= dy;
        self.clamp_page_scroll();
        self.redraw();
    }

    fn page_edge_speed(&self) -> f64 {
        if !self.pages.press.as_ref().is_some_and(|d| d.dragging) {
            return 0.0;
        }
        let (top, bottom) = self.list_area();
        let y = self.mouse.1;
        let depth = if y < top + EDGE_ZONE_PX {
            -(top + EDGE_ZONE_PX - y)
        } else if y > bottom - EDGE_ZONE_PX {
            y - (bottom - EDGE_ZONE_PX)
        } else {
            return 0.0;
        };
        let t = (depth.abs() / EDGE_ZONE_PX).min(1.0);
        depth.signum() * (EDGE_SPEED_MIN + (EDGE_SPEED_MAX - EDGE_SPEED_MIN) * t * t)
    }

    /// One frame of scrolling the list while a page is dragged at its edge.
    /// True while it goes on.
    pub fn page_edge_step(&mut self) -> bool {
        let Some(last) = self.pages.edge_last else { return false };
        let speed = self.page_edge_speed();
        if speed == 0.0 {
            self.pages.edge_last = None;
            return false;
        }
        let now = Instant::now();
        let dt = now.duration_since(last).as_secs_f64().min(0.05);
        self.pages.edge_last = Some(now);
        self.pages.scroll += speed * dt;
        self.clamp_page_scroll();
        true
    }

    /// Before drawing: when the current page changed, scroll the list just
    /// far enough to show it.
    pub fn reveal_current_page(&mut self) {
        let current = self.viewport.page;
        if self.pages.shown_current == Some(current) {
            return;
        }
        self.pages.shown_current = Some(current);
        let (rows, _) = self.page_rows();
        let Some(row) = rows.get(current) else { return };
        let (top, bottom) = self.list_area();
        if row.row[1] < top {
            self.pages.scroll -= top - row.row[1];
        } else if row.row[3] > bottom {
            self.pages.scroll += (row.row[3] - bottom).min(row.row[1] - top);
        }
        self.clamp_page_scroll();
    }

    // --- Page actions ------------------------------------------------------------

    /// Go to a page; `fit` = also fit it into the window (a click), like 0.
    fn go_to_page_from_list(&mut self, page: usize, fit: bool) {
        if page != self.viewport.page {
            self.canvas.tool.clear();
        }
        if fit {
            self.viewport.go_to_page(&self.session.doc, page);
        } else {
            self.viewport.set_page(&self.session.doc, page);
        }
        self.update_overlay();
    }

    /// A page change as one undo step; `make` gives the command and the page
    /// to show afterwards.
    fn page_command(&mut self, make: impl FnOnce(&mut Document) -> Option<(Command, usize)>) {
        let session = &mut self.session;
        let done = make(&mut session.doc).and_then(|(command, then)| session.history.execute(&mut session.doc, command).ok().map(|_| then));
        if let Some(then) = done {
            self.canvas.tool.clear();
            self.viewport.go_to_page(&self.session.doc, then);
            self.changed();
        }
    }

    /// A new empty page after the current one, with its size (Ctrl+Shift+N);
    /// or a copy of the current page with its objects (Ctrl+Shift+D).
    pub fn add_page(&mut self, duplicate: bool) {
        let current = self.viewport.page;
        self.page_command(|doc| {
            if current >= doc.pages.len() {
                return None;
            }
            let page = if duplicate { document::pages::duplicate(doc, current) } else { document::pages::blank_like(doc, current) };
            Some((Command::InsertPage { index: current + 1, page }, current + 1))
        });
    }

    /// Delete the current page with its objects (not the last page; Ctrl+Z
    /// brings it back).
    pub fn delete_page(&mut self) {
        let current = self.viewport.page;
        self.page_command(|doc| {
            let id = doc.pages.get(current)?.id;
            (doc.pages.len() > 1).then(|| (Command::DeletePage { id }, current.min(doc.pages.len() - 2)))
        });
    }

    fn move_page(&mut self, from: usize, to: usize) {
        self.page_command(|doc| {
            let id = doc.pages.get(from)?.id;
            (to < doc.pages.len() && to != from).then_some((Command::MovePage { id, index: to }, to))
        });
    }

    // --- The menu ----------------------------------------------------------------

    pub fn menu_open(&self) -> bool {
        self.pages.menu.is_some()
    }

    pub fn menu_hover(&mut self, p: (f64, f64)) {
        if self.pages.menu.as_mut().is_some_and(|m| m.hover(p)) {
            self.redraw();
        }
    }

    /// A press while the menu is open: outside, it closes; inside, nothing
    /// yet (the entry is chosen when the button is let go over it).
    pub fn menu_press(&mut self, p: (f64, f64)) {
        if !self.pages.menu.as_ref().is_some_and(|m| m.contains(p)) {
            self.pages.menu = None;
            self.redraw();
        }
    }

    pub fn menu_release(&mut self, p: (f64, f64)) {
        let chosen = self.pages.menu.as_mut().and_then(|m| {
            m.hover(p);
            m.item_at(p).and(m.chosen())
        });
        if let Some(id) = chosen {
            self.menu_choose(id);
        }
    }

    /// Keys while the menu is open: arrows move, Enter chooses, Esc closes.
    pub fn menu_key(&mut self, key: &winit::keyboard::Key<&str>) {
        use winit::keyboard::{Key, NamedKey};
        let Some(menu) = self.pages.menu.as_mut() else { return };
        match key {
            Key::Named(NamedKey::ArrowDown) => menu.step(true),
            Key::Named(NamedKey::ArrowUp) => menu.step(false),
            Key::Named(NamedKey::Enter) => {
                if let Some(id) = menu.chosen() {
                    self.menu_choose(id);
                }
                return;
            }
            Key::Named(NamedKey::Escape) => self.pages.menu = None,
            _ => {}
        }
        self.redraw();
    }

    fn menu_choose(&mut self, id: u32) {
        self.pages.menu = None;
        match id {
            ADD => self.add_page(false),
            DUPLICATE => self.add_page(true),
            DELETE => self.delete_page(),
            _ => {}
        }
        self.update_overlay();
    }

    /// Ctrl+\ : hide or show the side panels (remembered).
    pub fn toggle_panels(&mut self) {
        self.settings.panels_hidden = !self.settings.panels_hidden;
        self.pages.press = None;
        self.pages.focused = false;
        if let Err(e) = self.settings.save() {
            eprintln!("Could not save the settings: {e}");
        }
        self.canvas_area_changed();
    }

    // --- Drawing -----------------------------------------------------------------

    /// The panel, added to the widgets of the picture.
    pub fn panel_widgets(&self, out: &mut Widgets) {
        let width = self.left_width();
        if width <= 0.0 {
            return;
        }
        let (_, h) = self.window_size();
        let theme = &self.theme;
        out.bars.push(([0.0, TOOLBAR_H, width, h], false));
        // The panel's right edge (brighter while it is held).
        let edge = if self.pages.resizing.is_some() { theme.active } else { theme.divider };
        out.rects.push(([width - 1.0, TOOLBAR_H, width, h], edge));
        let (top, bottom) = self.list_area();
        let (rows, _) = self.page_rows();
        let current = self.viewport.page;
        let dragged = self.pages.press.as_ref().filter(|d| d.dragging).map(|d| d.page);
        // Everything in the list is cut to its visible part (never over the
        // title row or the toolbar).
        let first_rect = out.rects.len();
        for (i, r) in rows.iter().enumerate() {
            if r.row[3] < top || r.row[1] > bottom {
                continue;
            }
            let pic = r.picture;
            out.pages.push((i, pic, [0.0, top, width, bottom]));
            // The picture's edge: blue for the current page.
            let (color, t) = if i == current { (theme.active, 2.0) } else { (theme.divider, 1.0) };
            out.rects.push(([pic[0] - t, pic[1] - t, pic[2] + t, pic[1]], color));
            out.rects.push(([pic[0] - t, pic[3], pic[2] + t, pic[3] + t], color));
            out.rects.push(([pic[0] - t, pic[1], pic[0], pic[3]], color));
            out.rects.push(([pic[2], pic[1], pic[2] + t, pic[3]], color));
            if dragged == Some(i) {
                // The page being dragged looks lifted (paler).
                let mut veil = theme.bar;
                veil.3 = 150;
                out.rects.push((pic, veil));
            }
            let number = (i + 1).to_string();
            let nx = (width - ui::label_width(&number)) / 2.0;
            let ny = pic[3] + (NUMBER_H - ui::TEXT_SIZE * 1.2) / 2.0;
            if ny >= top {
                out.labels.push(Label { x: nx, y: ny, text: number, dim: i != current });
            }
        }
        // The blue line where a dragged page would land.
        if let Some(from) = dragged {
            let gap = self.gap_at(self.mouse.1);
            if gap != from && gap != from + 1 {
                let y = match (rows.get(gap.wrapping_sub(1)), rows.get(gap)) {
                    (Some(above), Some(below)) => (above.row[3] + below.row[1]) / 2.0 + ROW_TOP / 2.0,
                    (Some(above), None) => above.row[3] + ROW_TOP / 2.0,
                    (None, Some(below)) => below.row[1] + ROW_TOP / 2.0,
                    _ => top,
                };
                out.rects.push(([SIDE / 2.0, y - 1.0, width - SIDE / 2.0, y + 1.0], theme.active));
            }
        }
        for (r, _) in &mut out.rects[first_rect..] {
            r[1] = r[1].max(top);
            r[3] = r[3].min(bottom);
        }
        out.rects.retain(|(r, _)| r[3] > r[1]);
        out.rects.push(([0.0, top - 1.0, width - 1.0, top], theme.divider));
        let ty = TOOLBAR_H + (HEADER_H - ui::TEXT_SIZE * 1.2) / 2.0;
        out.labels.push(Label { x: 12.0, y: ty, text: "Pages".into(), dim: false });
        let count = format!("{}", self.session.doc.pages.len());
        out.labels.push(Label { x: width - 12.0 - ui::label_width(&count), y: ty, text: count, dim: true });
        out.menu = self.pages.menu.clone();
    }
}
