//! Keyboard navigation (Step 13f-3): the window is split into areas (menu
//! bar, toolbar, page list, page, right panel). F6 / Shift+F6 jump between
//! areas; Tab / Shift+Tab move between the controls of an area (on the page:
//! the next / previous object, Figma's way); arrows move inside a group
//! (choice buttons, the page and layer list, along the bars); Enter or Space
//! presses; Esc goes back to the page. The focus ring shows only once the
//! keyboard is used (a mouse press hides it again), like browsers and Figma.
//! Screen readers follow the same focus (`access.rs`).

use crate::App;
use document::edit::{locate, Parent};
use document::model::Id;
use ui::Control;
use winit::keyboard::{Key, NamedKey};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Area {
    /// The page itself (keys work on the objects; no ring).
    #[default]
    Canvas,
    MenuBar,
    Toolbar,
    Pages,
    /// The story editor (when open): its text.
    Story,
    Panel,
}

const AREAS: [Area; 6] = [Area::Canvas, Area::MenuBar, Area::Toolbar, Area::Pages, Area::Story, Area::Panel];

#[derive(Debug, Clone, Copy, Default)]
pub struct Focus {
    pub area: Area,
    pub index: usize,
    /// The ring shows (the keyboard was used since the last mouse press).
    pub visible: bool,
}

/// What the focus is on, for pressing, drawing the ring and screen readers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Target {
    Button(u32, [f64; 4]),
    Page(usize, [f64; 4]),
    Layer(usize, Id, usize, [f64; 4]),
    /// A right panel control (its number in the panel's list).
    Control(usize, [f64; 4]),
    /// The story editor's text (Enter: type in it).
    Story([f64; 4]),
}

impl Target {
    pub fn rect(&self) -> [f64; 4] {
        match self {
            Target::Button(_, r) | Target::Page(_, r) | Target::Layer(_, _, _, r) | Target::Control(_, r) | Target::Story(r) => *r,
        }
    }
}

impl App {
    /// The focusable things of an area, in order.
    fn targets(&self, area: Area) -> Vec<Target> {
        match area {
            Area::Canvas => Vec::new(),
            // The title row (menus, then the save icon and the window's
            // buttons) and the toolbar below it, each left to right.
            Area::MenuBar | Area::Toolbar => {
                let in_title = |r: &[f64; 4]| r[3] <= crate::bars::TITLE_H + 1.0;
                let mut list: Vec<Target> = self
                    .widgets
                    .buttons
                    .iter()
                    .filter(|b| in_title(&b.rect) == (area == Area::MenuBar))
                    .map(|b| Target::Button(b.id, b.rect))
                    .collect();
                list.sort_by(|a, b| {
                    let (ra, rb) = (a.rect(), b.rect());
                    (ra[1].round() as i64, ra[0] as i64).cmp(&(rb[1].round() as i64, rb[0] as i64))
                });
                list
            }
            Area::Pages => {
                let mut out = Vec::new();
                for p in self.access_pages() {
                    out.push(Target::Page(p.index, p.picture));
                    for (k, (row, r)) in p.layers.iter().enumerate() {
                        out.push(Target::Layer(p.index, row.id, k, *r));
                    }
                }
                out
            }
            Area::Story => self.story_rect().map(Target::Story).into_iter().collect(),
            Area::Panel => self
                .right_controls()
                .controls
                .iter()
                .enumerate()
                .filter(|(_, c)| !matches!(c, Control::Heading { .. } | Control::Note { .. }))
                .map(|(k, c)| Target::Control(k, c.rect()))
                .collect(),
        }
    }

    /// What the keyboard focus is on now (None on the page).
    pub fn focus_target(&self) -> Option<Target> {
        let list = self.targets(self.focus.area);
        list.get(self.focus.index.min(list.len().saturating_sub(1))).copied()
    }

    /// A mouse press: the ring hides; a press on the page gives it the keys.
    pub fn focus_mouse(&mut self, on_canvas: bool) {
        self.focus.visible = false;
        if on_canvas {
            self.focus.area = Area::Canvas;
        }
    }

    /// The panel field being typed in keeps the focus (Tab inside the panel
    /// moves typing to the next field).
    pub fn focus_follow_typing(&mut self) {
        let Some((id, _)) = &self.right.state.editing else { return };
        let id = *id;
        let list = self.targets(Area::Panel);
        let controls = self.right_controls().controls;
        if let Some(i) = list.iter().position(|t| matches!(t, Target::Control(k, _) if matches!(controls.get(*k), Some(Control::Field { id: f, .. }) if *f == id))) {
            self.focus = Focus { area: Area::Panel, index: i, visible: self.focus.visible };
        }
    }

    /// Keys for moving the focus. True if the key was used.
    pub fn focus_key(&mut self, key: &Key<&str>) -> bool {
        let shift = self.canvas.shift;
        match key {
            Key::Named(NamedKey::F6) => {
                // The next (previous) area that has something to focus.
                let mut i = AREAS.iter().position(|a| *a == self.focus.area).unwrap_or(0);
                for _ in 0..AREAS.len() {
                    i = if shift { (i + AREAS.len() - 1) % AREAS.len() } else { (i + 1) % AREAS.len() };
                    if AREAS[i] == Area::Canvas || !self.targets(AREAS[i]).is_empty() {
                        break;
                    }
                }
                self.focus = Focus { area: AREAS[i], index: 0, visible: true };
                self.focus_shown();
                true
            }
            Key::Named(NamedKey::Tab) if self.focus.area == Area::Canvas => {
                if self.is_editing_text() {
                    return false;
                }
                self.select_next_object(shift);
                self.focus.visible = true;
                true
            }
            Key::Named(NamedKey::Tab) => {
                self.focus_step(if shift { -1 } else { 1 });
                true
            }
            _ if self.focus.area == Area::Canvas => false,
            Key::Named(NamedKey::Escape) => {
                self.focus = Focus { area: Area::Canvas, index: 0, visible: false };
                self.redraw();
                true
            }
            Key::Named(NamedKey::Enter) | Key::Character(" ") => {
                self.focus.visible = true;
                self.focus_press();
                true
            }
            Key::Named(NamedKey::ArrowDown | NamedKey::ArrowRight | NamedKey::ArrowUp | NamedKey::ArrowLeft) => {
                let forward = matches!(key, Key::Named(NamedKey::ArrowDown | NamedKey::ArrowRight));
                // In a choice: the next or previous option.
                if let Some(Target::Control(k, _)) = self.focus_target() {
                    let controls = self.right_controls().controls;
                    if let Some(Control::Choice { rect, options, selected, .. }) = controls.get(k) {
                        let n = options.len();
                        if n > 0 {
                            let now = selected.unwrap_or(0);
                            let next = if forward { (now + 1).min(n - 1) } else { now.saturating_sub(1) };
                            let seg = ui::choice_segments(*rect, options)[next];
                            let p = ((seg[0] + seg[2]) / 2.0, (seg[1] + seg[3]) / 2.0);
                            self.right_press(p);
                            self.right_release();
                        }
                        self.focus.visible = true;
                        return true;
                    }
                }
                self.focus_step(if forward { 1 } else { -1 });
                true
            }
            _ => false,
        }
    }

    /// One step along the area's list (wrapping round).
    fn focus_step(&mut self, by: i64) {
        let n = self.targets(self.focus.area).len() as i64;
        if self.focus.area == Area::Panel && self.history_step(by, self.focus.index, n as usize) {
            self.focus.visible = true;
            return;
        }
        if n > 0 {
            let i = (self.focus.index.min(n as usize - 1) as i64 + by).rem_euclid(n);
            self.focus.index = i as usize;
        }
        self.focus.visible = true;
        self.focus_shown();
    }

    /// The focused control is scrolled into view (the right panel).
    fn focus_shown(&mut self) {
        if let Some(Target::Control(_, r)) = self.focus_target().filter(|_| !self.history_open()) {
            let (_, h) = self.window_size();
            let top = crate::bars::TOOLBAR_H + 8.0;
            if r[1] < top {
                self.right.scroll = (self.right.scroll - (top - r[1])).max(0.0);
            } else if r[3] > h - 8.0 {
                self.right.scroll += r[3] - (h - 8.0);
            }
        }
        self.redraw();
    }

    /// Enter or Space: press what has the focus.
    fn focus_press(&mut self) {
        match self.focus_target() {
            Some(Target::Button(id, _)) if (crate::bars::MENU_TITLE..crate::bars::MENU_TITLE + 10).contains(&id) => {
                self.open_bar_menu((id - crate::bars::MENU_TITLE) as usize);
            }
            Some(Target::Button(id, _)) => self.button_clicked(id),
            Some(Target::Page(i, _)) => self.access_go_to_page(i),
            Some(Target::Layer(page, id, _, _)) => self.access_select_layer(page, id),
            Some(Target::Story(_)) => {
                self.focus = Focus::default();
                self.story_take_keys();
            }
            Some(Target::Control(_, r)) => {
                // Like a click in its middle: a field starts typing, a switch
                // flips, a button runs, a section folds.
                let p = ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0);
                self.right_press(p);
                self.right_release();
            }
            None => {}
        }
        self.redraw();
    }

    /// Tab on the page: the next (previous) object at the same level as the
    /// selection (on the page when nothing is selected), like Figma.
    fn select_next_object(&mut self, back: bool) {
        let doc = &self.session.doc;
        let page = self.viewport.page;
        let ids = &self.canvas.tool.selection.ids;
        let (siblings, now): (Vec<Id>, Option<usize>) = match ids.last().and_then(|id| locate(doc, *id)) {
            Some((Parent::Page(pid), i)) => (doc.pages.iter().find(|p| p.id == pid).map_or(Vec::new(), |p| p.objects.iter().map(|o| o.id).collect()), Some(i)),
            Some((Parent::Group(gid), i)) => (doc.find_object(gid).map_or(Vec::new(), |g| g.children().iter().map(|o| o.id).collect()), Some(i)),
            None => (doc.pages.get(page).map_or(Vec::new(), |p| p.objects.iter().map(|o| o.id).collect()), None),
        };
        let n = siblings.len();
        if n == 0 {
            return;
        }
        // Front to back is the order the layers list shows (last = front).
        let next = match (now, back) {
            (None, false) => n - 1,
            (None, true) => 0,
            (Some(i), false) => (i + n - 1) % n,
            (Some(i), true) => (i + 1) % n,
        };
        let scope = self.canvas.tool.selection.scope;
        self.canvas.tool.clear();
        self.canvas.tool.selection.scope = scope;
        self.canvas.tool.selection.ids = vec![siblings[next]];
        self.update_overlay();
    }

    /// The focus ring: a blue frame around what has the focus.
    pub fn focus_widgets(&self, out: &mut ui::Widgets) {
        if !self.focus.visible {
            return;
        }
        let Some(t) = self.focus_target() else { return };
        let r = t.rect();
        let (a, color) = (2.0, self.theme.active);
        let o = [r[0] - 2.0, r[1] - 2.0, r[2] + 2.0, r[3] + 2.0];
        // Over the panels (drawn with their controls).
        for rect in [[o[0], o[1], o[2], o[1] + a], [o[0], o[3] - a, o[2], o[3]], [o[0], o[1], o[0] + a, o[3]], [o[2] - a, o[1], o[2], o[3]]] {
            out.panel.push(render::ui::UiItem::Rect { rect, color, radius: 0.0 });
        }
    }
}
