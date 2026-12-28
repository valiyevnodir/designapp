//! Find and replace (Step 19b): a small bar at the top right of the canvas
//! (Ctrl+F; Ctrl+H puts the keys in Replace). It searches every text frame of
//! the document (`editor::find`), highlights every match, and Enter goes to
//! the next one: its page is shown and its frame opened for typing with the
//! match selected. Replace changes the current match and goes on; Replace all
//! changes every match as one undo step.

use document::model::{Document, Id, ObjectKind};
use document::text::Caret;
use editor::find::{all_frames_in_order, find_all, Found, Query, Search};
use render::ui::Rgba;
use ui::tr;
use ui::{icon, Button, FieldKey, Icon, Label, TextField, Widgets};
use winit::keyboard::{Key, NamedKey};

use crate::App;

const CASE: u32 = 4100;
const WORDS: u32 = 4101;
const PATTERNS: u32 = 4102;
const PREV: u32 = 4103;
const NEXT: u32 = 4104;
const CLOSE: u32 = 4105;
const REPLACE: u32 = 4106;
const REPLACE_ALL: u32 = 4107;

const ROW: f64 = 30.0;
const PAD: f64 = 8.0;
const SMALL: f64 = 26.0;
const COUNT_W: f64 = 84.0;
const BAR_W: f64 = 460.0;

/// Matches are marked in these colours (the current one stronger).
const MARK: Rgba = Rgba(255, 196, 0, 90);
const CURRENT: Rgba = Rgba(255, 128, 0, 120);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Find,
    Replace,
}

#[derive(Default)]
pub struct FindBar {
    pub open: bool,
    pub find: TextField,
    pub with: TextField,
    /// The field with the keyboard (None: the page has it).
    pub focus: Option<Part>,
    pub match_case: bool,
    pub whole_words: bool,
    pub patterns: bool,
    /// The match shown last.
    pub current: Option<Found>,
}

/// Where the bar's parts are (window pixels).
struct Geometry {
    bar: [f64; 4],
    find: [f64; 4],
    with: [f64; 4],
    /// Toggles, previous, next, close, the count.
    small: [[f64; 4]; 6],
    count: [f64; 2],
    replace: [f64; 4],
    replace_all: [f64; 4],
    error_y: f64,
}

pub fn is_find_button(id: u32) -> bool {
    (CASE..=REPLACE_ALL).contains(&id)
}

impl FindBar {
    fn query(&self) -> Query {
        Query { text: self.find.text.clone(), match_case: self.match_case, whole_words: self.whole_words, patterns: self.patterns }
    }

    fn field(&mut self, part: Part) -> &mut TextField {
        match part {
            Part::Find => &mut self.find,
            Part::Replace => &mut self.with,
        }
    }
}

impl App {
    /// Ctrl+F (or Ctrl+H: `replace`): the bar opens with the keys in its
    /// field, all of its text selected. Text selected while typing (one
    /// line) is put in as what to find.
    pub fn open_find(&mut self, replace: bool) {
        let selected = self.typing.edit.as_ref().and_then(|e| {
            let range = e.selection();
            let text = e.frame(&self.session.doc)?.story.text.get(range)?.to_string();
            (!text.is_empty() && text.len() < 200 && !text.contains(['\n', '\u{2028}'])).then_some(text)
        });
        let bar = &mut self.find;
        if let Some(text) = selected {
            bar.find = TextField::new(text);
        }
        bar.open = true;
        let part = if replace { Part::Replace } else { Part::Find };
        bar.focus = Some(part);
        bar.field(part).key(FieldKey::SelectAll, false, false);
        self.redraw();
    }

    pub fn close_find(&mut self) {
        self.find.open = false;
        self.find.focus = None;
        self.find.current = None;
        self.redraw();
    }

    /// The field of the bar being typed in (for the clipboard keys).
    pub fn find_field(&mut self) -> Option<&mut TextField> {
        let part = self.find.focus.filter(|_| self.find.open)?;
        Some(self.find.field(part))
    }

    pub fn find_focused(&self) -> bool {
        self.find.open && self.find.focus.is_some()
    }

    fn find_geometry(&self) -> Option<Geometry> {
        if !self.find.open {
            return None;
        }
        let (ox, oy) = self.canvas_origin();
        let ruler = if self.settings.show_rulers { render::RULER_PX } else { 0.0 };
        let right = ox + self.viewport.width - 8.0;
        let w = BAR_W.min(self.viewport.width - 16.0);
        if w < 260.0 {
            return None;
        }
        let left = right - w;
        let top = oy + ruler + 8.0;
        let error = self.find_search().err().is_some();
        let bottom = top + PAD + 2.0 * ROW + if error { ROW } else { 0.0 } + PAD - 4.0;
        let rows = [top + PAD, top + PAD + ROW];
        let field_h = |y: f64| [y + 1.0, y + ROW - 5.0];
        // Row 1, from the right: close, next, previous, the count, the three switches.
        let mut x = right - PAD;
        let mut small = [[0.0; 4]; 6];
        let sy = rows[0] + (ROW - 4.0 - SMALL) / 2.0;
        for s in small.iter_mut().rev().take(3) {
            x -= SMALL;
            *s = [x, sy, x + SMALL, sy + SMALL];
        }
        x -= COUNT_W;
        let count = [x + 6.0, rows[0] + (ROW - 4.0 - ui::text_size() * 1.2) / 2.0];
        x -= 4.0;
        for s in small.iter_mut().take(3).rev() {
            x -= SMALL;
            *s = [x, sy, x + SMALL, sy + SMALL];
        }
        let field_right = x - 6.0;
        let [f0, f1] = field_h(rows[0]);
        let find = [left + PAD, f0, field_right, f1];
        // Row 2: the replacement, Replace, Replace all.
        let all_w = ui::label_width(&tr!("find-replace-all")) + 20.0;
        let one_w = ui::label_width(&tr!("find-replace")) + 20.0;
        let [r0, r1] = field_h(rows[1]);
        let replace_all = [right - PAD - all_w, r0, right - PAD, r1];
        let replace = [replace_all[0] - 4.0 - one_w, r0, replace_all[0] - 4.0, r1];
        let with = [left + PAD, r0, field_right, r1];
        Some(Geometry { bar: [left, top, right, bottom], find, with, small, count, replace, replace_all, error_y: rows[1] + ROW })
    }

    /// The prepared search (None: nothing typed; Err: a broken pattern).
    fn find_search(&self) -> Result<Option<Search>, String> {
        Search::new(&self.find.query())
    }

    fn find_matches(&self) -> Vec<Found> {
        match self.find_search() {
            Ok(Some(s)) => find_all(&self.session.doc, &s),
            _ => Vec::new(),
        }
    }

    /// A press on the bar's fields (true: used up). Elsewhere the page gets
    /// the keys again (the bar stays open); its buttons work like the toolbar's.
    pub fn find_press(&mut self, p: (f64, f64)) -> bool {
        let Some(g) = self.find_geometry() else { return false };
        let inside = |r: &[f64; 4]| p.0 >= r[0] && p.0 < r[2] && p.1 >= r[1] && p.1 < r[3];
        for (part, r) in [(Part::Find, g.find), (Part::Replace, g.with)] {
            if inside(&r) {
                let shift = self.canvas.shift;
                self.find.focus = Some(part);
                self.find.field(part).click(p.0 - r[0] - ui::FIELD_PAD, shift);
                self.redraw();
                return true;
            }
        }
        if !inside(&g.bar) {
            self.find.focus = None;
        }
        false
    }

    pub fn find_button(&mut self, id: u32) {
        match id {
            CASE => self.find.match_case = !self.find.match_case,
            WORDS => self.find.whole_words = !self.find.whole_words,
            PATTERNS => self.find.patterns = !self.find.patterns,
            PREV => self.find_go(false),
            NEXT => self.find_go(true),
            CLOSE => self.close_find(),
            REPLACE => self.replace_current(),
            REPLACE_ALL => self.replace_all(),
            _ => {}
        }
        if matches!(id, CASE | WORDS | PATTERNS) {
            self.find_again();
        }
        self.redraw();
    }

    /// Keys while a field of the bar has them.
    pub fn find_key(&mut self, key: &Key<&str>, letter: Option<char>, text: Option<&str>) {
        let (shift, ctrl) = (self.canvas.shift, self.canvas.ctrl);
        let Some(part) = self.find.focus else { return };
        match key {
            Key::Named(NamedKey::Escape) => self.close_find(),
            Key::Named(NamedKey::Enter) => match part {
                Part::Find => self.find_go(!shift),
                Part::Replace => self.replace_current(),
            },
            Key::Named(NamedKey::Tab) => {
                self.find.focus = Some(if part == Part::Find { Part::Replace } else { Part::Find });
                let field = self.find.field(self.find.focus.unwrap_or(Part::Find));
                field.key(FieldKey::SelectAll, false, false);
            }
            _ if ctrl && letter == Some('z') => self.undo(shift),
            _ => {
                let k = match key {
                    Key::Named(NamedKey::ArrowLeft) => Some(FieldKey::Left),
                    Key::Named(NamedKey::ArrowRight) => Some(FieldKey::Right),
                    Key::Named(NamedKey::Home) => Some(FieldKey::Home),
                    Key::Named(NamedKey::End) => Some(FieldKey::End),
                    Key::Named(NamedKey::Backspace) => Some(FieldKey::Backspace),
                    Key::Named(NamedKey::Delete) => Some(FieldKey::Delete),
                    _ if ctrl && letter == Some('a') => Some(FieldKey::SelectAll),
                    _ => None,
                };
                let before = self.find.find.text.clone();
                let field = self.find.field(part);
                match (k, text) {
                    (Some(k), _) => field.key(k, shift, ctrl),
                    (None, Some(t)) if !ctrl && t.chars().all(|c| !c.is_control()) => field.insert(t),
                    _ => {}
                }
                // Typing what to find: the first match from here on is shown.
                if self.find.find.text != before {
                    self.find_again();
                }
            }
        }
        self.redraw();
    }

    /// Text from the input method while a field of the bar has the keys.
    pub fn find_type(&mut self, text: &str) {
        let Some(part) = self.find.focus else { return };
        let before = self.find.find.text.clone();
        self.find.field(part).insert(text);
        if self.find.find.text != before {
            self.find_again();
        }
        self.redraw();
    }

    /// What to find (or how) changed: the first match at or after the one
    /// shown (or the cursor) is shown; none: the bar only says so.
    fn find_again(&mut self) {
        let from = self.find_from();
        self.find_step(true, from, true);
    }

    /// Where searching goes on from: the match shown, else the cursor in
    /// the frame being typed in. (frame's place in the search order, byte)
    fn find_from(&self) -> Option<(usize, usize)> {
        let order = all_frames_in_order(&self.session.doc);
        let place = |id: Id| order.iter().position(|i| *i == id);
        if let Some(c) = &self.find.current {
            return place(c.id).map(|i| (i, c.range.start));
        }
        let e = self.typing.edit.as_ref()?;
        place(e.id).map(|i| (i, e.selection().start))
    }

    /// Enter / Shift+Enter: the next (previous) match, round the document.
    fn find_go(&mut self, forward: bool) {
        let from = self.find_from();
        let inclusive = self.find.current.is_none();
        self.find_step(forward, from, inclusive);
    }

    fn find_step(&mut self, forward: bool, from: Option<(usize, usize)>, inclusive: bool) {
        let list = self.find_matches();
        let order = all_frames_in_order(&self.session.doc);
        let key = |f: &Found| (order.iter().position(|i| *i == f.id).unwrap_or(0), f.range.start);
        let next = match from {
            None => if forward { list.first() } else { list.last() },
            Some(at) if forward => list.iter().find(|f| if inclusive { key(f) >= at } else { key(f) > at }).or(list.first()),
            Some(at) => list.iter().rev().find(|f| if inclusive { key(f) <= at } else { key(f) < at }).or(list.last()),
        };
        match next.cloned() {
            Some(f) => self.show_match(&f),
            None => self.find.current = None,
        }
    }

    /// The match's page is shown and its frame opened for typing with the
    /// match selected (a locked frame is only selected).
    fn show_match(&mut self, f: &Found) {
        if self.typing.edit.as_ref().is_some_and(|e| e.id != f.id) {
            self.finish_text_edit();
        }
        if f.item != self.session.doc.place {
            self.enter_item(f.item);
        }
        self.viewport.set_page(&self.session.doc, f.page);
        if self.typing.edit.is_none() {
            if editor::layers::is_locked(&self.session.doc, f.id) {
                self.canvas.tool.clear();
                self.canvas.tool.selection.ids = vec![f.id];
            } else {
                self.begin_text_edit(f.id, f.range.start, false);
            }
        }
        if let Some(e) = self.typing.edit.as_mut() {
            e.anchor = f.range.start;
            e.caret = Caret::at(f.range.end);
            e.break_burst();
            e.find_shown(&self.session.doc);
            self.canvas.tool.selection.ids = vec![e.shown];
        }
        self.story_show_caret();
        self.find.current = Some(f.clone());
        self.scroll_to_match(f);
        self.update_overlay();
    }

    /// The match is moved into the middle of the view when it is not
    /// fully in view (or lies under the bar).
    fn scroll_to_match(&mut self, f: &Found) {
        let rects = self.match_rects(&self.session.doc, f.id, &f.range);
        let Some(b) = rects.into_iter().reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]) else { return };
        let (ox, oy) = self.canvas_origin();
        let area = [ox + 24.0, oy + 30.0, ox + self.viewport.width - 24.0, oy + self.viewport.height - 24.0];
        let under_bar = self.find_geometry().is_some_and(|g| b[2] > g.bar[0] && b[0] < g.bar[2] && b[3] > g.bar[1] && b[1] < g.bar[3]);
        if b[0] >= area[0] && b[2] <= area[2] && b[1] >= area[1] && b[3] <= area[3] && !under_bar {
            return;
        }
        // Only along the directions needed: the middle of the view there.
        let (cx, cy) = ((area[0] + area[2]) / 2.0, (area[1] + area[3]) / 2.0);
        let dx = if b[0] >= area[0] && b[2] <= area[2] { 0.0 } else { cx - (b[0] + b[2]) / 2.0 };
        let dy = if b[1] >= area[1] && b[3] <= area[3] && !under_bar { 0.0 } else { cy - (b[1] + b[3]) / 2.0 };
        self.viewport.scroll_by(&self.session.doc, dx, dy);
    }

    /// Replace: the match shown is replaced (in the style of its first
    /// letter) and the next one shown; without one shown, the next is shown first.
    fn replace_current(&mut self) {
        let Ok(Some(search)) = self.find_search() else { return };
        let list = self.find_matches();
        let Some(current) = self.find.current.clone().filter(|c| list.contains(c)) else {
            self.find_go(true);
            return;
        };
        let with = self.find.with.text.clone();
        let Some(ObjectKind::Text(t)) = self.session.doc.find_object(current.id).map(|o| &o.kind) else { return };
        let new_len = search.replacement(&t.story.text, &current.range, &with).len();
        let session = &mut self.session;
        if editor::find::replace(&mut session.doc, &mut session.history, &search, std::slice::from_ref(&current), &with) == 0 {
            return;
        }
        let end = current.range.start + new_len;
        if let Some(e) = self.typing.edit.as_mut().filter(|e| e.id == current.id) {
            e.anchor = current.range.start;
            e.caret = Caret::at(end);
            e.refresh(&self.session.doc);
        }
        self.changed();
        // Going on after the new text (never inside it).
        self.find.current = None;
        let from = all_frames_in_order(&self.session.doc).iter().position(|i| *i == current.id).map(|i| (i, end));
        self.find_step(true, from, true);
    }

    /// Replace all: every match, one undo step; a short note says how many.
    fn replace_all(&mut self) {
        let Ok(Some(search)) = self.find_search() else { return };
        let list = self.find_matches();
        let with = self.find.with.text.clone();
        self.finish_text_edit();
        let session = &mut self.session;
        let n = editor::find::replace(&mut session.doc, &mut session.history, &search, &list, &with);
        self.find.current = None;
        if n > 0 {
            self.changed();
        }
        let note = if n == 0 { tr!("find-none") } else { tr!("find-replaced", count = n) };
        self.toast(&note);
    }

    /// The window rectangles of a match: of a linked text, in the frames
    /// that show it.
    fn match_rects(&self, doc: &Document, id: Id, range: &std::ops::Range<usize>) -> Vec<[f64; 4]> {
        let mut frames = document::flow::frames_showing(doc, id, range.start);
        for f in document::flow::frames_showing(doc, id, range.end) {
            if !frames.contains(&f) {
                frames.push(f);
            }
        }
        let mut out = Vec::new();
        for f in frames {
            if let (Some(object), Some(page)) = (doc.find_object(f), document::pages::page_of_object(doc, f)) {
                self.frame_rects(doc, object, page, range, &mut out);
            }
        }
        out
    }

    /// The window rectangles of a byte range in one frame (turned frames:
    /// the box around each turned rectangle).
    fn frame_rects(&self, doc: &Document, object: &document::model::Object, page: usize, range: &std::ops::Range<usize>, out: &mut Vec<[f64; 4]>) {
        let ObjectKind::Text(t) = &object.kind else { return };
        let Some(&(px, py)) = document::pages::canvas_positions(doc).get(page) else { return };
        let Some(v) = self.viewport.canvas_view(doc) else { return };
        let v = v.shifted(px.to_pt(), py.to_pt());
        let (ox, oy) = self.canvas_origin();
        let turn = document::turn::matrix_pt(&object.kind);
        let layout = document::text::layout_for(doc, object.id, t);
        let (fx, fy) = (t.x.to_pt(), t.y.to_pt());
        for (l, top, r, b) in layout.selection_rects(range.clone()) {
            let corners = [(l, top), (r, top), (r, b), (l, b)].map(|(x, y)| {
                let (x, y) = (fx + x as f64, fy + y as f64);
                let (x, y) = match turn.map(|m| m.as_coeffs()) {
                    Some([a, b, c, d, e, f]) => (a * x + c * y + e, b * x + d * y + f),
                    None => (x, y),
                };
                (ox + v.left + x * v.scale, oy + v.top + y * v.scale)
            });
            let xs = corners.map(|c| c.0);
            let ys = corners.map(|c| c.1);
            out.push([xs.iter().copied().fold(f64::MAX, f64::min), ys.iter().copied().fold(f64::MAX, f64::min), xs.iter().copied().fold(f64::MIN, f64::max), ys.iter().copied().fold(f64::MIN, f64::max)]);
        }
    }

    /// The bar and the marks over every match in view.
    pub fn find_widgets(&self, out: &mut Widgets) {
        let Some(g) = self.find_geometry() else { return };
        let doc = &self.session.doc;
        let list = self.find_matches();
        // The marks, cut to the canvas (never over the panels or rulers).
        let (ox, oy) = self.canvas_origin();
        let ruler = if self.settings.show_rulers { render::RULER_PX } else { 0.0 };
        let clip = [ox + ruler, oy + ruler, ox + self.viewport.width, oy + self.viewport.height];
        let current = self.find.current.as_ref().filter(|c| list.contains(c));
        // (Only the frames on pages in view: a long book has many matches.)
        let mut places: std::collections::HashMap<Id, std::ops::Range<usize>> = Default::default();
        for (i, f) in list.iter().enumerate() {
            places.entry(f.id).or_insert(i..i).end = i + 1;
        }
        let mut boxes = Vec::new();
        for page in self.pages_in_view() {
            document::model::for_each_object(&doc.pages[page].objects, &mut |o| {
                let ObjectKind::Text(t) = &o.kind else { return };
                let piece = t.flow.placed();
                let head = piece.filter(|p| p.linked).map_or(o.id, |p| p.head);
                let Some(own) = places.get(&head) else { return };
                for f in list[own.clone()].iter().filter(|f| piece.is_none_or(|p| f.range.start < p.shown.end && f.range.end > p.shown.start)) {
                    let color = if Some(f) == current { CURRENT } else { MARK };
                    let mut rects = Vec::new();
                    self.frame_rects(doc, o, page, &f.range, &mut rects);
                    boxes.extend(rects.into_iter().map(|r| (r, color)));
                }
            });
        }
        for (r, color) in boxes {
            let r = [r[0].max(clip[0]), r[1].max(clip[1]), r[2].min(clip[2]), r[3].min(clip[3])];
            if r[0] < r[2] && r[1] < r[3] {
                out.rects.push((r, color));
            }
        }
        // The bar.
        out.popups.push(g.bar);
        let focus = self.find.focus;
        out.fields.push((g.find, self.find.find.clone(), focus == Some(Part::Find)));
        out.fields.push((g.with, self.find.with.clone(), focus == Some(Part::Replace)));
        // Hints in the empty fields (drawn over them).
        for (field, rect, hint) in [(&self.find.find, g.find, tr!("find-placeholder")), (&self.find.with, g.with, tr!("find-replace-placeholder"))] {
            if field.text.is_empty() {
                let y = (rect[1] + rect[3] - ui::text_size() * 1.2) / 2.0;
                out.panel.push(render::ui::UiItem::Text { x: rect[0] + ui::FIELD_PAD + 2.0, y, size: ui::text_size(), weight: 400, color: self.theme.dim, text: hint });
            }
        }
        let small = [
            (CASE, Icon::CaseSensitive, tr!("find-match-case"), self.find.match_case),
            (WORDS, Icon::WholeWord, tr!("find-whole-words"), self.find.whole_words),
            (PATTERNS, Icon::Regex, tr!("find-patterns"), self.find.patterns),
            (PREV, Icon::ChevronUp, tr!("find-previous"), false),
            (NEXT, Icon::ChevronDown, tr!("find-next"), false),
            (CLOSE, Icon::X, tr!("find-close"), false),
        ];
        for ((id, ic, tip, active), rect) in small.into_iter().zip(g.small) {
            out.buttons.push(Button { id, rect, icon: Some(icon(ic)), label: None, active, tip });
        }
        // "3 of 12", "No results", or nothing yet.
        let count = match self.find_search() {
            Ok(Some(_)) if list.is_empty() => tr!("find-none"),
            Ok(Some(_)) => match current.and_then(|c| list.iter().position(|f| f == c)) {
                Some(k) => tr!("find-count", n = k + 1, total = list.len()),
                None => tr!("find-total", total = list.len()),
            },
            _ => String::new(),
        };
        let count = ui::fit(&count, COUNT_W - 8.0, ui::text_size(), 400);
        out.labels.push(Label { x: g.count[0], y: g.count[1], text: count, dim: true });
        out.buttons.push(Button { id: REPLACE, rect: g.replace, icon: None, label: Some(tr!("find-replace")), active: false, tip: tr!("find-replace-tip") });
        out.buttons.push(Button { id: REPLACE_ALL, rect: g.replace_all, icon: None, label: Some(tr!("find-replace-all")), active: false, tip: tr!("find-replace-all-tip") });
        if let Err(e) = self.find_search() {
            let text = ui::fit(&format!("{}: {e}", tr!("find-bad-pattern")), g.bar[2] - g.bar[0] - 2.0 * PAD, ui::text_size(), 400);
            out.labels.push(Label { x: g.find[0], y: g.error_y + (ROW - 4.0 - ui::text_size() * 1.2) / 2.0, text, dim: true });
        }
    }
}
