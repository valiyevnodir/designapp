//! The toolbar of the new window (Step 13b-1; the status line's numbers
//! live in it too), built from the `ui` widgets for every picture.

use crate::App;
use document::units::Length;
use editor::draw::Shape;
use editor::session::SaveState;
use editor::snap::RefPoint;
use ui::{icon, tr, Button, Icon, Label, Widgets};

/// The title row (menus, the document's name, the window buttons; Step
/// 13e-2: our own, instead of the desktop's title bar) and the toolbar
/// below it, in window pixels. `TOOLBAR_H` is the whole top area.
pub const TITLE_H: f64 = 34.0;
const BAR_H: f64 = 44.0;
pub const TOOLBAR_H: f64 = TITLE_H + BAR_H;
const BUTTON: f64 = 32.0;
/// The title row's buttons: the menu titles (40 + i), the window's buttons.
pub const MENU_TITLE: u32 = 40;
const MINIMIZE: u32 = 50;
const MAXIMIZE: u32 = 51;
const CLOSE: u32 = 52;
const TITLE_BUTTON: f64 = 28.0;
const WINDOW_BUTTON_W: f64 = 40.0;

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
const HISTORY: u32 = 14;
/// The reference point's nine squares: 20 .. 28, row by row.
const REFERENCE: u32 = 20;

/// The name of a reference point square (for screen readers).
pub fn reference_place(id: u32) -> Option<&'static str> {
    const PLACES: [&str; 9] =
        ["ref-top-left", "ref-top", "ref-top-right", "ref-left", "ref-center", "ref-right", "ref-bottom-left", "ref-bottom", "ref-bottom-right"];
    id.checked_sub(REFERENCE).and_then(|i| PLACES.get(i as usize).copied())
}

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
        (self.viewport.width + self.left_width() + self.story_width() + self.right_width(), self.viewport.height + TOOLBAR_H)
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
        let top = TITLE_H + (BAR_H - BUTTON) / 2.0;
        let text_y = TITLE_H + (BAR_H - ui::text_size() * 1.2) / 2.0;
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
            (SELECT, icon(Icon::MousePointer2), tr!("tool-select"), None),
            (RECTANGLE, icon(Icon::Square), tr!("tool-rectangle"), Some(Shape::Rectangle)),
            (ELLIPSE, icon(Icon::Circle), tr!("tool-ellipse"), Some(Shape::Ellipse)),
            (LINE, icon(Icon::Slash), tr!("tool-line"), Some(Shape::Line)),
            (TEXT, icon(Icon::Type), tr!("tool-text"), Some(Shape::Text)),
        ];
        self.title_widgets(&mut out);
        let mut left = 8.0;
        for (id, ch, tip, shape) in tools {
            out.buttons.push(button(id, left, ch, &tip, current == shape));
            left += BUTTON + GAP;
        }

        // Undo, redo, zoom: at the right edge.
        let zoom = self.viewport.zoom_percent(&self.session.doc).map_or(String::new(), |z| format!("{z:.0}%"));
        let zoom_w = ui::label_width(&zoom) + 16.0;
        let mut right = w - 8.0 - zoom_w;
        out.buttons.push(Button { id: ZOOM, rect: [right, top, right + zoom_w, top + BUTTON], icon: None, label: Some(zoom), active: false, tip: tr!("bar-zoom") });
        right -= GAP + BUTTON;
        out.buttons.push(button(HISTORY, right, icon(Icon::History), &tr!("bar-history"), self.history_open()));
        right -= GAP + BUTTON;
        out.buttons.push(button(REDO, right, icon(Icon::Redo2), &tr!("bar-redo"), false));
        right -= GAP + BUTTON;
        out.buttons.push(button(UNDO, right, icon(Icon::Undo2), &tr!("bar-undo"), false));

        // The reference point: 3 x 3 small squares before them.
        let cell = 8.0;
        let gap = 2.0;
        let grid = 3.0 * cell + 2.0 * gap;
        right -= GROUP_GAP + grid;
        let grid_top = TITLE_H + (BAR_H - grid) / 2.0;
        for (i, point) in REF_POINTS.iter().enumerate() {
            let (cx, cy) = (right + (i % 3) as f64 * (cell + gap), grid_top + (i / 3) as f64 * (cell + gap));
            out.buttons.push(Button {
                id: REFERENCE + i as u32,
                rect: [cx, cy, cx + cell, cy + cell],
                icon: None,
                label: None,
                active: self.canvas.tool.reference == *point,
                tip: tr!("bar-reference"),
            });
        }


        // The numbers, most important first: selection, page, mouse.
        let doc = &self.session.doc;
        let unit = doc.unit();
        let fmt = |l: Length| format!("{} {}", unit.format(l), unit.name());
        let mut numbers = Vec::new();
        if let Some((b, count)) = self.canvas.wide.numbers.or_else(|| self.canvas.tool.selection_bounds(doc)) {
            let (mut rx, mut ry) = self.canvas.tool.reference.of(&b);
            let (mut w, mut h) = (b.width(), b.height());
            // One object: its own numbers (a turned one's own size).
            if let (1, [o]) = (count, &self.canvas.tool.selected(doc)[..]) {
                if let (Some(a), Some(s)) = (editor::rotate::anchor(o, self.canvas.tool.reference), editor::rotate::own_size(o)) {
                    (rx, ry, w, h) = (a.0, a.1, s.0, s.1);
                }
            }
            let many = if count > 1 { format!("{}   ", tr!("bar-objects", count = count)) } else { String::new() };
            numbers.push((format!("{many}{}", tr!("bar-selection", x = fmt(rx), y = fmt(ry), w = fmt(w), h = fmt(h))), false));
        }
        if !self.session.doc.item.loose && !self.nothing_selected() {
            numbers.push((tr!("bar-page-of", page = self.viewport.page + 1, pages = doc.pages.len()), true));
        }
        if let Some((px, py)) = self.page_point_of_mouse() {
            numbers.push((tr!("bar-mouse", x = fmt(Length::from_pt(px)), y = fmt(Length::from_pt(py))), true));
        }
        let widths: Vec<f64> = numbers.iter().map(|(t, _)| ui::label_width(t)).collect();
        // Drop numbers from the end until the name fits between the tools
        // and the right side; then, if needed, the name itself.
        let fits = |n: usize| {
            let used: f64 = widths[..n].iter().map(|w| w + GROUP_GAP).sum();
            left + GROUP_GAP + used <= right
        };
        let mut keep = numbers.len();
        while keep > 0 && !fits(keep) {
            keep -= 1;
        }
        for ((text, dim), width) in numbers.into_iter().zip(&widths).take(keep) {
            right -= GROUP_GAP + width;
            out.labels.push(Label { x: right, y: text_y, text, dim });
        }
        // The left panel; a guide's position box, over the canvas.
        self.panel_widgets(&mut out);
        self.menu_widgets(&mut out);
        self.story_widgets(&mut out);
        match self.canvas.wide.panel.take() {
            Some(panel) => {
                out.bars.extend(panel.bars);
                out.popups.extend(panel.popups);
                out.buttons.extend(panel.buttons);
                out.labels.extend(panel.labels);
                out.fields.extend(panel.fields);
                out.rects.extend(panel.rects);
                out.backs.extend(panel.backs);
                out.panel.extend(panel.panel);
                out.icons.extend(panel.icons);
            }
            None => {
                self.right_widgets(&mut out);
                self.font_list_widgets(&mut out);
            }
        }
        self.focus_widgets(&mut out);
        self.guide_widgets(&mut out);
        self.tab_ruler_widgets(&mut out);
        self.find_widgets(&mut out);
        // Turning with the mouse: the angle next to the pointer.
        if let Some(angle) = self.canvas.tool.rotating() {
            let text = crate::right_panel::format_angle((angle * document::turn::DEGREE as f64).round() as i64);
            let size = ui::text_size();
            let (w, h) = (ui::label_width(&text) + 12.0, size * 1.6);
            let (x, y) = (self.mouse.0 + 18.0, self.mouse.1 + 18.0);
            out.panel.push(render::ui::UiItem::Rect { rect: [x, y, x + w, y + h], color: self.theme.popup, radius: 4.0 });
            out.panel.push(render::ui::UiItem::Text { x: x + 6.0, y: y + (h - size * 1.2) / 2.0, size, weight: 400, color: self.theme.text, text });
        }
        // A short message at the bottom (a toast): it goes away by itself.
        if let Some((text, _)) = &self.dialogs.toast {
            let size = ui::text_size();
            let (ww, wh) = self.window_size();
            let (w, h) = ((ui::label_width(text) + 32.0).min(ww - 16.0), size * 1.2 + 20.0);
            let (x, y) = ((ww - w) / 2.0, wh - h - 24.0);
            out.panel.push(render::ui::UiItem::Rect { rect: [x, y, x + w, y + h], color: self.theme.tip, radius: 8.0 });
            out.panel.push(render::ui::UiItem::Text { x: x + 16.0, y: y + 10.0, size, weight: 400, color: self.theme.tip_text, text: text.clone() });
        }
        out
    }

    /// The menu titles' rectangles (window pixels), left to right.
    pub fn menu_title_rects(&self) -> Vec<[f64; 4]> {
        let top = (TITLE_H - TITLE_BUTTON) / 2.0;
        let mut x = 6.0;
        crate::main_menu::menu_titles()
            .iter()
            .map(|t| {
                let w = ui::label_width(t) + 16.0;
                let r = [x, top, x + w, top + TITLE_BUTTON];
                x += w;
                r
            })
            .collect()
    }

    /// The menu title under a window point.
    pub fn menu_title_at(&self, p: (f64, f64)) -> Option<usize> {
        self.menu_title_rects().iter().position(|r| p.0 >= r[0] && p.0 < r[2] && p.1 >= r[1] && p.1 < r[3])
    }

    /// Is a window point on the title row's empty part (where it moves the window)?
    pub fn on_title_space(&self, p: (f64, f64)) -> bool {
        p.1 >= 0.0 && p.1 < TITLE_H && self.menu_title_at(p).is_none() && self.widgets.button_at(p).is_none()
    }

    /// The title row: menu titles on the left, the document's name and save
    /// state in the middle, minimize / maximize / close on the right.
    fn title_widgets(&self, out: &mut Widgets) {
        let (w, _) = self.window_size();
        let text_y = (TITLE_H - ui::text_size() * 1.2) / 2.0;
        let rects = self.menu_title_rects();
        let open = self.menu_title_open;
        for (i, (r, t)) in rects.iter().zip(crate::main_menu::menu_titles()).enumerate() {
            out.buttons.push(Button { id: MENU_TITLE + i as u32, rect: *r, icon: None, label: Some(t.to_string()), active: open == Some(i), tip: String::new() });
        }
        // The window's buttons.
        let maximized = self.window().is_some_and(|win| win.is_maximized());
        let mut x = w - WINDOW_BUTTON_W;
        for (id, ch, tip) in [
            (CLOSE, icon(Icon::X), tr!("window-close")),
            (MAXIMIZE, icon(if maximized { Icon::Copy } else { Icon::Square }), if maximized { tr!("window-restore") } else { tr!("window-maximize") }),
            (MINIMIZE, icon(Icon::Minus), tr!("window-minimize")),
        ] {
            out.buttons.push(Button { id, rect: [x, 0.0, x + WINDOW_BUTTON_W, TITLE_H], icon: Some(ch), label: None, active: false, tip });
            x -= WINDOW_BUTTON_W;
        }
        // The name and save state, in the middle (between the menus and the buttons).
        let (state_icon, state_tip) = match self.session.state() {
            SaveState::Untouched => (Icon::Circle, tr!("save-untouched")),
            SaveState::Pending => (Icon::CircleDot, tr!("save-pending")),
            SaveState::Saved => (Icon::Check, tr!("save-saved")),
            SaveState::Failed(problem) => (Icon::TriangleAlert, tr!("save-failed", problem = crate::dialogs::problem_text(problem))),
        };
        // "DesignApp" in the middle (dim); the document's name (bright: it can
        // be clicked and renamed) with its save mark right after it, on the
        // left, a little apart from the menus.
        let app_name = tr!("window-app-name");
        let menus_end = rects.last().map_or(0.0, |r| r[2]);
        let buttons_start = x + WINDOW_BUTTON_W - 12.0;
        let app_w = ui::label_width(&app_name);
        let app_x = (w - app_w) / 2.0;
        let nx = menus_end + 58.0;
        // The name never runs into "DesignApp" (or the buttons when narrow).
        let limit = if nx + 60.0 < app_x - 16.0 { app_x - 16.0 } else { buttons_start };
        let room = (limit - nx - TITLE_BUTTON - 8.0).max(0.0);
        let name = ui::fit(self.session.name(), room, ui::text_size(), 400);
        let name_w = ui::label_width(&name);
        let name_rect = [nx - 6.0, 5.0, nx + name_w + 6.0, TITLE_H - 5.0];
        self.title_name_rect.set(name_rect);
        let mut after = nx + name_w;
        match &self.doc_rename {
            // Typing a new name: a field where the name was.
            Some(field) => {
                let fw = (ui::label_width(&field.text) + 40.0).max(180.0);
                out.fields.push(([nx - 6.0, 5.0, nx - 6.0 + fw, TITLE_H - 5.0], field.clone(), true));
                after = nx - 6.0 + fw;
            }
            None if room > 30.0 => {
                // Under the mouse: a soft box, the way clickable text looks here.
                if self.on_title_name(self.mouse) && !self.main_menu_open() {
                    out.rects.push((name_rect, self.theme.hover));
                }
                out.labels.push(Label { x: nx, y: text_y, text: name, dim: false });
            }
            None => {}
        }
        let sx = after + 6.0;
        let st = (TITLE_H - TITLE_BUTTON) / 2.0;
        out.buttons.push(Button { id: SAVE, rect: [sx, st, sx + TITLE_BUTTON, st + TITLE_BUTTON], icon: Some(icon(state_icon)), label: None, active: false, tip: state_tip });
        let mut end = sx + TITLE_BUTTON;
        // Editing a master (Step 21b): "› A-Master" after the name.
        let doc = &self.session.doc;
        if let Some(m) = doc.editing.as_ref().and_then(|e| doc.master(e.master)) {
            let arrow = "\u{203A}".to_string();
            let mx = end + 8.0;
            let master_room = (limit - mx - 16.0).max(0.0);
            let name = ui::fit(&m.name, master_room, ui::text_size(), 400);
            if !name.is_empty() {
                out.labels.push(Label { x: mx, y: text_y, text: arrow.clone(), dim: true });
                let x = mx + ui::label_width(&arrow) + 6.0;
                end = x + ui::label_width(&name);
                out.labels.push(Label { x, y: text_y, text: name, dim: false });
            }
        }
        if app_x > end + 12.0 && app_x + app_w < buttons_start - 12.0 {
            out.labels.push(Label { x: app_x, y: text_y, text: app_name, dim: true });
        }
        // A thin line between the title row and the toolbar.
        out.rects.push(([0.0, TITLE_H - 1.0, w, TITLE_H], self.theme.divider));
    }

    /// The window's maximize button (and a double-click on the title row).
    pub fn toggle_maximized(&mut self) {
        if let Some(w) = self.window() {
            w.set_maximized(!w.is_maximized());
        }
    }

    /// The mouse's position on the current page (points), if it is over the canvas.
    fn page_point_of_mouse(&self) -> Option<(f64, f64)> {
        let (mx, my) = self.mouse;
        let (w, h) = self.window_size();
        if my < TOOLBAR_H || my >= h || mx < self.left_width() || mx >= w - self.right_width() - self.story_width() {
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
            SAVE => self.save_or_explain(),
            MINIMIZE => {
                if let Some(w) = self.window() {
                    w.set_minimized(true);
                }
            }
            MAXIMIZE => self.toggle_maximized(),
            CLOSE => self.quit_requested = true,
            UNDO => self.undo(false),
            REDO => self.undo(true),
            HISTORY => self.toggle_history(),
            ZOOM => {
                if let Some(rect) = self.widgets.buttons.iter().find(|b| b.id == ZOOM).map(|b| b.rect) {
                    self.open_zoom_menu(rect);
                }
            }
            _ if crate::find_bar::is_find_button(id) => self.find_button(id),
            crate::story_panel::CLOSE => self.toggle_story_editor(),
            crate::masters_panel::MASTER_ADD_BUTTON => self.add_master(),
            crate::items::ITEM_ADD_BUTTON => self.add_item(),
            _ if (crate::items::PAGE_ADD..crate::items::PAGE_ADD + 10_000).contains(&id) => self.add_page_to((id - crate::items::PAGE_ADD) as usize),
            _ if (REFERENCE..REFERENCE + 9).contains(&id) => {
                let point = REF_POINTS[(id - REFERENCE) as usize];
                self.canvas.tool.reference = point;
                self.text_grows_from();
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
