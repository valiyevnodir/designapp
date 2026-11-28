//! A message box in the middle of the window (Step 13e-3): a title, a short
//! text and buttons; the window behind is dimmed and waits. The first
//! button is the main one (Enter); Esc closes without a choice.

use crate::{label_width, Theme, text_size};
use render::ui::{Rgba, UiItem};

#[derive(Debug, Clone, PartialEq)]
pub struct MessageBox {
    pub title: String,
    pub text: String,
    pub buttons: Vec<String>,
    /// The button under the mouse.
    pub hot: Option<usize>,
    window: (f64, f64),
}

const WIDTH: f64 = 440.0;
const PAD: f64 = 20.0;
const LINE_H: f64 = 19.0;
const TITLE_H: f64 = 26.0;
const BUTTON_H: f64 = 30.0;
const BUTTON_GAP: f64 = 8.0;

impl MessageBox {
    pub fn new(title: &str, text: &str, buttons: &[&str], window: (f64, f64)) -> MessageBox {
        MessageBox { title: title.into(), text: text.into(), buttons: buttons.iter().map(|b| b.to_string()).collect(), hot: None, window }
    }

    /// The window's size now (the box stays in its middle).
    pub fn set_window(&mut self, window: (f64, f64)) {
        self.window = window;
    }

    /// The text cut into lines that fit (by words; blank lines kept).
    fn lines(&self) -> Vec<String> {
        let max = WIDTH - 2.0 * PAD;
        let mut out = Vec::new();
        for para in self.text.split('\n') {
            let mut line = String::new();
            for word in para.split_whitespace() {
                let next = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
                if label_width(&next) > max && !line.is_empty() {
                    out.push(std::mem::take(&mut line));
                    line = word.to_string();
                } else {
                    line = next;
                }
            }
            out.push(line);
        }
        out
    }

    /// The box (left, top, right, bottom), in the middle of the window.
    pub fn rect(&self) -> [f64; 4] {
        let h = PAD * 2.0 + TITLE_H + 6.0 + LINE_H * self.lines().len() as f64 + 16.0 + BUTTON_H;
        let x = ((self.window.0 - WIDTH) / 2.0).max(4.0);
        let y = ((self.window.1 - h) / 2.5).max(4.0);
        [x, y, x + WIDTH, y + h]
    }

    /// The buttons, right-aligned, the main one (first) on the right.
    pub fn button_rects(&self) -> Vec<[f64; 4]> {
        let r = self.rect();
        let top = r[3] - PAD - BUTTON_H;
        let mut right = r[2] - PAD;
        let mut out = vec![[0.0; 4]; self.buttons.len()];
        for (i, b) in self.buttons.iter().enumerate() {
            let w = label_width(b) + 28.0;
            out[i] = [right - w, top, right, top + BUTTON_H];
            right -= w + BUTTON_GAP;
        }
        out
    }

    pub fn button_at(&self, p: (f64, f64)) -> Option<usize> {
        self.button_rects().iter().position(|b| p.0 >= b[0] && p.0 < b[2] && p.1 >= b[1] && p.1 < b[3])
    }

    /// The mouse moved: highlight the button under it. True if that changed.
    pub fn hover(&mut self, p: (f64, f64)) -> bool {
        let now = self.button_at(p);
        let changed = now != self.hot;
        self.hot = now;
        changed
    }

    pub fn draw(&self, theme: &Theme) -> Vec<UiItem> {
        let r = self.rect();
        let mut out = vec![
            // The window behind, dimmed.
            UiItem::Rect { rect: [0.0, 0.0, self.window.0, self.window.1], color: Rgba(0, 0, 0, 90), radius: 0.0 },
            UiItem::Rect { rect: [r[0] - 1.0, r[1] - 1.0, r[2] + 1.0, r[3] + 1.0], color: theme.divider, radius: 9.0 },
            UiItem::Rect { rect: r, color: theme.bar, radius: 8.0 },
            UiItem::Text { x: r[0] + PAD, y: r[1] + PAD, size: 15.0, weight: 600, color: theme.text, text: self.title.clone() },
        ];
        let mut y = r[1] + PAD + TITLE_H + 6.0;
        for line in self.lines() {
            out.push(UiItem::Text { x: r[0] + PAD, y, size: text_size(), weight: 400, color: theme.text, text: line });
            y += LINE_H;
        }
        for (i, (b, label)) in self.button_rects().iter().zip(&self.buttons).enumerate() {
            let main = i == 0;
            let color = match (main, self.hot == Some(i)) {
                (true, _) => theme.active,
                (false, true) => theme.pressed,
                (false, false) => theme.hover,
            };
            out.push(UiItem::Rect { rect: *b, color, radius: 5.0 });
            let ink = if main { theme.active_text } else { theme.text };
            let x = b[0] + (b[2] - b[0] - label_width(label)) / 2.0;
            out.push(UiItem::Text { x, y: b[1] + (BUTTON_H - text_size() * 1.2) / 2.0, size: text_size(), weight: if main { 600 } else { 400 }, color: ink, text: label.clone() });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_are_found_and_text_wraps() {
        let text = "A long explanation that will certainly not fit on one line of the box, so it wraps.\n\nA second paragraph.";
        let m = MessageBox::new("Title", text, &["Main", "Later"], (1200.0, 800.0));
        assert!(m.lines().len() >= 4, "{:?}", m.lines());
        let b = m.button_rects();
        assert!(b[0][0] > b[1][2], "the main button is on the right");
        assert_eq!(m.button_at((b[1][0] + 2.0, b[1][1] + 2.0)), Some(1));
        assert_eq!(m.button_at((0.0, 0.0)), None);
    }
}
