//! A message box in the middle of the window (Step 13e-3): a title, a short
//! text and buttons; the window behind is dimmed and waits. The first
//! button is the main one (Enter); Esc closes without a choice.
//! Step 15f-1: a box can also show PAGES to choose from (a picture file's
//! pages): small pictures in a grid with their numbers, scrolled by rows.

use crate::{label_width, Theme, text_size};
use render::ui::{Rgba, Thumb, UiItem};

/// The answer for choosing page `i` of a box with pages is `PAGE_CHOICE + i`.
pub const PAGE_CHOICE: usize = 100_000;

#[derive(Debug, Clone, PartialEq)]
pub struct MessageBox {
    pub title: String,
    pub text: String,
    pub buttons: Vec<String>,
    /// The button under the mouse.
    pub hot: Option<usize>,
    window: (f64, f64),
    /// Pages to choose from (their small pictures once ready).
    pub pages: Vec<Option<Thumb>>,
    /// The page under the mouse or picked with the arrow keys.
    pub page_hot: Option<usize>,
    /// The first row of pages shown.
    pub first_row: usize,
    /// A line to measure with a ruler and a field for its length (View >
    /// Screen size…, Step 20c).
    pub measure: Option<Measure>,
}

/// A line `line` window pixels long under the text, then "`label` [field] mm".
#[derive(Debug, Clone, PartialEq)]
pub struct Measure {
    pub line: f64,
    /// The line's length in mm as believed.
    pub length: f64,
    pub field: crate::TextField,
    pub label: String,
}

const MEASURE_H: f64 = 86.0;
const MEASURE_FIELD_W: f64 = 90.0;

const PAGES_WIDTH: f64 = 600.0;
const CELL_W: f64 = 140.0;
const CELL_H: f64 = 156.0;
const PICTURE: f64 = 120.0;
const ROWS_SHOWN: usize = 3;

const WIDTH: f64 = 440.0;
const PAD: f64 = 20.0;
const LINE_H: f64 = 19.0;
const TITLE_H: f64 = 26.0;
const BUTTON_H: f64 = 30.0;
const BUTTON_GAP: f64 = 8.0;

impl MessageBox {
    pub fn new(title: &str, text: &str, buttons: &[&str], window: (f64, f64)) -> MessageBox {
        MessageBox {
            title: title.into(),
            text: text.into(),
            buttons: buttons.iter().map(|b| b.to_string()).collect(),
            hot: None,
            window,
            pages: Vec::new(),
            page_hot: None,
            first_row: 0,
            measure: None,
        }
    }

    /// A box with `count` pages to choose from.
    pub fn with_pages(title: &str, text: &str, buttons: &[&str], window: (f64, f64), count: usize) -> MessageBox {
        MessageBox { pages: vec![None; count], ..MessageBox::new(title, text, buttons, window) }
    }

    fn width(&self) -> f64 {
        let measure = self.measure.as_ref().map_or(0.0, |m| m.line + 2.0 * PAD + 8.0);
        if self.pages.is_empty() { WIDTH.max(measure) } else { PAGES_WIDTH }
    }

    /// The measuring line's ends (x0, x1, y) and the field's rectangle.
    fn measure_parts(&self) -> Option<((f64, f64, f64), [f64; 4])> {
        let m = self.measure.as_ref()?;
        let r = self.rect();
        let top = r[1] + PAD + TITLE_H + 6.0 + LINE_H * self.lines().len() as f64 + 10.0;
        let x0 = r[0] + (self.width() - m.line) / 2.0;
        let fx = r[0] + PAD + label_width(&m.label) + 10.0;
        let fy = top + 40.0;
        Some(((x0, x0 + m.line, top + 14.0), [fx, fy, fx + MEASURE_FIELD_W, fy + 28.0]))
    }

    /// A press in the measuring field places the cursor (true: it was there).
    pub fn measure_click(&mut self, p: (f64, f64)) -> bool {
        let Some((_, f)) = self.measure_parts() else { return false };
        if !(p.0 >= f[0] && p.0 < f[2] && p.1 >= f[1] && p.1 < f[3]) {
            return false;
        }
        if let Some(m) = self.measure.as_mut() {
            m.field.click(p.0 - f[0] - 6.0, false);
        }
        true
    }

    fn columns(&self) -> usize {
        (((self.width() - 2.0 * PAD) / CELL_W) as usize).max(1)
    }

    fn rows(&self) -> usize {
        self.pages.len().div_ceil(self.columns())
    }

    fn rows_shown(&self) -> usize {
        self.rows().min(ROWS_SHOWN)
    }

    /// Where the page grid starts (its top).
    fn grid_top(&self) -> f64 {
        let r = self.rect();
        r[1] + PAD + TITLE_H + 6.0 + LINE_H * self.lines().len() as f64 + 10.0
    }

    /// The cells of the pages shown now: (page, cell rect).
    pub fn page_rects(&self) -> Vec<(usize, [f64; 4])> {
        let r = self.rect();
        let cols = self.columns();
        let left = r[0] + (self.width() - cols as f64 * CELL_W) / 2.0;
        let top = self.grid_top();
        (self.first_row * cols..((self.first_row + self.rows_shown()) * cols).min(self.pages.len()))
            .map(|i| {
                let (row, col) = (i / cols - self.first_row, i % cols);
                let (x, y) = (left + col as f64 * CELL_W, top + row as f64 * CELL_H);
                (i, [x, y, x + CELL_W, y + CELL_H])
            })
            .collect()
    }

    pub fn page_at(&self, p: (f64, f64)) -> Option<usize> {
        self.page_rects().into_iter().find(|(_, c)| p.0 >= c[0] && p.0 < c[2] && p.1 >= c[1] && p.1 < c[3]).map(|(i, _)| i)
    }

    /// Scroll the pages by whole rows (positive = down). True if it moved.
    pub fn scroll_rows(&mut self, rows: i64) -> bool {
        let last = self.rows().saturating_sub(self.rows_shown());
        let next = (self.first_row as i64 + rows).clamp(0, last as i64) as usize;
        let moved = next != self.first_row;
        self.first_row = next;
        moved
    }

    /// Arrow keys: move the picked page by `step` pages (a row = the
    /// number of columns), scrolling it into view.
    pub fn move_page(&mut self, step: i64) {
        if self.pages.is_empty() {
            return;
        }
        let now = self.page_hot.map_or(-1, |p| p as i64);
        let next = if now < 0 { 0 } else { (now + step).clamp(0, self.pages.len() as i64 - 1) } as usize;
        self.page_hot = Some(next);
        let (row, shown) = (next / self.columns(), self.rows_shown());
        if row < self.first_row {
            self.first_row = row;
        } else if row >= self.first_row + shown {
            self.first_row = row + 1 - shown;
        }
    }

    /// The arrow keys' row step.
    pub fn row_step(&self) -> i64 {
        self.columns() as i64
    }

    /// The window's size now (the box stays in its middle).
    pub fn set_window(&mut self, window: (f64, f64)) {
        self.window = window;
    }

    /// The text cut into lines that fit (by words; blank lines kept).
    fn lines(&self) -> Vec<String> {
        let max = self.width() - 2.0 * PAD;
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
        let grid = if self.pages.is_empty() { 0.0 } else { 10.0 + self.rows_shown() as f64 * CELL_H };
        let grid = grid + if self.measure.is_some() { MEASURE_H } else { 0.0 };
        let h = PAD * 2.0 + TITLE_H + 6.0 + LINE_H * self.lines().len() as f64 + grid + 16.0 + BUTTON_H;
        let x = ((self.window.0 - self.width()) / 2.0).max(4.0);
        let y = ((self.window.1 - h) / 2.5).max(4.0);
        [x, y, x + self.width(), y + h]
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
        // Over the box the page under the mouse is picked (or none);
        // outside it the keyboard's pick stays.
        let page = if self.inside(p) { self.page_at(p) } else { self.page_hot };
        let changed = now != self.hot || page != self.page_hot;
        self.hot = now;
        self.page_hot = page;
        changed
    }

    fn inside(&self, p: (f64, f64)) -> bool {
        let r = self.rect();
        p.0 >= r[0] && p.0 < r[2] && p.1 >= r[1] && p.1 < r[3]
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
        for (i, c) in self.page_rects() {
            if self.page_hot == Some(i) {
                out.push(UiItem::Rect { rect: [c[0] + 2.0, c[1] + 2.0, c[2] - 2.0, c[3] - 2.0], color: theme.hover, radius: 6.0 });
            }
            let px = c[0] + (CELL_W - PICTURE) / 2.0;
            let rect = [px, c[1] + 8.0, px + PICTURE, c[1] + 8.0 + PICTURE];
            if self.page_hot == Some(i) {
                // A blue edge around the picture as it is drawn (fitted, centered).
                let (w, h) = self.pages[i].as_ref().map_or((PICTURE, PICTURE), |t| {
                    let (tw, th) = t.size();
                    let s = (PICTURE / tw.max(1) as f64).min(PICTURE / th.max(1) as f64);
                    (tw as f64 * s, th as f64 * s)
                });
                let (x, y) = (rect[0] + (PICTURE - w) / 2.0, rect[1] + (PICTURE - h) / 2.0);
                out.push(UiItem::Rect { rect: [x - 3.0, y - 3.0, x + w + 3.0, y + h + 3.0], color: theme.active, radius: 3.0 });
            }
            out.push(UiItem::Picture { rect, thumb: self.pages[i].clone() });
            let number = (i + 1).to_string();
            let x = c[0] + (CELL_W - label_width(&number)) / 2.0;
            out.push(UiItem::Text { x, y: rect[3] + 6.0, size: text_size(), weight: 400, color: theme.text, text: number });
        }
        if let (Some(m), Some(((x0, x1, ly), f))) = (self.measure.as_ref(), self.measure_parts()) {
            // The line on whole pixels, with ticks at both ends.
            let (x0, x1, ly) = (x0.round(), x1.round(), ly.round());
            out.push(UiItem::Rect { rect: [x0, ly, x1, ly + 2.0], color: theme.text, radius: 0.0 });
            out.push(UiItem::Rect { rect: [x0, ly - 8.0, x0 + 1.0, ly + 10.0], color: theme.text, radius: 0.0 });
            out.push(UiItem::Rect { rect: [x1 - 1.0, ly - 8.0, x1, ly + 10.0], color: theme.text, radius: 0.0 });
            let y = f[1] + (f[3] - f[1] - text_size() * 1.2) / 2.0;
            out.push(UiItem::Text { x: r[0] + PAD, y, size: text_size(), weight: 400, color: theme.text, text: m.label.clone() });
            out.extend(m.field.draw(f, true, theme));
            out.push(UiItem::Text { x: f[2] + 8.0, y, size: text_size(), weight: 400, color: theme.text, text: "mm".into() });
        }
        if self.rows() > self.rows_shown() {
            // A thin scroll bar at the right of the grid.
            let r = self.rect();
            let top = self.grid_top();
            let height = self.rows_shown() as f64 * CELL_H;
            let part = self.rows_shown() as f64 / self.rows() as f64;
            let y = top + height * self.first_row as f64 / self.rows() as f64;
            out.push(UiItem::Rect { rect: [r[2] - 10.0, y, r[2] - 6.0, y + height * part], color: theme.divider, radius: 2.0 });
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

    #[test]
    fn pages_are_found_and_scrolled_by_rows() {
        let mut m = MessageBox::with_pages("Which page?", "Text", &["Cancel"], (1200.0, 900.0), 17);
        let cols = m.row_step() as usize;
        assert_eq!(cols, 4);
        let cells = m.page_rects();
        assert_eq!(cells.len(), 12, "three rows shown");
        let (i, c) = cells[5];
        assert_eq!(m.page_at((c[0] + 5.0, c[1] + 5.0)), Some(i));
        assert!(m.scroll_rows(10));
        assert_eq!(m.first_row, 2, "the last rows: 17 pages = 5 rows");
        assert_eq!(m.page_rects().last().unwrap().0, 16);
        m.move_page(1);
        assert_eq!((m.page_hot, m.first_row), (Some(0), 0), "the first page, scrolled back into view");
        m.move_page(cols as i64 * 4);
        assert_eq!((m.page_hot, m.first_row), (Some(16), 2));
    }
}
