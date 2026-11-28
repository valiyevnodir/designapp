//! A one-line text field (Step 13b-2; first used for typing a guide's
//! position, later in the panels): the text, the cursor and the selected
//! part. The window turns its keys into `FieldKey`s and typed text into
//! `insert`; the field knows nothing about winit.

use crate::{label_width, small_label_width, small_text_size, Theme, text_size};
use render::ui::UiItem;
use std::time::{Duration, Instant};

/// Two clicks this close in time = a double-click (selects all).
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// Keys a text field understands (Shift extends the selection, Ctrl moves
/// by words; the window passes both along).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKey {
    Left,
    Right,
    Home,
    End,
    Backspace,
    Delete,
    SelectAll,
}

/// The text and what is selected: `anchor`..`caret` (byte positions on
/// character boundaries; equal = just the cursor).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TextField {
    pub text: String,
    pub caret: usize,
    pub anchor: usize,
    /// The last click (or when the field opened, which a click does): a
    /// click soon after it is a double-click.
    last_click: Option<Instant>,
    /// Drawn at the small size (panel fields).
    pub small: bool,
}

impl TextField {
    /// A field showing `text`, all of it selected (ready to type over).
    pub fn new(text: impl Into<String>) -> TextField {
        let text = text.into();
        TextField { caret: text.len(), anchor: 0, text, last_click: Some(Instant::now()), small: false }
    }

    /// A field drawn at the small size (the panels).
    pub fn small(text: impl Into<String>) -> TextField {
        TextField { small: true, ..TextField::new(text) }
    }

    fn px(&self) -> f64 {
        if self.small { small_text_size() } else { text_size() }
    }

    fn width(&self, s: &str) -> f64 {
        if self.small { small_label_width(s) } else { label_width(s) }
    }

    /// The selected part (start, end).
    pub fn selection(&self) -> (usize, usize) {
        (self.anchor.min(self.caret), self.anchor.max(self.caret))
    }

    /// Typed text replaces the selection.
    pub fn insert(&mut self, s: &str) {
        let s: String = s.chars().filter(|c| !c.is_control()).collect();
        let (a, b) = self.selection();
        self.text.replace_range(a..b, &s);
        self.caret = a + s.len();
        self.anchor = self.caret;
    }

    fn prev(&self, i: usize) -> usize {
        self.text[..i].char_indices().next_back().map_or(0, |(j, _)| j)
    }

    fn next(&self, i: usize) -> usize {
        self.text[i..].chars().next().map_or(i, |c| i + c.len_utf8())
    }

    /// Where a word move from `i` lands (over spaces, then over a word).
    fn word(&self, mut i: usize, forward: bool) -> usize {
        let at = |i: usize, f: &Self| if forward { f.text[i..].chars().next() } else { f.text[..i].chars().next_back() };
        while at(i, self).is_some_and(char::is_whitespace) {
            i = if forward { self.next(i) } else { self.prev(i) };
        }
        while at(i, self).is_some_and(|c| !c.is_whitespace()) {
            i = if forward { self.next(i) } else { self.prev(i) };
        }
        i
    }

    pub fn key(&mut self, key: FieldKey, shift: bool, ctrl: bool) {
        let (a, b) = self.selection();
        let target = match key {
            FieldKey::Left if a != b && !shift => a,
            FieldKey::Right if a != b && !shift => b,
            FieldKey::Left if ctrl => self.word(self.caret, false),
            FieldKey::Right if ctrl => self.word(self.caret, true),
            FieldKey::Left => self.prev(self.caret),
            FieldKey::Right => self.next(self.caret),
            FieldKey::Home => 0,
            FieldKey::End => self.text.len(),
            FieldKey::SelectAll => {
                self.anchor = 0;
                self.caret = self.text.len();
                return;
            }
            FieldKey::Backspace | FieldKey::Delete => {
                if a == b {
                    let forward = key == FieldKey::Delete;
                    let other = match (forward, ctrl) {
                        (false, false) => self.prev(a),
                        (true, false) => self.next(a),
                        (false, true) => self.word(a, false),
                        (true, true) => self.word(a, true),
                    };
                    self.anchor = other;
                }
                self.insert("");
                return;
            }
        };
        self.caret = target;
        if !shift {
            self.anchor = target;
        }
    }

    /// A click at `x` pixels from the text's start: the cursor goes to the
    /// nearest character boundary (Shift extends the selection).
    /// A double-click selects all of the text.
    pub fn click(&mut self, x: f64, extend: bool) {
        let now = Instant::now();
        let double = self.last_click.is_some_and(|t| now.duration_since(t) < DOUBLE_CLICK);
        self.last_click = Some(now);
        if double && !extend {
            self.anchor = 0;
            self.caret = self.text.len();
            return;
        }
        let mut best = (0, f64::INFINITY);
        for i in self.text.char_indices().map(|(i, _)| i).chain([self.text.len()]) {
            let d = (self.width(&self.text[..i]) - x).abs();
            if d < best.1 {
                best = (i, d);
            }
        }
        self.caret = best.0;
        if !extend {
            self.anchor = best.0;
        }
    }

    /// The pieces to draw the field in `rect` (window pixels); `focused`
    /// shows the cursor and the selection.
    pub fn draw(&self, rect: [f64; 4], focused: bool, theme: &Theme) -> Vec<UiItem> {
        let border = if focused { theme.active } else { theme.divider };
        let mut out = vec![
            UiItem::Rect { rect, color: border, radius: 4.0 },
            UiItem::Rect { rect: [rect[0] + 1.0, rect[1] + 1.0, rect[2] - 1.0, rect[3] - 1.0], color: theme.field, radius: 3.0 },
        ];
        let x0 = rect[0] + PAD;
        let y = rect[1] + ((rect[3] - rect[1]) - self.px() * 1.2) / 2.0;
        if focused {
            let (a, b) = self.selection();
            if a != b {
                let (l, r) = (self.width(&self.text[..a]), self.width(&self.text[..b]));
                out.push(UiItem::Rect { rect: [x0 + l, y, x0 + r, y + self.px() * 1.2], color: theme.selection, radius: 0.0 });
            }
        }
        out.push(UiItem::Text { x: x0, y, size: self.px(), weight: 400, color: theme.text, text: self.text.clone() });
        if focused && self.anchor == self.caret {
            let cx = (x0 + self.width(&self.text[..self.caret])).round();
            out.push(UiItem::Rect { rect: [cx, y, cx + 1.0, y + self.px() * 1.2], color: theme.text, radius: 0.0 });
        }
        out
    }
}

/// Space between a field's edge and its text (window pixels).
pub const PAD: f64 = 6.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_moving_and_deleting() {
        let mut f = TextField::new("12.5");
        assert_eq!(f.selection(), (0, 4), "all selected at first");
        f.insert("20");
        assert_eq!((f.text.as_str(), f.caret), ("20", 2));
        f.insert("+5");
        f.key(FieldKey::Left, false, false);
        f.key(FieldKey::Left, false, false);
        f.key(FieldKey::Backspace, false, false);
        assert_eq!(f.text, "2+5");
        f.key(FieldKey::Home, false, false);
        f.key(FieldKey::End, true, false);
        assert_eq!(f.selection(), (0, 3));
        f.key(FieldKey::Delete, false, false);
        assert_eq!(f.text, "");
        // Letters of other alphabets are whole characters.
        f.insert("мм");
        f.key(FieldKey::Left, false, false);
        assert_eq!(f.caret, 2);
        f.insert("x");
        assert_eq!(f.text, "мxм");
        f.key(FieldKey::SelectAll, false, false);
        f.insert("a b");
        f.key(FieldKey::Backspace, false, true);
        assert_eq!(f.text, "a ");
        f.last_click = None;
        f.click(0.0, false);
        assert_eq!(f.caret, 0);
        // A second click right away selects everything.
        f.click(0.0, false);
        assert_eq!(f.selection(), (0, f.text.len()));
    }
}
