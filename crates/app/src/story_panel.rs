//! The story editor (Step 22): a panel beside the pages with the whole text
//! of the selected frame in one readable size, its style names at the left.
//! It works on the same cursor as typing on the page (`typing.edit`), so the
//! pages change while typing here. The text's lines are
//! `editor::story_view`; this file places, draws and passes the mouse and keys.

use crate::bars::TOOLBAR_H;
use crate::App;
use document::flow::StartsIn;
use document::model::Id;
use document::text::{Caret, CaretMove};
use editor::story_view::StoryView;
use render::ui::{Laid, UiItem};
use ui::{icon, tr, Button, Icon, Label, Widgets};
use winit::cursor::CursorIcon;

/// The panel's close button.
pub const CLOSE: u32 = 1650;

const HEADER_H: f64 = 36.0;
/// The style names' column, and the space round the text.
const NAMES_W: f64 = 84.0;
const PAD: f64 = 16.0;
const MIN_WIDTH: f64 = 260.0;
const MAX_WIDTH: f64 = 900.0;
/// The canvas keeps at least this.
const CANVAS_LEFT: f64 = 240.0;
const EDGE_PX: f64 = 4.0;

#[derive(Default)]
pub struct StoryPanel {
    pub open: bool,
    /// The keys work on the lines shown here (else on the page's).
    pub focused: bool,
    /// A drag selects text; or moves the panel's edge (from where, the width then).
    pub dragging: bool,
    resizing: Option<(f64, f64)>,
    scroll: f64,
    goal_x: Option<f32>,
    /// The cursor is scrolled into view with the next picture.
    follow: bool,
    /// The text shown: its first frame; and the frame last chosen.
    story: Option<Id>,
    frame: Option<Id>,
    view: StoryView,
    /// What the last picture showed (window pixels).
    items: Vec<UiItem>,
}

fn inside(r: [f64; 4], p: (f64, f64)) -> bool {
    p.0 >= r[0] && p.0 < r[2] && p.1 >= r[1] && p.1 < r[3]
}

fn letter_size() -> f64 {
    (ui::text_size() * 1.15).max(15.0)
}

impl App {
    /// The panel's width (0 when closed).
    pub fn story_width(&self) -> f64 {
        if !self.story.open {
            return 0.0;
        }
        let window = self.window().map_or(1200.0, |w| w.surface_size().width as f64 / w.scale_factor());
        let room = window - self.left_width() - self.right_width() - CANVAS_LEFT;
        self.settings.story_width.clamp(MIN_WIDTH, MAX_WIDTH).min(room.max(MIN_WIDTH))
    }

    /// The whole panel (window pixels).
    pub fn story_rect(&self) -> Option<[f64; 4]> {
        let w = self.story_width();
        let (ww, wh) = self.window_size();
        let right = ww - self.right_width();
        (w > 0.0).then_some([right - w, TOOLBAR_H, right, wh])
    }

    /// Where the letters are.
    fn story_text_rect(&self) -> Option<[f64; 4]> {
        let r = self.story_rect()?;
        Some([r[0] + NAMES_W + PAD, r[1] + HEADER_H, r[2] - PAD, r[3]])
    }

    /// Text > Story editor (Ctrl+E): opens it with the keys in its text; closes it.
    pub fn toggle_story_editor(&mut self) {
        self.story.open = !self.story.open;
        self.story.focused = false;
        self.canvas_area_changed();
        if self.story.open {
            self.story_take_keys();
        }
        self.redraw();
    }

    /// The cursor goes into the panel's text.
    pub fn story_take_keys(&mut self) {
        if self.typing.edit.is_none() {
            let doc = &self.session.doc;
            let frame = match self.canvas.tool.selection.ids[..] {
                [id] if document::flow::text_frame(doc, id).is_some() => Some(id),
                _ => self.story.story.filter(|id| document::flow::text_frame(doc, *id).is_some()),
            };
            let Some(id) = frame else { return };
            // At the start of what the chosen frame shows.
            let at = document::flow::text_frame(doc, id).and_then(|t| t.flow.placed()).map_or(0, |p| p.shown.start);
            self.begin_text_edit(id, at, false);
        }
        self.story.focused = self.typing.edit.is_some();
        self.story.goal_x = None;
        self.story_show_caret();
    }

    /// The cursor is scrolled into view here with the next picture.
    pub fn story_show_caret(&mut self) {
        self.story.follow = true;
    }

    /// Brings the panel up to date, before every picture: the text of the
    /// frame typed in or selected (else the last one), its lines in view.
    pub fn story_sync(&mut self) {
        self.story.items.clear();
        let Some(area) = self.story_text_rect() else { return };
        let preedit = self.preedit_document();
        let doc = preedit.as_ref().unwrap_or(&self.session.doc);
        // Which text.
        let frame = match (&self.typing.edit, &self.canvas.tool.selection.ids[..]) {
            (Some(e), _) => Some(e.shown),
            (None, [id]) if document::flow::text_frame(doc, *id).is_some() => Some(*id),
            _ => self.story.frame,
        };
        let head = frame.filter(|f| document::flow::text_frame(doc, *f).is_some()).map(|f| document::flow::head_of(doc, f));
        let mut go_to = None;
        if self.story.story != head {
            self.story.view = StoryView::default();
            self.story.scroll = 0.0;
        }
        if self.story.frame != frame && self.typing.edit.is_none() {
            go_to = frame.and_then(|f| document::flow::text_frame(doc, f)).and_then(|t| t.flow.placed()).map(|p| p.shown.start);
        }
        (self.story.story, self.story.frame) = (head, frame);
        let Some((id, text)) = head.and_then(|id| Some((id, document::flow::text_frame(doc, id)?))) else { return };
        let story = &text.story;
        let panel = &mut self.story;
        let (view, height) = (&mut panel.view, area[3] - area[1]);
        view.update(story, area[2] - area[0], letter_size());

        // The cursor and the selection (while half-typed letters show: after them).
        let edit = self.typing.edit.as_ref();
        let mut selection = edit.map(|e| e.selection()).unwrap_or_default();
        let mut caret = edit.filter(|e| !e.has_selection()).map(|e| e.caret);
        let mut under = None;
        if let (Some((letters, cursor)), Some(e)) = (&self.typing.preedit, edit) {
            let start = e.selection().start;
            under = Some(start..start + letters.len());
            selection = 0..0;
            caret = Some(Caret::at(start + cursor.map_or(letters.len(), |c| c.0)));
        }
        let follow = std::mem::take(&mut panel.follow);
        let target = if let Some(at) = go_to { Some(Caret::at(at)) } else { edit.filter(|_| follow).map(|e| caret.unwrap_or(e.caret)) };
        if let Some(c) = target {
            // Twice: laying out what lies above may move the line.
            for _ in 0..2 {
                view.shown(doc, id, story, panel.scroll, panel.scroll + height);
                let Some((_, top, bottom)) = view.caret_line(doc, id, story, c) else { break };
                let margin = 28.0_f64.min(height / 4.0);
                if go_to.is_some() {
                    panel.scroll = top - 12.0;
                } else if top - margin < panel.scroll {
                    panel.scroll = top - margin;
                } else if bottom + margin > panel.scroll + height {
                    panel.scroll = bottom + margin - height;
                }
            }
        }
        let limit = |view: &StoryView, scroll: f64| scroll.min(view.height() + 60.0 - height).max(0.0);
        panel.scroll = limit(view, panel.scroll);
        let shown = view.shown(doc, id, story, panel.scroll, panel.scroll + height);
        panel.scroll = limit(view, panel.scroll);

        // Drawing: from the text's place to the window's.
        let (x0, y0) = (area[0], area[1] + 6.0 - panel.scroll);
        let clip = [area[0] - NAMES_W - PAD, area[1], area[2] + PAD, area[3]];
        let theme = &self.theme;
        let mut items = Vec::new();
        let mut rect = |r: [f64; 4], color| {
            let r = [r[0], r[1].max(clip[1]), r[2], r[3].min(clip[3])];
            if r[1] < r[3] {
                items.push(UiItem::Rect { rect: r, color, radius: 0.0 });
            }
        };
        if !selection.is_empty() {
            for [l, t, r, b] in view.selection_rects(doc, id, story, selection, panel.scroll, panel.scroll + height) {
                let wide = r.max(l + 4.0);
                rect([x0 + l, y0 + t, x0 + wide, y0 + b], render::ui::Rgba(0x3d, 0x8b, 0xff, 0x60));
            }
        }
        for [l, _, r, b] in under.map(|u| view.selection_rects(doc, id, story, u, panel.scroll, panel.scroll + height)).unwrap_or_default() {
            rect([x0 + l, y0 + b - 1.0, x0 + r, y0 + b], theme.text);
        }
        // Text that fits nowhere: a red line beside it.
        let last = document::flow::chain_of(doc, id).last().and_then(|f| document::flow::text_frame(doc, *f)).and_then(|t| t.flow.placed());
        if let Some(p) = last.filter(|p| p.too_long) {
            let end = p.shown.end.min(story.text.len());
            if let Some((_, top, bottom)) = view.caret_line(doc, id, story, Caret::at(end)) {
                let from = if end < story.text.len() && story.text[end..].starts_with('\n') { bottom } else { top };
                rect([x0 - 9.0, y0 + from, x0 - 6.0, y0 + view.height()], render::ui::Rgba(0xe5, 0x3e, 0x3e, 0xff));
            }
        }
        let caret_line = caret.filter(|_| self.typing.caret_on).and_then(|c| view.caret_line(doc, id, story, c));
        if let Some((x, top, bottom)) = caret_line {
            let x = (x0 + x).round();
            rect([x, y0 + top, x + if panel.focused { 2.0 } else { 1.0 }, y0 + bottom], theme.text);
        }
        let small = ui::small_text_size();
        for p in shown {
            let y = y0 + p.top;
            let line = |y: f64| y >= clip[1] && y + small * 1.3 <= clip[3];
            if let Some(starts) = p.starts {
                let text = match starts {
                    StartsIn::Column => tr!("starts-column"),
                    StartsIn::Frame => tr!("starts-frame"),
                    StartsIn::Page => tr!("starts-page"),
                };
                let at = y - 20.0;
                if line(at) {
                    let w = ui::small_label_width(&text);
                    items.push(UiItem::Text { x: x0, y: at, size: small, weight: 400, color: theme.dim, text });
                    let middle = at + small * 0.65;
                    items.push(UiItem::Rect { rect: [x0 + w + 8.0, middle, area[2], middle + 1.0], color: theme.divider, radius: 0.0 });
                }
            }
            let name = p.style.as_deref().and_then(|s| document::styles::find(&doc.text_styles, s)).map_or_else(|| tr!("style-normal"), |s| s.name.clone());
            let name_y = y + (letter_size() * 1.4 - small * 1.2) / 2.0;
            if line(name_y) {
                let text = ui::fit(&name, NAMES_W - 6.0, small, 400);
                items.push(UiItem::Text { x: clip[0] + 10.0, y: name_y, size: small, weight: 400, color: theme.dim, text });
            }
            items.push(UiItem::Laid { x: x0, y, clip, color: theme.text, layout: Laid(p.layout) });
        }
        // The input method's word list opens next to the cursor.
        if let (true, Some((x, top, bottom)), Some(w)) = (panel.focused, caret_line, self.window.as_ref()) {
            #[allow(deprecated)]
            w.set_ime_cursor_area(winit::dpi::LogicalPosition::new(x0 + x, y0 + top).into(), winit::dpi::LogicalSize::new(1.0, bottom - top).into());
        }
        self.story.items = items;
    }

    pub fn story_widgets(&self, out: &mut Widgets) {
        let Some(r) = self.story_rect() else { return };
        out.bars.push((r, false));
        let edge = if self.story.resizing.is_some() { self.theme.active } else { self.theme.divider };
        out.rects.push(([r[0], r[1], r[0] + 1.0, r[3]], edge));
        out.rects.push(([r[0], r[1] + HEADER_H - 1.0, r[2], r[1] + HEADER_H], self.theme.divider));
        let y = r[1] + (HEADER_H - ui::text_size() * 1.2) / 2.0;
        out.labels.push(Label { x: r[0] + 12.0, y, text: tr!("story-title"), dim: false });
        let b = [r[2] - 32.0, r[1] + 5.0, r[2] - 6.0, r[1] + 31.0];
        out.buttons.push(Button { id: CLOSE, rect: b, icon: Some(icon(Icon::X)), label: None, active: false, tip: tr!("story-close") });
        if self.story.story.is_none() {
            let mut y = r[1] + HEADER_H + 14.0;
            for line in crate::text_panel::wrap(&tr!("story-none"), r[2] - r[0] - 32.0) {
                out.labels.push(Label { x: r[0] + 16.0, y, text: line, dim: true });
                y += ui::text_size() * 1.5;
            }
        }
        out.panel.extend(self.story.items.iter().cloned());
    }

    // --- The mouse and keys --------------------------------------------------------

    pub fn on_story(&self, p: (f64, f64)) -> bool {
        self.story_rect().is_some_and(|r| inside([r[0] - EDGE_PX, r[1], r[2], r[3]], p))
    }

    fn on_story_edge(&self, p: (f64, f64)) -> bool {
        self.story_rect().is_some_and(|r| (p.0 - r[0]).abs() <= EDGE_PX && p.1 >= r[1])
    }

    pub fn story_holding(&self) -> bool {
        self.story.dragging || self.story.resizing.is_some()
    }

    /// The cursor place under a window point.
    fn story_place(&mut self, p: (f64, f64)) -> Option<Caret> {
        let area = self.story_text_rect()?;
        let id = self.story.story?;
        let doc = &self.session.doc;
        let story = &document::flow::text_frame(doc, id)?.story;
        let y = p.1 - area[1] - 6.0 + self.story.scroll;
        Some(self.story.view.caret_at(doc, id, story, p.0 - area[0], y.max(0.0)))
    }

    /// A press on the panel (its close button is a normal button). True: used up.
    pub fn story_press(&mut self, p: (f64, f64)) -> bool {
        if self.widgets.button_at(p) == Some(CLOSE) || !self.on_story(p) {
            return false;
        }
        if self.on_story_edge(p) {
            self.story.resizing = Some((p.0, self.story_width()));
            self.redraw();
            return true;
        }
        self.focus.area = crate::focus::Area::Canvas;
        let count = self.count_click(p);
        let Some(at) = self.story_place(p).filter(|_| self.story_text_rect().is_some_and(|r| p.1 >= r[1])) else { return true };
        let Some(id) = self.story.story else { return true };
        if self.typing.edit.is_none() {
            self.begin_text_edit(id, at.index, false);
            // (Text on a locked frame is only read here.)
            if self.typing.edit.is_none() {
                self.toast(&tr!("link-locked"));
                return true;
            }
        }
        let extend = self.canvas.shift;
        self.story.focused = true;
        self.story.dragging = true;
        self.story.goal_x = None;
        let doc = &self.session.doc;
        if let Some(e) = self.typing.edit.as_mut() {
            e.break_burst();
            let text = e.frame(doc).map(|f| f.story.text.clone()).unwrap_or_default();
            match count {
                1 => {
                    e.caret = at;
                    if !extend {
                        e.anchor = at.index;
                    }
                }
                2 | 3 => {
                    let r = if count == 2 { document::text::word_range(&text, at.index) } else { document::text::paragraph_range(&text, at.index) };
                    (e.anchor, e.caret) = (r.start, Caret::at(r.end));
                }
                _ => e.select_all(doc),
            }
            e.pending = None;
            e.find_shown(doc);
        }
        self.show_caret();
        true
    }

    pub fn story_moved(&mut self, p: (f64, f64)) {
        if let Some((x, w)) = self.story.resizing {
            self.settings.story_width = (w - (p.0 - x)).clamp(MIN_WIDTH, MAX_WIDTH);
            self.canvas_area_changed();
            return;
        }
        if self.story.dragging {
            if let (Some(at), Some(e)) = (self.story_place(p), self.typing.edit.as_mut()) {
                e.caret = at;
                e.find_shown(&self.session.doc);
            }
            self.show_caret();
            return;
        }
        let text = self.story.story.is_some() && self.story_text_rect().is_some_and(|r| p.1 >= r[1] && p.0 >= r[0] - 4.0);
        self.set_cursor(if self.on_story_edge(p) { CursorIcon::EwResize } else if text { CursorIcon::Text } else { CursorIcon::Default });
    }

    pub fn story_release(&mut self) {
        self.story.dragging = false;
        if self.story.resizing.take().is_some() {
            if let Err(e) = self.settings.save() {
                eprintln!("Could not save the settings: {e}");
            }
        }
        self.redraw();
    }

    /// The wheel (or two fingers) over the panel.
    pub fn story_scroll(&mut self, dy: f64) {
        self.story.scroll = (self.story.scroll - dy).max(0.0);
        self.redraw();
    }

    /// Arrow keys while the keys work on this panel's lines. False: they
    /// work on the page's.
    pub fn story_move(&mut self, how: CaretMove, extend: bool) -> bool {
        if !(self.story.open && self.story.focused) || matches!(how, CaretMove::TextStart | CaretMove::TextEnd) {
            return false;
        }
        let doc = &self.session.doc;
        let Some(e) = self.typing.edit.as_mut() else { return false };
        // Left and Right with a selection only drop it.
        if e.has_selection() && !extend && matches!(how, CaretMove::Left | CaretMove::Right) {
            return false;
        }
        let Some(story) = document::flow::text_frame(doc, e.id).map(|t| &t.story) else { return false };
        let (caret, goal) = self.story.view.move_caret(doc, e.id, story, e.caret, how, self.story.goal_x);
        self.story.goal_x = goal;
        e.break_burst();
        e.pending = None;
        e.caret = caret;
        if !extend {
            e.anchor = caret.index;
        }
        e.find_shown(doc);
        true
    }

    /// The right button in the panel: cut, copy, paste, insert.
    pub fn story_context_menu(&mut self) {
        if self.typing.edit.is_none() {
            self.story_press(self.mouse);
            self.story_release();
        }
        if self.is_editing_text() {
            self.context = None;
            self.pages.menu = None;
            self.main_menu = Some(ui::MainMenu::context(self.mouse, self.context_entries(), self.window_size()));
        }
        self.redraw();
    }
}
