//! DesignApp's own widgets (Step 13b). Kept deliberately plain: the look
//! (colors, sizes, spacing, icons) lives in `Theme` and the drawing code, so
//! a later redesign restyles these widgets instead of replacing them.
//!
//! The window describes its widgets anew for every picture (where they are,
//! what they show); `Widgets` draws them and finds the one under the mouse.

pub use lucide_icons::Icon;
mod field;
pub mod i18n;
mod main_menu;
mod menu;
mod message;
mod panel;
pub use panel::{choice_segments, fit, fit_labels, hex_text, hsv_to_rgb, rgb_to_hsv, ChoiceOption, Control, Panel, PanelEvent, PanelState, Picker};
pub use main_menu::{MainMenu, MenuEntry, MenuMode};
pub use menu::{Menu, MenuItem, MenuPicture};
pub use message::{Measure, MessageBox, PAGE_CHOICE};
pub use field::{FieldKey, TextField, PAD as FIELD_PAD};
use render::ui::{text_width, Rgba, UiItem};
use std::time::{Duration, Instant};

/// An icon as the character of the icon font that draws it.
pub fn icon(i: Icon) -> char {
    char::from(i)
}

/// The icon font's bytes (Lucide).
pub fn icon_font() -> &'static [u8] {
    lucide_icons::LUCIDE_FONT_BYTES
}

/// The window's colors (light or dark, following the system).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Theme {
    pub bar: Rgba,
    pub divider: Rgba,
    pub text: Rgba,
    pub dim: Rgba,
    pub hover: Rgba,
    /// The faint violet behind the master pages in the page list.
    pub tint: Rgba,
    pub pressed: Rgba,
    pub active: Rgba,
    pub active_text: Rgba,
    pub tip: Rgba,
    pub tip_text: Rgba,
    /// Inside a text field, selected text in it, a small window over the canvas.
    pub field: Rgba,
    pub selection: Rgba,
    pub popup: Rgba,
    /// Greyed-out entries (can't be used now): readable, but clearly grey.
    pub disabled: Rgba,
}

impl Theme {
    pub fn light() -> Theme {
        Theme {
            bar: Rgba(246, 246, 246, 255),
            divider: Rgba(218, 218, 218, 255),
            text: Rgba(30, 30, 30, 255),
            dim: Rgba(110, 110, 110, 255),
            hover: Rgba(0, 0, 0, 20),
            tint: Rgba(120, 90, 220, 26),
            pressed: Rgba(0, 0, 0, 40),
            active: Rgba(13, 153, 255, 255),
            active_text: Rgba(255, 255, 255, 255),
            tip: Rgba(40, 40, 40, 240),
            tip_text: Rgba(255, 255, 255, 255),
            field: Rgba(255, 255, 255, 255),
            selection: Rgba(13, 153, 255, 80),
            popup: Rgba(250, 250, 250, 255),
            disabled: Rgba(125, 125, 125, 255),
        }
    }

    pub fn dark() -> Theme {
        Theme {
            bar: Rgba(44, 44, 44, 255),
            divider: Rgba(68, 68, 68, 255),
            text: Rgba(236, 236, 236, 255),
            dim: Rgba(160, 160, 160, 255),
            hover: Rgba(255, 255, 255, 24),
            tint: Rgba(150, 120, 255, 34),
            pressed: Rgba(255, 255, 255, 44),
            active: Rgba(13, 153, 255, 255),
            active_text: Rgba(255, 255, 255, 255),
            tip: Rgba(230, 230, 230, 245),
            tip_text: Rgba(25, 25, 25, 255),
            field: Rgba(30, 30, 30, 255),
            selection: Rgba(13, 153, 255, 110),
            popup: Rgba(52, 52, 52, 255),
            disabled: Rgba(150, 150, 150, 255),
        }
    }
}

/// Text size of the controls (window pixels).
static TEXT_PX: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(13.333_333_333_333_334_f64.to_bits());

/// Text size of the controls (window pixels): the desktop's interface font
/// size (set at start, `set_text_size`); 10 pt at 96 per inch until then.
pub fn text_size() -> f64 {
    f64::from_bits(TEXT_PX.load(std::sync::atomic::Ordering::Relaxed))
}

pub fn set_text_size(px: f64) {
    TEXT_PX.store(px.clamp(8.0, 32.0).to_bits(), std::sync::atomic::Ordering::Relaxed);
}
/// Tooltips appear after the mouse rests on a button this long.
pub const TOOLTIP_DELAY: Duration = Duration::from_millis(600);

/// A clickable button: an icon or a short text (or both), with a tooltip.
#[derive(Debug, Clone, PartialEq)]
pub struct Button {
    /// Chosen by the window; reported back when clicked.
    pub id: u32,
    /// (left, top, right, bottom) in window pixels.
    pub rect: [f64; 4],
    /// An icon (`icon(Icon::Square)`): a character of the icon font.
    pub icon: Option<char>,
    pub label: Option<String>,
    /// Drawn as chosen (the current tool, the reference point).
    pub active: bool,
    pub tip: String,
}

/// A piece of text in a bar.
#[derive(Debug, Clone, PartialEq)]
pub struct Label {
    pub x: f64,
    pub y: f64,
    pub text: String,
    pub dim: bool,
}

/// What the mouse does with the widgets (kept between pictures).
#[derive(Debug, Default)]
pub struct WidgetState {
    /// The button under the mouse, and since when (for the tooltip).
    pub hot: Option<(u32, Instant)>,
    /// The button the mouse button went down on.
    pub pressed: Option<u32>,
}

/// The widgets of one picture.
#[derive(Debug, Default)]
pub struct Widgets {
    pub bars: Vec<([f64; 4], bool)>,
    /// Small windows over the canvas (a guide's position field), drawn
    /// over the bars, under the buttons, labels and fields.
    pub popups: Vec<[f64; 4]>,
    pub buttons: Vec<Button>,
    pub labels: Vec<Label>,
    /// Text fields: where, what they hold, and whether they have the keyboard.
    pub fields: Vec<([f64; 4], TextField, bool)>,
    /// Small pictures of the document's pages: (page index, where, the
    /// visible part they are cut to).
    pub pages: Vec<(usize, [f64; 4], [f64; 4])>,
    /// Small pictures of pages found by id (master sides, waiting pages;
    /// Step 21b): (page id, where, visible part).
    pub page_ids: Vec<(document::model::Id, [f64; 4], [f64; 4])>,
    /// Plain colored boxes (lines, marks, covers), drawn over the pages.
    pub rects: Vec<([f64; 4], Rgba)>,
    /// Background areas, drawn under page pictures (the masters' tint).
    pub backs: Vec<([f64; 4], Rgba)>,
    /// Panel controls (drawn over the bars, like the labels).
    pub panel: Vec<UiItem>,
    /// Icons outside buttons: (character, left, top, size, dim).
    pub icons: Vec<(char, f64, f64, f64, bool)>,
    /// An open menu, drawn over everything.
    pub menu: Option<Menu>,
    /// The open main menu, drawn over everything.
    pub main_menu: Option<MainMenu>,
    /// A message box, over everything (the window behind dimmed).
    pub message: Option<MessageBox>,
}

fn inside(r: &[f64; 4], p: (f64, f64)) -> bool {
    p.0 >= r[0] && p.0 < r[2] && p.1 >= r[1] && p.1 < r[3]
}

impl Widgets {
    /// Is a window point on a bar (not the canvas)?
    pub fn on_bar(&self, p: (f64, f64)) -> bool {
        self.bars.iter().any(|(r, _)| inside(r, p))
            || self.popups.iter().any(|r| inside(r, p))
            || self.menu.as_ref().is_some_and(|m| m.contains(p))
            || self.main_menu.as_ref().is_some_and(|m| m.contains(p))
    }

    /// The text field under a window point (its place in `fields`).
    pub fn field_at(&self, p: (f64, f64)) -> Option<usize> {
        self.fields.iter().position(|(r, _, _)| inside(r, p))
    }

    /// The button under a window point.
    pub fn button_at(&self, p: (f64, f64)) -> Option<u32> {
        self.buttons.iter().find(|b| inside(&b.rect, p)).map(|b| b.id)
    }

    /// The mouse moved: which button is under it. True if that changed.
    pub fn hover(&self, state: &mut WidgetState, p: Option<(f64, f64)>) -> bool {
        let now = p.and_then(|p| self.button_at(p));
        if state.hot.map(|(id, _)| id) != now {
            state.hot = now.map(|id| (id, Instant::now()));
            return true;
        }
        false
    }

    /// When a tooltip is due (to wake up for it).
    pub fn tooltip_due(&self, state: &WidgetState) -> Option<Instant> {
        let (_, since) = state.hot?;
        let due = since + TOOLTIP_DELAY;
        (due > Instant::now()).then_some(due)
    }

    /// The pieces to draw, with the tooltip of a button rested on.
    pub fn draw(&self, theme: &Theme, state: &WidgetState, window: (f64, f64)) -> Vec<UiItem> {
        let mut out = Vec::new();
        for (r, divider_on_top) in &self.bars {
            out.push(UiItem::Rect { rect: *r, color: theme.bar, radius: 0.0 });
            let y = if *divider_on_top { r[1] } else { r[3] - 1.0 };
            out.push(UiItem::Rect { rect: [r[0], y, r[2], y + 1.0], color: theme.divider, radius: 0.0 });
        }
        for &(rect, color) in &self.backs {
            out.push(UiItem::Rect { rect, color, radius: 0.0 });
        }
        for &(page, rect, clip) in &self.pages {
            out.push(UiItem::Page { page, rect, clip });
        }
        for &(id, rect, clip) in &self.page_ids {
            out.push(UiItem::PageById { id, rect, clip });
        }
        for &(rect, color) in &self.rects {
            out.push(UiItem::Rect { rect, color, radius: 0.0 });
        }
        for r in &self.popups {
            out.push(UiItem::Rect { rect: [r[0] - 1.0, r[1] - 1.0, r[2] + 1.0, r[3] + 1.0], color: theme.divider, radius: 7.0 });
            out.push(UiItem::Rect { rect: *r, color: theme.popup, radius: 6.0 });
        }
        for b in &self.buttons {
            let hot = state.hot.is_some_and(|(id, _)| id == b.id);
            let pressed = state.pressed == Some(b.id) && hot;
            let fill = if b.active {
                Some(theme.active)
            } else if pressed {
                Some(theme.pressed)
            } else if hot {
                Some(theme.hover)
            } else if b.icon.is_none() && b.label.is_none() {
                Some(theme.divider) // a bare square (the reference point)
            } else {
                None
            };
            if let Some(color) = fill {
                let radius = if b.icon.is_none() && b.label.is_none() { 1.0 } else { 5.0 };
                out.push(UiItem::Rect { rect: b.rect, color, radius });
            }
            let ink = if b.active { theme.active_text } else { theme.text };
            let (h, mut x) = (b.rect[3] - b.rect[1], b.rect[0]);
            let icon_size = (h * 0.55).round();
            let label_w = b.label.as_ref().map_or(0.0, |l| text_width(l, text_size(), 400));
            let gap = if b.icon.is_some() && b.label.is_some() { 6.0 } else { 0.0 };
            let content = b.icon.map_or(0.0, |_| icon_size) + gap + label_w;
            x += ((b.rect[2] - b.rect[0]) - content) / 2.0;
            if let Some(icon) = b.icon {
                out.push(UiItem::Icon { x, y: b.rect[1] + (h - icon_size) / 2.0, size: icon_size, color: ink, ch: icon, font: icon_font() });
                x += icon_size + gap;
            }
            if let Some(label) = &b.label {
                out.push(UiItem::Text { x, y: b.rect[1] + (h - text_size() * 1.2) / 2.0, size: text_size(), weight: 400, color: ink, text: label.clone() });
            }
        }
        for &(ch, x, y, size, dim) in &self.icons {
            let color = if dim { theme.dim } else { theme.text };
            out.push(UiItem::Icon { x, y, size, color, ch, font: icon_font() });
        }
        for l in &self.labels {
            let color = if l.dim { theme.dim } else { theme.text };
            out.push(UiItem::Text { x: l.x, y: l.y, size: text_size(), weight: 400, color, text: l.text.clone() });
        }
        for (rect, field, focused) in &self.fields {
            out.extend(field.draw(*rect, *focused, theme));
        }
        out.extend(self.panel.iter().cloned());
        if let Some(m) = &self.message {
            out.extend(m.draw(theme));
            return out;
        }
        if let Some(menu) = &self.main_menu {
            out.extend(menu.draw(theme));
            return out;
        }
        if let Some(menu) = &self.menu {
            out.extend(menu.draw(theme));
            return out;
        }
        // The tooltip of the button rested on: below it, or above near the bottom.
        if let Some((id, since)) = state.hot {
            if since.elapsed() >= TOOLTIP_DELAY && state.pressed.is_none() {
                if let Some(b) = self.buttons.iter().find(|b| b.id == id && !b.tip.is_empty()) {
                    let w = text_width(&b.tip, text_size(), 400) + 16.0;
                    let h = text_size() * 1.2 + 10.0;
                    let x = ((b.rect[0] + b.rect[2]) / 2.0 - w / 2.0).clamp(4.0, (window.0 - w - 4.0).max(4.0));
                    let below = b.rect[3] + 6.0;
                    let y = if below + h > window.1 { b.rect[1] - h - 6.0 } else { below };
                    out.push(UiItem::Rect { rect: [x, y, x + w, y + h], color: theme.tip, radius: 4.0 });
                    out.push(UiItem::Text { x: x + 8.0, y: y + 5.0, size: text_size(), weight: 400, color: theme.tip_text, text: b.tip.clone() });
                }
            }
        }
        out
    }
}

/// How wide a text is in the controls' size (for laying out bars).
pub fn label_width(text: &str) -> f64 {
    text_width(text, text_size(), 400)
}

/// The smaller size for densely packed places (the right panel and the
/// Typography window): 9/10 of the desktop's size (owner, 28 Nov 2026:
/// 9 pt where the desktop uses 10 pt; 8 pt was tried first).
pub fn small_text_size() -> f64 {
    text_size() * 0.9
}

/// How wide a text is at the small size.
pub fn small_label_width(text: &str) -> f64 {
    text_width(text, small_text_size(), 400)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar() -> Widgets {
        Widgets {
            bars: vec![([0.0, 0.0, 400.0, 40.0], false)],
            buttons: vec![Button { id: 7, rect: [10.0, 6.0, 38.0, 34.0], icon: Some(icon(Icon::Square)), label: None, active: false, tip: "Rectangle (R)".into() }],
            labels: vec![Label { x: 100.0, y: 12.0, text: "page 1 of 4".into(), dim: true }],
            ..Widgets::default()
        }
    }

    #[test]
    fn buttons_are_found_and_drawn() {
        let w = bar();
        assert!(w.on_bar((200.0, 20.0)));
        assert!(!w.on_bar((200.0, 50.0)));
        assert_eq!(w.button_at((20.0, 20.0)), Some(7));
        let mut state = WidgetState::default();
        assert!(w.hover(&mut state, Some((20.0, 20.0))));
        assert!(!w.hover(&mut state, Some((21.0, 20.0))), "same button");
        let items = w.draw(&Theme::light(), &state, (400.0, 300.0));
        assert!(items.iter().any(|i| matches!(i, UiItem::Icon { .. })));
        assert!(items.iter().any(|i| matches!(i, UiItem::Text { text, .. } if text == "page 1 of 4")));
        assert!(label_width("page 1 of 4") > 40.0);
    }
}
