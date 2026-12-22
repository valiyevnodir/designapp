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
        self.canvas.tool.selection.ids = vec![id];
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
        self.wake_caret();
        self.update_overlay();
    }

    fn text_move(&mut self, how: CaretMove, extend: bool) {
        if let Some(edit) = self.typing.edit.as_mut() {
            edit.move_caret(&self.session.doc, how, extend);
        }
        self.wake_caret();
        self.update_overlay();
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
        self.typing.edit.as_ref().is_some_and(|e| e.contains(&self.session.doc, at, tolerance))
    }

    /// A press in the frame being edited: 1 click places the cursor (Shift:
    /// extends), 2 the word, 3 the paragraph, 4 all the text.
    pub fn text_click(&mut self, at: (f64, f64), count: u32, extend: bool) {
        if let Some(edit) = self.typing.edit.as_mut() {
            let doc = &self.session.doc;
            match count {
                1 => edit.click(doc, at, extend),
                2 => edit.select_around(doc, at, false),
                3 => edit.select_around(doc, at, true),
                _ => edit.select_all(doc),
            }
        }
        self.typing.dragging = true;
        self.wake_caret();
        self.update_overlay();
    }

    /// Dragging in the frame being edited extends the selection.
    pub fn text_drag(&mut self, at: (f64, f64)) {
        if let Some(edit) = self.typing.edit.as_mut() {
            edit.click(&self.session.doc, at, true);
        }
        self.wake_caret();
        self.update_overlay();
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
            edit.click(&self.session.doc, at, false);
        }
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
                (Some('c'), _) if !shift => {
                    self.copy_selection();
                }
                (Some('x'), _) if !shift => self.cut_selection(),
                (Some('v'), _) if !shift => self.paste_clipboard(),
                (_, Key::Named(NamedKey::ArrowLeft)) => self.text_move(CaretMove::WordLeft, shift),
                (_, Key::Named(NamedKey::ArrowRight)) => self.text_move(CaretMove::WordRight, shift),
                (_, Key::Named(NamedKey::Home)) => self.text_move(CaretMove::TextStart, shift),
                (_, Key::Named(NamedKey::End)) => self.text_move(CaretMove::TextEnd, shift),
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
        // A turned frame: the marks turn with its text.
        overlay.text_turn = self.session.doc.find_object(edit.id).and_then(|o| document::turn::matrix_pt(&o.kind));
        let caret_on = self.typing.caret_on;
        if let (Some((text, cursor)), Some(doc)) = (&self.typing.preedit, self.preedit_document()) {
            // Half-typed letters: underlined; the cursor inside them.
            let Some(ObjectKind::Text(t)) = doc.find_object(edit.id).map(|o| &o.kind) else { return };
            let layout = document::text::layout_for(&doc, edit.id, t);
            let start = edit.selection().start;
            let (fx, fy) = (t.x.to_pt(), t.y.to_pt());
            for (l, _, r, b) in layout.selection_rects(start..start + text.len()) {
                overlay.text_underlines.push((fx + l as f64, fx + r as f64, fy + b as f64 - 1.0));
            }
            if let (Some((c, _)), true) = (cursor, caret_on) {
                let caret = document::text::Caret::at(start + c);
                if let Some((x, top, bottom)) = layout.caret_line(caret) {
                    overlay.text_caret = Some((fx + x as f64, fy + top as f64, fy + bottom as f64));
                }
            }
            return;
        }
        if let Some(view) = edit.view(&self.session.doc) {
            overlay.text_caret = view.caret.filter(|_| caret_on);
            overlay.text_selection = view.selection.iter().map(|&(l, t, r, b)| [l, t, r, b]).collect();
            // The input method's word list opens next to the cursor.
            if let (Some((x, top, bottom)), Some(v), Some(w)) = (view.caret, self.viewport.view(&self.session.doc), self.window()) {
                let (ox, oy) = self.canvas_origin();
                let (wx, wy) = (ox + v.left + x * v.scale, oy + v.top + top * v.scale);
                #[allow(deprecated)]
                w.set_ime_cursor_area(
                    winit::dpi::LogicalPosition::new(wx, wy).into(),
                    winit::dpi::LogicalSize::new(1.0, (bottom - top) * v.scale).into(),
                );
            }
        }
    }
}
