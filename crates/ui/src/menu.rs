//! A small menu of choices (Step 13c-1: the right-click menu of a page;
//! the menu bar's menus in 13e will use it too). The window keeps it, moves
//! the highlight with the mouse or the arrow keys, and asks which entry a
//! click was on.

use crate::{label_width, Theme, text_size};
use render::ui::UiItem;

/// One entry: what it says, its key (shown on the right), and whether it can
/// be chosen now (greyed out otherwise).
#[derive(Debug, Clone, PartialEq)]
pub struct MenuItem {
    pub id: u32,
    pub label: String,
    pub shortcut: String,
    pub enabled: bool,
    /// A small picture before the label (arrowhead lists, Step 17c).
    pub picture: Option<MenuPicture>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MenuPicture {
    /// A line with this head (None = no head) at its start or end.
    Arrow { head: Option<document::model::Head>, start: bool },
}

/// The width a picture takes before the label.
const PICTURE_W: f64 = 48.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Menu {
    /// Top-left corner (window pixels), already kept inside the window.
    pub at: (f64, f64),
    pub items: Vec<MenuItem>,
    /// The entry under the mouse (or chosen with the arrow keys).
    pub hot: Option<usize>,
}

const ROW_H: f64 = 28.0;
const PAD: f64 = 4.0;
const SIDE: f64 = 12.0;
const KEY_GAP: f64 = 32.0;

impl Menu {
    /// A menu opening at `at`, moved so that it fits into `window`.
    pub fn new(at: (f64, f64), items: Vec<MenuItem>, window: (f64, f64)) -> Menu {
        let mut menu = Menu { at, items, hot: None };
        let (w, h) = menu.size();
        menu.at = (at.0.min(window.0 - w - 4.0).max(4.0), at.1.min(window.1 - h - 4.0).max(4.0));
        // No room below the point: open above it rather than over it (the
        // release of the press that opened it would choose an entry).
        if menu.at.1 < at.1 && at.1 - 2.0 - h >= 4.0 {
            menu.at.1 = at.1 - 2.0 - h;
        }
        menu
    }

    /// A list opening under a button (`button` = its rectangle), or above
    /// it when there is no room below, so it never covers the button (the
    /// release of the press that opened it would choose an entry).
    pub fn at_button(button: [f64; 4], items: Vec<MenuItem>, window: (f64, f64)) -> Menu {
        let mut menu = Menu::new((button[0], button[3] + 2.0), items, window);
        let (_, h) = menu.size();
        if button[3] + 2.0 + h + 4.0 > window.1 && button[1] - 2.0 - h >= 4.0 {
            menu.at.1 = button[1] - 2.0 - h;
        }
        menu
    }

    fn size(&self) -> (f64, f64) {
        let label = self.items.iter().map(|i| label_width(&i.label)).fold(0.0, f64::max);
        let key = self.items.iter().map(|i| label_width(&i.shortcut)).fold(0.0, f64::max);
        let w = SIDE * 2.0 + self.picture_room() + label + if key > 0.0 { KEY_GAP + key } else { 0.0 };
        (w.max(140.0), PAD * 2.0 + ROW_H * self.items.len() as f64)
    }

    fn picture_room(&self) -> f64 {
        if self.items.iter().any(|i| i.picture.is_some()) { PICTURE_W + 10.0 } else { 0.0 }
    }

    /// The whole menu (left, top, right, bottom).
    pub fn rect(&self) -> [f64; 4] {
        let (w, h) = self.size();
        [self.at.0, self.at.1, self.at.0 + w, self.at.1 + h]
    }

    pub fn contains(&self, p: (f64, f64)) -> bool {
        let r = self.rect();
        p.0 >= r[0] && p.0 < r[2] && p.1 >= r[1] && p.1 < r[3]
    }

    /// An entry's rectangle (window pixels).
    pub fn item_rect(&self, i: usize) -> [f64; 4] {
        let r = self.rect();
        let top = r[1] + PAD + i as f64 * ROW_H;
        [r[0] + PAD, top, r[2] - PAD, top + ROW_H]
    }

    /// The entry under a window point (also a greyed-out one).
    pub fn item_at(&self, p: (f64, f64)) -> Option<usize> {
        let r = self.rect();
        if !self.contains(p) {
            return None;
        }
        let i = ((p.1 - r[1] - PAD) / ROW_H).floor();
        (i >= 0.0 && (i as usize) < self.items.len()).then_some(i as usize)
    }

    /// The mouse moved: highlight the entry under it. True if that changed.
    pub fn hover(&mut self, p: (f64, f64)) -> bool {
        let now = self.item_at(p).filter(|&i| self.items[i].enabled);
        let changed = now != self.hot;
        self.hot = now;
        changed
    }

    /// Up/Down arrow: the next entry that can be chosen.
    pub fn step(&mut self, down: bool) {
        let n = self.items.len();
        if n == 0 {
            return;
        }
        let mut i = self.hot.unwrap_or(if down { n - 1 } else { 0 });
        for _ in 0..n {
            i = if down { (i + 1) % n } else { (i + n - 1) % n };
            if self.items[i].enabled {
                self.hot = Some(i);
                return;
            }
        }
    }

    /// The id of the highlighted entry (Enter), if it can be chosen.
    pub fn chosen(&self) -> Option<u32> {
        self.hot.and_then(|i| self.items.get(i)).filter(|i| i.enabled).map(|i| i.id)
    }

    pub fn draw(&self, theme: &Theme) -> Vec<UiItem> {
        let r = self.rect();
        let mut out = vec![
            UiItem::Rect { rect: [r[0] - 1.0, r[1] - 1.0, r[2] + 1.0, r[3] + 1.0], color: theme.divider, radius: 7.0 },
            UiItem::Rect { rect: r, color: theme.popup, radius: 6.0 },
        ];
        for (i, item) in self.items.iter().enumerate() {
            let top = r[1] + PAD + i as f64 * ROW_H;
            if self.hot == Some(i) {
                out.push(UiItem::Rect { rect: [r[0] + PAD, top, r[2] - PAD, top + ROW_H], color: theme.active, radius: 4.0 });
            }
            let ink = if !item.enabled {
                theme.dim
            } else if self.hot == Some(i) {
                theme.active_text
            } else {
                theme.text
            };
            let y = top + (ROW_H - text_size() * 1.2) / 2.0;
            if let Some(MenuPicture::Arrow { head, start }) = item.picture {
                let mid = top + ROW_H / 2.0;
                out.extend(render::ui::arrow_picture(head, start, [r[0] + SIDE, mid - 8.0, r[0] + SIDE + PICTURE_W, mid + 8.0], ink));
            }
            out.push(UiItem::Text { x: r[0] + SIDE + self.picture_room(), y, size: text_size(), weight: 400, color: ink, text: item.label.clone() });
            if !item.shortcut.is_empty() {
                let key_ink = if self.hot == Some(i) { theme.active_text } else { theme.dim };
                let x = r[2] - SIDE - label_width(&item.shortcut);
                out.push(UiItem::Text { x, y, size: text_size(), weight: 400, color: key_ink, text: item.shortcut.clone() });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: u32, enabled: bool) -> MenuItem {
        MenuItem { id, label: format!("Entry {id}"), shortcut: "Ctrl+Shift+N".into(), enabled, picture: None }
    }

    #[test]
    fn entries_are_found_highlighted_and_kept_in_the_window() {
        let mut m = Menu::new((790.0, 10.0), vec![item(1, true), item(2, false), item(3, true)], (800.0, 600.0));
        let r = m.rect();
        assert!(r[2] <= 796.0, "moved inside the window");
        let second = (r[0] + 20.0, r[1] + PAD + ROW_H * 1.5);
        assert_eq!(m.item_at(second), Some(1));
        assert!(!m.hover(second), "a greyed-out entry is not highlighted");
        m.step(true);
        assert_eq!(m.chosen(), Some(1));
        m.step(true);
        assert_eq!(m.chosen(), Some(3), "greyed-out entries are skipped");
        assert_eq!(m.item_at((0.0, 0.0)), None);
    }
}
