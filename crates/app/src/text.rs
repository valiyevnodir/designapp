//! Typing in text frames in the new window (Step 13a-3): the same shared
//! `editor::text_edit` as the GTK app, with the window's input method
//! (half-typed letters shown underlined in place) and a blinking cursor.
//! Copying and pasting text comes with the clipboard (13e).

use crate::App;
use document::model::{Document, Id, ObjectKind};
use document::text::CaretMove;
use editor::text_edit::TextEdit;
use std::time::{Duration, Instant};
use winit::cursor::CursorIcon;
use winit::keyboard::{Key, NamedKey};

/// The cursor is shown and hidden this often while nothing happens.
pub const BLINK: Duration = Duration::from_millis(500);

/// Typing state of the window.
#[derive(Default)]
pub struct Typing {
    pub edit: Option<TextEdit>,
    /// Half-typed letters from the input method, and its cursor in them.
    pub preedit: Option<(String, Option<(usize, usize)>)>,
    /// A drag inside the frame being edited selects text.
    pub dragging: bool,
    /// The blinking cursor: shown now, and when it changes next.
    pub caret_on: bool,
    pub blink_at: Option<Instant>,
    /// The tab ruler over the frame (Step 19a).
    pub tab_ruler: crate::tab_ruler::TabRuler,
}

impl App {
    pub fn is_editing_text(&self) -> bool {
        self.typing.edit.is_some()
    }

    /// The cursor shows again and the blinking starts over (after any action).
    pub fn wake_caret(&mut self) {
        self.typing.caret_on = true;
        self.typing.blink_at = Some(Instant::now() + BLINK);
    }

    /// Start typing in a text frame (the cursor at `index`, or all selected).
    pub fn begin_text_edit(&mut self, id: Id, index: usize, select_all: bool) {
        // Locked text is not typed in on the page (Step 17a).
        if editor::layers::is_locked(&self.session.doc, id) {
            return;
        }
        let Some(edit) = TextEdit::new(&self.session.doc, id, index, select_all) else { return };
        self.typing.edit = Some(edit);
        self.canvas.tool.clear();
        self.canvas.tool.selection.ids = vec![self.typing.edit.as_ref().map_or(id, |e| e.shown)];
        if let Some(w) = self.window() {
            #[allow(deprecated)] // the simple form of `request_ime_update`
            w.set_ime_allowed(true);
            w.set_cursor(CursorIcon::Text.into());
        }
        self.wake_caret();
        self.update_overlay();
    }

    /// Stop typing (Esc, a click elsewhere, another tool). A frame left
    /// without text is removed.
    pub fn finish_text_edit(&mut self) {
        let Some(edit) = self.typing.edit.take() else { return };
        self.typing.preedit = None;
        self.typing.blink_at = None;
        self.story.focused = false;
        if let Some(w) = self.window() {
            #[allow(deprecated)]
            w.set_ime_allowed(false);
            w.set_cursor(CursorIcon::Default.into());
        }
        let session = &mut self.session;
        if edit.finish(&mut session.doc, &mut session.history) {
            self.canvas.tool.clear();
            self.changed();
        }
        self.update_overlay();
    }

    /// Run a change on the text being edited; save and redraw if it changed.
    /// Backspace: the selection (or the letter before the cursor) goes.
    pub fn text_backspace(&mut self) {
        self.text_change(|e, d, h| e.backspace(d, h, false));
    }

    fn text_change(&mut self, f: impl FnOnce(&mut TextEdit, &mut Document, &mut document::history::History) -> bool) {
        let Some(edit) = self.typing.edit.as_mut() else { return };
        let session = &mut self.session;
        if f(edit, &mut session.doc, &mut session.history) {
            self.changed();
        }
        self.show_caret();
    }

    /// The cursor went somewhere: its frame and page become the current
    /// ones, and it is scrolled into view (here and in the story editor).
    pub fn show_caret(&mut self) {
        if let Some(shown) = self.typing.edit.as_ref().map(|e| e.shown) {
            self.canvas.tool.selection.ids = vec![shown];
            if let Some((page, r)) = self.caret_box() {
                self.viewport.set_page(&self.session.doc, page);
                let doc = &self.session.doc;
                if let Some(v) = self.viewport.view(doc) {
                    let ruler = if self.settings.show_rulers { render::RULER_PX } else { 0.0 };
                    // How far to move so that a..b lies between min and max.
                    let need = |a: f64, b: f64, min: f64, max: f64| if a < min { min - a } else if b > max { (max - b).max(min - a) } else { 0.0 };
                    let dx = need(v.left + r[0] * v.scale, v.left + r[2] * v.scale, ruler + 12.0, self.viewport.width - 12.0);
                    let dy = need(v.top + r[1] * v.scale, v.top + r[3] * v.scale, ruler + 24.0, self.viewport.height - 24.0);
                    if (dx, dy) != (0.0, 0.0) {
                        self.viewport.scroll_by(doc, dx, dy);
                    }
                }
            }
        }
        self.story_show_caret();
        self.wake_caret();
        self.update_overlay();
    }

    /// Where the cursor is: the page, and a box round it there (points).
    fn caret_box(&self) -> Option<(usize, [f64; 4])> {
        let doc = &self.session.doc;
        let edit = self.typing.edit.as_ref()?;
        let object = doc.find_object(edit.shown)?;
        let ObjectKind::Text(t) = &object.kind else { return None };
        let page = document::pages::page_of_object(doc, edit.shown)?;
        let (x, top, bottom) = document::text::layout_for(doc, edit.shown, t).caret_line(edit.caret)?;
        let (x, y) = (t.x.to_pt() + x as f64, t.y.to_pt());
        let mut ends = [(x, y + top as f64), (x, y + bottom as f64)];
        if let Some([a, b, c, d, e, f]) = document::turn::matrix_pt(&object.kind).map(|m| m.as_coeffs()) {
            ends = ends.map(|(x, y)| (a * x + c * y + e, b * x + d * y + f));
        }
        let [p, q] = ends;
        Some((page, [p.0.min(q.0), p.1.min(q.1), p.0.max(q.0), p.1.max(q.1)]))
    }

    /// The pages in view (at most 60).
    pub fn pages_in_view(&self) -> Vec<usize> {
        let doc = &self.session.doc;
        let Some(v) = self.viewport.canvas_view(doc) else { return Vec::new() };
        let (w, h) = (self.viewport.width, self.viewport.height);
        let seen = |(i, (x, y)): (usize, (document::units::Length, document::units::Length))| {
            let p = &doc.pages[i];
            let (x0, y0) = (v.left + x.to_pt() * v.scale, v.top + y.to_pt() * v.scale);
            let (x1, y1) = (x0 + p.width.to_pt() * v.scale, y0 + p.height.to_pt() * v.scale);
            (x0 < w && x1 > 0.0 && y0 < h && y1 > 0.0).then_some(i)
        };
        document::pages::canvas_positions(doc).into_iter().enumerate().filter_map(seen).take(60).collect()
    }

    /// Text > Insert: the text after the cursor starts in the next column,
    /// frame or page.
    pub fn start_next(&mut self, starts: document::flow::StartsIn) {
        self.text_change(|e, d, h| e.start_next(d, h, starts));
    }

    fn text_move(&mut self, how: CaretMove, extend: bool) {
        if !self.story_move(how, extend) {
            if let Some(edit) = self.typing.edit.as_mut() {
                edit.move_caret(&self.session.doc, how, extend);
            }
        }
        self.show_caret();
    }

    /// Typed text (from a key or the input method).
    pub fn type_text(&mut self, text: &str) {
        let text: String = text.chars().filter(|c| !c.is_control()).collect();
        if !text.is_empty() {
            self.text_change(|e, doc, h| e.insert(doc, h, &text));
        }
    }

    /// A special character (page number, page count) at the cursor: typed
    /// like a letter, its own undo step.
    pub fn insert_char(&mut self, c: char) {
        if let Some(edit) = self.typing.edit.as_mut() {
            edit.break_burst();
        }
        let text = c.to_string();
        self.text_change(|e, doc, h| e.insert(doc, h, &text));
        if let Some(edit) = self.typing.edit.as_mut() {
            edit.break_burst();
        }
    }

    /// The input method's half-typed letters changed (empty: none).
    pub fn set_preedit(&mut self, text: String, cursor: Option<(usize, usize)>) {
        self.typing.preedit = (!text.is_empty()).then_some((text, cursor));
        self.wake_caret();
        self.update_overlay();
    }

    /// Is a page point inside (or near) the frame being edited?
    pub fn in_edited_text(&self, at: (f64, f64), tolerance: f64) -> bool {
        self.typing.edit.as_ref().is_some_and(|e| e.frame_at(&self.session.doc, self.viewport.page, at, tolerance).is_some())
    }

    /// A press in the frame being edited: 1 click places the cursor (Shift:
    /// extends), 2 the word, 3 the paragraph, 4 all the text.
    pub fn text_click(&mut self, at: (f64, f64), count: u32, extend: bool) {
        let page = self.viewport.page;
        self.story.focused = false;
        if let Some(edit) = self.typing.edit.as_mut() {
            let doc = &self.session.doc;
            match count {
                1 => edit.click(doc, page, at, extend),
                2 => edit.select_around(doc, page, at, false),
                3 => edit.select_around(doc, page, at, true),
                _ => edit.select_all(doc),
            }
        }
        self.typing.dragging = true;
        self.follow_shown_frame();
        self.story_show_caret();
        self.wake_caret();
        self.update_overlay();
    }

    /// Dragging in the frame being edited extends the selection.
    pub fn text_drag(&mut self, at: (f64, f64)) {
        if let Some(edit) = self.typing.edit.as_mut() {
            edit.click(&self.session.doc, self.viewport.page, at, true);
        }
        self.follow_shown_frame();
        self.story_show_caret();
        self.wake_caret();
        self.update_overlay();
    }

    /// The frame the cursor is in now is the selected one, its page the
    /// current one (nothing scrolls).
    fn follow_shown_frame(&mut self) {
        let Some(shown) = self.typing.edit.as_ref().map(|e| e.shown) else { return };
        self.canvas.tool.selection.ids = vec![shown];
        if let Some(page) = document::pages::page_of_object(&self.session.doc, shown) {
            self.viewport.set_page(&self.session.doc, page);
        }
    }

    /// A double-click (or the click after one that went into a group) on a
    /// text frame that is already selected: start typing there.
    pub fn text_double_click(&mut self, at: (f64, f64), tolerance: f64) -> bool {
        let found = editor::text_edit::text_frame_at(&self.session.doc, self.viewport.page, at, tolerance);
        let Some(id) = found else { return false };
        if self.canvas.tool.selection.ids != [id] {
            return false;
        }
        self.begin_text_edit(id, 0, false);
        if let Some(edit) = self.typing.edit.as_mut() {
            edit.click(&self.session.doc, self.viewport.page, at, false);
        }
        self.follow_shown_frame();
        self.story_show_caret();
        self.update_overlay();
        true
    }

    /// Enter with one text frame selected: start typing, all text selected.
    pub fn edit_selected_text(&mut self) -> bool {
        let id = match self.canvas.tool.selection.ids.as_slice() {
            [id] if matches!(self.session.doc.find_object(*id).map(|o| &o.kind), Some(ObjectKind::Text(_))) => *id,
            _ => return false,
        };
        self.begin_text_edit(id, 0, true);
        true
    }

    /// Keys while typing. Returns false for keys it leaves alone (letters
    /// come as typed text).
    pub fn text_key(&mut self, key: Key<&str>, letter: Option<char>) -> bool {
        use editor::text_style::{change_chars, toggle_bold, toggle_italic, CharChange};
        let (ctrl, shift, alt) = (self.canvas.ctrl, self.canvas.shift, self.canvas.alt);
        if alt {
            return false;
        }
        if ctrl {
            let size = |up: bool| CharChange::SizeBy(document::units::Length::from_pt(if up { 1.0 } else { -1.0 }));
            let style = match letter {
                Some('b') => Some(None),
                Some('i') => Some(None),
                Some('>' | '.') if shift => Some(Some(size(true))),
                Some('<' | ',') if shift => Some(Some(size(false))),
                _ => None,
            };
            if let Some(change) = style {
                let ids = self.canvas.tool.selection.ids.clone();
                let session = &mut self.session;
                let edit = self.typing.edit.as_mut();
                let (doc, history) = (&mut session.doc, &mut session.history);
                let done = match (letter, change) {
                    (Some('b'), _) => toggle_bold(doc, history, &ids, edit),
                    (Some('i'), _) => toggle_italic(doc, history, &ids, edit),
                    (_, Some(c)) => change_chars(doc, history, &ids, edit, &c),
                    _ => false,
                };
                if let Some(e) = self.typing.edit.as_mut() {
                    e.break_burst();
                }
                if done {
                    self.changed();
                }
                self.wake_caret();
                self.update_overlay();
                return true;
            }
            match (letter, key) {
                (Some('a'), _) => {
                    if let Some(e) = self.typing.edit.as_mut() {
                        e.select_all(&self.session.doc);
                    }
                    self.update_overlay();
                }
                (Some('z'), _) => self.undo(shift),
                (Some('e'), _) if !shift => self.toggle_story_editor(),
                (Some('c'), _) if !shift => {
                    self.copy_selection();
                }
                (Some('x'), _) if !shift => self.cut_selection(),
                (Some('v'), _) if !shift => self.paste_clipboard(),
                (_, Key::Named(NamedKey::ArrowLeft)) => self.text_move(CaretMove::WordLeft, shift),
                (_, Key::Named(NamedKey::ArrowRight)) => self.text_move(CaretMove::WordRight, shift),
                (_, Key::Named(NamedKey::Home)) => self.text_move(CaretMove::TextStart, shift),
                (_, Key::Named(NamedKey::End)) => self.text_move(CaretMove::TextEnd, shift),
                // The rest starts on the next page; with Shift: in the next column (Word).
                (_, Key::Named(NamedKey::Enter)) => self.start_next(if shift { document::flow::StartsIn::Column } else { document::flow::StartsIn::Page }),
                (_, Key::Named(NamedKey::Backspace)) => self.text_change(|e, d, h| e.backspace(d, h, true)),
                (_, Key::Named(NamedKey::Delete)) => self.text_change(|e, d, h| e.delete(d, h, true)),
                _ => return false,
            }
            return true;
        }
        match key {
            Key::Named(NamedKey::Escape) => self.finish_text_edit(),
            Key::Named(NamedKey::Enter) if shift => self.text_change(|e, d, h| e.line_break(d, h)),
            Key::Named(NamedKey::Enter) => self.text_change(|e, d, h| e.new_paragraph(d, h)),
            // Tab: a tab character (jumps to the next tab stop).
            Key::Named(NamedKey::Tab) if !shift => self.text_change(|e, d, h| e.insert(d, h, "\t")),
            Key::Named(NamedKey::Tab) => {}
            Key::Named(NamedKey::Backspace) => self.text_change(|e, d, h| e.backspace(d, h, false)),
            Key::Named(NamedKey::Delete) => self.text_change(|e, d, h| e.delete(d, h, false)),
            Key::Named(NamedKey::ArrowLeft) => self.text_move(CaretMove::Left, shift),
            Key::Named(NamedKey::ArrowRight) => self.text_move(CaretMove::Right, shift),
            Key::Named(NamedKey::ArrowUp) => self.text_move(CaretMove::Up, shift),
            Key::Named(NamedKey::ArrowDown) => self.text_move(CaretMove::Down, shift),
            Key::Named(NamedKey::Home) => self.text_move(CaretMove::LineStart, shift),
            Key::Named(NamedKey::End) => self.text_move(CaretMove::LineEnd, shift),
            _ => return false,
        }
        true
    }

    /// The blinking cursor's timer; returns when it changes next.
    pub fn blink(&mut self) -> Option<Instant> {
        let at = self.typing.blink_at?;
        if self.typing.edit.is_none() {
            self.typing.blink_at = None;
            return None;
        }
        if at <= Instant::now() {
            self.typing.caret_on = !self.typing.caret_on;
            self.typing.blink_at = Some(at + BLINK);
            self.update_overlay();
        }
        self.typing.blink_at
    }

    /// The document as shown while the input method has half-typed letters:
    /// a copy with them put in at the cursor (None without any).
    pub fn preedit_document(&self) -> Option<Document> {
        let (text, _) = self.typing.preedit.as_ref()?;
        let edit = self.typing.edit.as_ref()?;
        let mut doc = self.session.doc.clone();
        let style = edit.typing_style(&self.session.doc);
        let at = edit.selection().start;
        if let Some(ObjectKind::Text(t)) = doc.find_object_mut(edit.id).map(|o| &mut o.kind) {
            t.story = t.story.replace(at..at, text, &style);
        }
        document::layout::relayout(&mut doc);
        Some(doc)
    }

    /// The cursor, selection and underlines to show while typing (page points).
    pub fn typing_overlay(&self, overlay: &mut render::Overlay) {
        let Some(edit) = self.typing.edit.as_ref() else { return };
        overlay.handles.clear();
        overlay.hover = None;
        overlay.turned_hover = None;
        let caret_on = self.typing.caret_on;
        if let (Some((text, cursor)), Some(doc)) = (&self.typing.preedit, self.preedit_document()) {
            // Half-typed letters: underlined; the cursor inside them.
            let start = edit.selection().start;
            let whole = start..start + text.len();
            let caret = cursor.map(|(c, _)| document::text::Caret::at(start + c)).filter(|_| caret_on);
            for id in document::flow::frames_showing(&doc, edit.id, start) {
                let Some(object) = doc.find_object(id) else { continue };
                let ObjectKind::Text(t) = &object.kind else { continue };
                let Some(page) = document::pages::page_of_object(&doc, id) else { continue };
                let layout = document::text::layout_for(&doc, id, t);
                let (fx, fy) = (t.x.to_pt(), t.y.to_pt());
                let lines = layout.selection_rects(whole.clone());
                overlay.text.push(render::TextMarks {
                    offset: self.offset_of(&doc, page),
                    turn: document::turn::matrix_pt(&object.kind),
                    underlines: lines.into_iter().map(|(l, _, r, b)| (fx + l as f64, fx + r as f64, fy + b as f64 - 1.0)).collect(),
                    caret: caret.and_then(|c| layout.caret_line(c)).map(|(x, top, bottom)| (fx + x as f64, fy + top as f64, fy + bottom as f64)),
                    ..Default::default()
                });
            }
            return;
        }
        let doc = &self.session.doc;
        let mut pages = self.pages_in_view();
        if !pages.contains(&self.viewport.page) && self.viewport.page < doc.pages.len() {
            pages.push(self.viewport.page);
        }
        // The heights of a page the window shows (and as much again above and
        // below).
        let place = self.viewport.view(doc);
        let height = self.viewport.height;
        let seen = |page: usize| match place {
            Some(v) => {
                let y = |window: f64| (window - v.top) / v.scale - self.offset_of(doc, page).1;
                (y(-height), y(2.0 * height))
            }
            None => (f64::NEG_INFINITY, f64::INFINITY),
        };
        for view in edit.view_between(doc, &pages, &seen) {
            let offset = self.offset_of(doc, view.page);
            overlay.text.push(render::TextMarks {
                offset,
                turn: view.turn,
                caret: view.caret.filter(|_| caret_on),
                selection: view.selection.iter().map(|&(l, t, r, b)| [l, t, r, b]).collect(),
                underlines: Vec::new(),
            });
            // The input method's word list opens next to the cursor.
            if self.story.focused {
                continue;
            }
            if let (Some((x, top, bottom)), Some(v), Some(w)) = (view.caret, self.viewport.view(doc), self.window()) {
                let (ox, oy) = self.canvas_origin();
                let (wx, wy) = (ox + v.left + (offset.0 + x) * v.scale, oy + v.top + (offset.1 + top) * v.scale);
                #[allow(deprecated)]
                w.set_ime_cursor_area(
                    winit::dpi::LogicalPosition::new(wx, wy).into(),
                    winit::dpi::LogicalSize::new(1.0, (bottom - top) * v.scale).into(),
                );
            }
        }
    }

    /// Where a page lies, from the current page (points).
    pub fn offset_of(&self, doc: &Document, page: usize) -> (f64, f64) {
        // (`offset_between` takes a point of the first page onto the second.)
        let (dx, dy) = document::pages::offset_between(doc, page, self.viewport.page.min(doc.pages.len().saturating_sub(1)));
        (dx.to_pt(), dy.to_pt())
    }
}
