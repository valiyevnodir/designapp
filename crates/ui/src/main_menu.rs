//! The main menu (Step 13e-2): one button opens it (Figma's way). The first
//! column holds a search field and the groups (File, Edit, View, ...); the
//! mouse over a group opens its entries beside it, and entries can hold
//! groups again (Object > Align > Left). Typing in the search field lists
//! every entry whose name matches, with its place ("Align › Left").

use crate::{label_width, FieldKey, TextField, Theme, text_size};
use render::ui::UiItem;

/// One entry: its name, its key (shown on the right), whether it can be
/// chosen now, a check mark for switches (Some(true) = on), and the entries
/// it opens (a group) instead of doing something.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MenuEntry {
    pub id: u32,
    pub label: String,
    pub shortcut: String,
    pub enabled: bool,
    pub checked: Option<bool>,
    /// A thin line above this entry.
    pub line_above: bool,
    pub children: Vec<MenuEntry>,
}

impl MenuEntry {
    pub fn action(id: u32, label: &str, shortcut: &str, enabled: bool) -> MenuEntry {
        MenuEntry { id, label: label.into(), shortcut: shortcut.into(), enabled, ..MenuEntry::default() }
    }

    pub fn switch(id: u32, label: &str, shortcut: &str, on: bool) -> MenuEntry {
        MenuEntry { checked: Some(on), ..MenuEntry::action(id, label, shortcut, true) }
    }

    pub fn group(label: &str, children: Vec<MenuEntry>) -> MenuEntry {
        let enabled = children.iter().any(|c| c.enabled);
        MenuEntry { label: label.into(), enabled, children, ..MenuEntry::default() }
    }

    pub fn line(mut self) -> MenuEntry {
        self.line_above = true;
        self
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MainMenu {
    /// The first column's top-left corner (window pixels).
    pub at: (f64, f64),
    pub entries: Vec<MenuEntry>,
    pub search: TextField,
    /// The groups open (index in each column), and the highlighted row of
    /// the last column (or of the results while searching).
    pub open: Vec<usize>,
    pub hot: Option<usize>,
    window: (f64, f64),
    /// How it opened: under a menu title of the menu bar (no search field),
    /// or as the command search (only the search field and its results).
    pub mode: MenuMode,
    /// Opened at the pointer by a right-click: where there is no room below
    /// (or to the right) it opens above (or left of) the pointer, never
    /// pushed over it, so the release of the click chooses nothing.
    pub at_pointer: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuMode {
    /// The menu button's menu: search field, then the groups.
    Full,
    /// One menu of the menu bar (its entries; no search field).
    Bar,
    /// Ctrl+/: the search field and the results.
    Search,
    /// A value field on top (the zoom button's menu, Step 20c: type a %),
    /// then the entries, never filtered by what is typed.
    Value,
}

const ROW_H: f64 = 28.0;
const SEARCH_H: f64 = 36.0;
const PAD: f64 = 4.0;
const SIDE: f64 = 12.0;
const CHECK_W: f64 = 20.0;
const KEY_GAP: f64 = 28.0;
const MIN_W: f64 = 180.0;
const SEARCH_W: f64 = 300.0;

/// What a column shows: entries, or search results (place + entry).
struct Column<'a> {
    rect: [f64; 4],
    rows: Vec<(String, &'a MenuEntry)>,
    /// The first row's top (below the search field in the first column).
    top: f64,
}

impl MainMenu {
    pub fn new(at: (f64, f64), entries: Vec<MenuEntry>, window: (f64, f64)) -> MainMenu {
        MainMenu { at, entries, search: TextField::new(""), open: Vec::new(), hot: None, window, mode: MenuMode::Full, at_pointer: false }
    }

    /// A right-click menu: these entries at the pointer (no search field).
    pub fn context(at: (f64, f64), entries: Vec<MenuEntry>, window: (f64, f64)) -> MainMenu {
        MainMenu { mode: MenuMode::Bar, at_pointer: true, ..MainMenu::new(at, entries, window) }
    }

    /// One menu of the menu bar: these entries, opening under its title.
    pub fn bar(at: (f64, f64), entries: Vec<MenuEntry>, window: (f64, f64)) -> MainMenu {
        MainMenu { mode: MenuMode::Bar, ..MainMenu::new(at, entries, window) }
    }

    /// A field showing `value` (all selected, ready to type over) above the
    /// entries; Enter with no entry picked = the typed value
    /// (`typed_value`).
    pub fn with_value(at: (f64, f64), entries: Vec<MenuEntry>, window: (f64, f64), value: &str) -> MainMenu {
        MainMenu { mode: MenuMode::Value, search: TextField::new(value), ..MainMenu::new(at, entries, window) }
    }

    /// The text typed into a value field, when Enter should use it (no
    /// entry picked with the arrow keys).
    pub fn typed_value(&self) -> Option<&str> {
        (self.mode == MenuMode::Value && self.hot.is_none()).then_some(self.search.text.as_str())
    }

    /// The command search: every entry can be found, none listed until typed.
    pub fn search_only(at: (f64, f64), entries: Vec<MenuEntry>, window: (f64, f64)) -> MainMenu {
        MainMenu { mode: MenuMode::Search, ..MainMenu::new(at, entries, window) }
    }

    fn has_field(&self) -> bool {
        self.mode != MenuMode::Bar
    }

    fn searching(&self) -> bool {
        self.mode != MenuMode::Value && !self.search.text.trim().is_empty()
    }

    /// Every entry that does something, with its place in the menu.
    fn leaves(&self) -> Vec<(String, &MenuEntry)> {
        fn walk<'a>(entries: &'a [MenuEntry], path: &str, out: &mut Vec<(String, &'a MenuEntry)>) {
            for e in entries {
                let place = if path.is_empty() { e.label.clone() } else { format!("{path} \u{203A} {}", e.label) };
                if e.children.is_empty() {
                    out.push((place, e));
                } else {
                    walk(&e.children, &place, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.entries, "", &mut out);
        out
    }

    /// The search results: entries whose place holds every typed word.
    fn results(&self) -> Vec<(String, &MenuEntry)> {
        let words: Vec<String> = self.search.text.to_lowercase().split_whitespace().map(str::to_string).collect();
        let mut found: Vec<(String, &MenuEntry)> = self
            .leaves()
            .into_iter()
            .filter(|(place, _)| {
                let p = place.to_lowercase();
                words.iter().all(|w| p.contains(w.as_str()))
            })
            .collect();
        // Names that start with the search come first.
        let first = words.first().cloned().unwrap_or_default();
        found.sort_by_key(|(_, e)| !e.label.to_lowercase().starts_with(&first));
        found.truncate(14);
        found
    }

    fn width_of(rows: &[(String, &MenuEntry)]) -> f64 {
        let label = rows.iter().map(|(l, _)| label_width(l)).fold(0.0, f64::max);
        let key = rows.iter().map(|(_, e)| label_width(&e.shortcut)).fold(0.0, f64::max);
        let arrow = if rows.iter().any(|(_, e)| !e.children.is_empty()) { 16.0 } else { 0.0 };
        (SIDE * 2.0 + CHECK_W + label + arrow + if key > 0.0 { KEY_GAP + key } else { 0.0 }).max(MIN_W)
    }

    /// The columns as they are now (kept inside the window).
    fn columns(&self) -> Vec<Column<'_>> {
        let mut out = Vec::new();
        // The first column: the search field, then the groups or the results.
        let rows: Vec<(String, &MenuEntry)> = if self.searching() {
            self.results()
        } else if self.mode == MenuMode::Search {
            Vec::new()
        } else {
            self.entries.iter().map(|e| (e.label.clone(), e)).collect()
        };
        let field = if self.has_field() { SEARCH_H } else { 0.0 };
        let w = Self::width_of(&rows).max(if self.mode == MenuMode::Search || self.searching() { SEARCH_W } else { MIN_W });
        let h = PAD * 2.0 + field + ROW_H * rows.len().max(usize::from(self.mode != MenuMode::Bar)) as f64;
        let (mut ax, mut ay) = self.at;
        if self.at_pointer {
            if ax + w > self.window.0 - 4.0 {
                ax -= w;
            }
            if ay + h > self.window.1 - 4.0 {
                ay -= h;
            }
        }
        let x = ax.min(self.window.0 - w - 4.0).max(4.0);
        let y = ay.min(self.window.1 - h - 4.0).max(4.0);
        out.push(Column { rect: [x, y, x + w, y + h], top: y + PAD + field, rows });
        if self.searching() {
            return out;
        }
        // Each open group: beside its row.
        let mut list: &[MenuEntry] = &self.entries;
        for &i in &self.open {
            let Some(entry) = list.get(i) else { break };
            if entry.children.is_empty() {
                break;
            }
            let parent = out.last().expect("first column");
            let row_top = parent.top + i as f64 * ROW_H;
            let rows: Vec<(String, &MenuEntry)> = entry.children.iter().map(|e| (e.label.clone(), e)).collect();
            let w = Self::width_of(&rows);
            let h = PAD * 2.0 + ROW_H * rows.len() as f64;
            // Right of the parent, or left of it when there is no room.
            let mut x = parent.rect[2] - 2.0;
            if x + w > self.window.0 - 4.0 {
                x = (parent.rect[0] - w + 2.0).max(4.0);
            }
            let y = (row_top - PAD).min(self.window.1 - h - 4.0).max(4.0);
            out.push(Column { rect: [x, y, x + w, y + h], top: y + PAD, rows });
            list = &entry.children;
        }
        out
    }

    pub fn contains(&self, p: (f64, f64)) -> bool {
        self.columns().iter().any(|c| inside(&c.rect, p))
    }

    /// Every row as shown now, for screen readers: (column, rectangle,
    /// entry, its name as shown).
    pub fn rows_shown(&self) -> Vec<(usize, [f64; 4], MenuEntry, String)> {
        let mut out = Vec::new();
        for (k, c) in self.columns().iter().enumerate() {
            for (i, (label, e)) in c.rows.iter().enumerate() {
                let top = c.top + i as f64 * ROW_H;
                out.push((k, [c.rect[0] + PAD, top, c.rect[2] - PAD, top + ROW_H], (*e).clone(), label.clone()));
            }
        }
        out
    }

    /// (column, row) under a window point.
    fn row_at(&self, p: (f64, f64)) -> Option<(usize, usize)> {
        let cols = self.columns();
        for (k, c) in cols.iter().enumerate().rev() {
            if inside(&c.rect, p) {
                let i = ((p.1 - c.top) / ROW_H).floor();
                return (i >= 0.0 && (i as usize) < c.rows.len()).then_some((k, i as usize));
            }
        }
        None
    }

    /// The mouse moved: highlight the row under it; a group opens beside it.
    /// True if anything changed.
    pub fn hover(&mut self, p: (f64, f64)) -> bool {
        let Some((k, i)) = self.row_at(p) else { return false };
        let before = (self.open.clone(), self.hot);
        // Greyed-out entries are never highlighted.
        let enabled = |m: &MainMenu| {
            let cols = m.columns();
            cols.get(k).and_then(|c| c.rows.get(i)).is_some_and(|r| r.1.enabled)
        };
        if self.searching() {
            self.hot = enabled(self).then_some(i);
        } else {
            self.open.truncate(k);
            let is_group = self.column_entries(k).get(i).is_some_and(|e| !e.children.is_empty() && e.enabled);
            if is_group {
                self.open.push(i);
                self.hot = None;
            } else {
                self.hot = enabled(self).then_some(i);
            }
        }
        before != (self.open.clone(), self.hot)
    }

    /// The entries of column `k` (not while searching).
    fn column_entries(&self, k: usize) -> &[MenuEntry] {
        let mut list: &[MenuEntry] = &self.entries;
        for &i in self.open.iter().take(k) {
            match list.get(i) {
                Some(e) if !e.children.is_empty() => list = &e.children,
                _ => return &[],
            }
        }
        list
    }

    /// The id of the entry under a window point (a click), if it does something now.
    pub fn chosen_at(&self, p: (f64, f64)) -> Option<u32> {
        let (k, i) = self.row_at(p)?;
        let cols = self.columns();
        let e = cols.get(k)?.rows.get(i)?.1;
        (e.enabled && e.children.is_empty()).then_some(e.id)
    }

    /// The highlighted entry's id (Enter).
    pub fn chosen(&self) -> Option<u32> {
        let cols = self.columns();
        let col = if self.searching() { cols.first()? } else { cols.last()? };
        let e = col.rows.get(self.hot.unwrap_or(0).min(col.rows.len().saturating_sub(1)))?.1;
        (e.enabled && e.children.is_empty() && (self.hot.is_some() || self.searching())).then_some(e.id)
    }

    /// Up/Down move the highlight in the last column (or the results).
    pub fn step(&mut self, down: bool) {
        let usable: Vec<bool> = {
            let cols = self.columns();
            let col = if self.searching() { &cols[0] } else { cols.last().expect("a column") };
            col.rows.iter().map(|r| r.1.enabled).collect()
        };
        let n = usable.len();
        if !usable.iter().any(|u| *u) {
            return;
        }
        let mut i = self.hot.unwrap_or(if down { n - 1 } else { 0 });
        loop {
            i = if down { (i + 1) % n } else { (i + n - 1) % n };
            if usable[i] {
                break;
            }
        }
        self.hot = Some(i);
    }

    /// Right (or Enter on a group): open the highlighted group.
    pub fn enter_group(&mut self) -> bool {
        if self.searching() {
            return false;
        }
        let k = self.open.len();
        let Some(i) = self.hot else { return false };
        if self.column_entries(k).get(i).is_some_and(|e| !e.children.is_empty() && e.enabled) {
            self.open.push(i);
            self.hot = Some(0);
            return true;
        }
        false
    }

    /// Left: close the last group (its row stays highlighted). False if none was open.
    pub fn leave_group(&mut self) -> bool {
        match self.open.pop() {
            Some(i) => {
                self.hot = Some(i);
                true
            }
            None => false,
        }
    }

    /// Typing goes into the search field.
    pub fn type_text(&mut self, text: &str) {
        if !self.has_field() {
            return;
        }
        self.search.insert(text);
        self.open.clear();
        self.hot = None;
    }

    pub fn field_key(&mut self, key: FieldKey, shift: bool, ctrl: bool) {
        self.search.key(key, shift, ctrl);
        self.open.clear();
        self.hot = None;
    }

    pub fn draw(&self, theme: &Theme) -> Vec<UiItem> {
        let mut out = Vec::new();
        for (k, c) in self.columns().iter().enumerate() {
            let r = c.rect;
            out.push(UiItem::Rect { rect: [r[0] - 1.0, r[1] - 1.0, r[2] + 1.0, r[3] + 1.0], color: theme.divider, radius: 7.0 });
            out.push(UiItem::Rect { rect: r, color: theme.bar, radius: 6.0 });
            if k == 0 && self.has_field() {
                let field = [r[0] + PAD + 4.0, r[1] + PAD + 4.0, r[2] - PAD - 4.0, r[1] + PAD + SEARCH_H - 6.0];
                out.extend(self.search.draw(field, true, theme));
                if self.search.text.is_empty() && self.mode != MenuMode::Value {
                    out.push(UiItem::Text { x: field[0] + 8.0, y: field[1] + 5.0, size: text_size(), weight: 400, color: theme.dim, text: crate::tr!("search-placeholder") });
                }
                if c.rows.is_empty() && self.mode != MenuMode::Value {
                    let hint = if self.searching() { crate::tr!("search-nothing") } else { crate::tr!("search-hint") };
                    out.push(UiItem::Text { x: r[0] + SIDE, y: c.top + 7.0, size: text_size(), weight: 400, color: theme.dim, text: hint });
                }
            }
            let last = k + 1 == self.columns().len();
            for (i, (label, e)) in c.rows.iter().enumerate() {
                let top = c.top + i as f64 * ROW_H;
                if e.line_above && i > 0 && !self.searching() {
                    out.push(UiItem::Rect { rect: [r[0] + SIDE, top, r[2] - SIDE, top + 1.0], color: theme.divider, radius: 0.0 });
                }
                // Highlight: the hot row of the last column, or a group that is open.
                let open_here = !self.searching() && self.open.get(k) == Some(&i);
                let hot = (last || self.searching()) && self.hot == Some(i) && (self.searching() || k == self.open.len());
                if hot || open_here {
                    let color = if hot { theme.active } else { theme.hover };
                    out.push(UiItem::Rect { rect: [r[0] + PAD, top, r[2] - PAD, top + ROW_H], color, radius: 4.0 });
                }
                let hot = hot && e.enabled;
                let ink = if !e.enabled {
                    theme.disabled
                } else if hot {
                    theme.active_text
                } else {
                    theme.text
                };
                let y = top + (ROW_H - text_size() * 1.2) / 2.0;
                if e.checked == Some(true) {
                    out.push(UiItem::Text { x: r[0] + SIDE, y, size: text_size(), weight: 400, color: ink, text: "\u{2713}".into() });
                }
                out.push(UiItem::Text { x: r[0] + SIDE + CHECK_W, y, size: text_size(), weight: 400, color: ink, text: label.clone() });
                if !e.children.is_empty() {
                    out.push(UiItem::Text { x: r[2] - SIDE - 8.0, y, size: text_size(), weight: 400, color: ink, text: "\u{203A}".into() });
                } else if !e.shortcut.is_empty() {
                    let key_ink = if hot { theme.active_text } else { theme.dim };
                    out.push(UiItem::Text { x: r[2] - SIDE - label_width(&e.shortcut), y, size: text_size(), weight: 400, color: key_ink, text: e.shortcut.clone() });
                }
            }
        }
        out
    }
}

fn inside(r: &[f64; 4], p: (f64, f64)) -> bool {
    p.0 >= r[0] && p.0 < r[2] && p.1 >= r[1] && p.1 < r[3]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn menu() -> MainMenu {
        let entries = vec![
            MenuEntry::group("Edit", vec![MenuEntry::action(1, "Undo", "Ctrl+Z", true), MenuEntry::action(2, "Redo", "Ctrl+Shift+Z", false)]),
            MenuEntry::group(
                "Object",
                vec![MenuEntry::group("Align", vec![MenuEntry::action(3, "Left", "Alt+A", true), MenuEntry::action(4, "Right", "Alt+D", true)])],
            ),
        ];
        MainMenu::new((10.0, 50.0), entries, (1200.0, 800.0))
    }

    #[test]
    fn groups_open_beside_and_entries_are_chosen() {
        let mut m = menu();
        let first = m.columns()[0].top;
        // The mouse over "Object" opens it; over "Align" opens that.
        assert!(m.hover((30.0, first + ROW_H * 1.5)));
        assert_eq!(m.open, vec![1]);
        let second = m.columns()[1].rect;
        m.hover((second[0] + 20.0, m.columns()[1].top + 5.0));
        assert_eq!(m.open, vec![1, 0]);
        let third = m.columns()[2].clone_rect();
        let left = (third[0] + 20.0, m.columns()[2].top + 5.0);
        m.hover(left);
        assert_eq!(m.chosen_at(left), Some(3));
        assert_eq!(m.chosen(), Some(3));
        // Keys: Left closes the group again.
        assert!(m.leave_group());
        assert_eq!(m.open, vec![1]);
    }

    #[test]
    fn searching_lists_matching_entries_with_their_place() {
        let mut m = menu();
        m.type_text("left");
        let results = m.results();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].0, "Object \u{203A} Align \u{203A} Left");
        assert_eq!(m.chosen(), Some(3), "Enter takes the first result");
        m.field_key(FieldKey::SelectAll, false, false);
        m.type_text("redo");
        assert_eq!(m.chosen(), None, "a greyed-out entry is not chosen");
    }

    impl Column<'_> {
        fn clone_rect(&self) -> [f64; 4] {
            self.rect
        }
    }

    #[test]
    fn a_value_menu_keeps_its_entries_and_enter_uses_the_typed_value() {
        let entries = vec![MenuEntry::action(1, "Fit", "0", true), MenuEntry::action(2, "Actual size", "", true)];
        let mut m = MainMenu::with_value((10.0, 10.0), entries, (800.0, 600.0), "44%");
        m.type_text("150");
        assert_eq!(m.typed_value(), Some("150"));
        assert_eq!(m.rows_shown().len(), 2, "typing never filters the entries");
        m.step(true);
        assert_eq!(m.typed_value(), None);
        assert_eq!(m.chosen(), Some(1));
    }
}
