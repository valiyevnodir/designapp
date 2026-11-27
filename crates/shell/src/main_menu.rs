//! The menus (Step 13e-2): a menu bar in our own title row (File, Edit, ...;
//! owner's choice after trying one menu button), each opening under its
//! title, groups opening beside (Object > Align > Left); Ctrl+/ opens the
//! command search in the middle of the title row. Most entries simply do
//! what their shortcut does; the others have their own code here. Entries
//! needing file dialogs are greyed until 13e-3.

use crate::App;
use editor::draw::Shape;
use ui::{FieldKey, MainMenu, MenuEntry, MenuMode};
use winit::keyboard::{Key, NamedKey};

// Entry ids (3000 and up).
const NEW: u32 = 3001;
const OPEN: u32 = 3002;
const SAVE: u32 = 3003;
const SAVE_COPY: u32 = 3004;
const LIBRARY: u32 = 3005;
const QUIT: u32 = 3006;
const SEARCH: u32 = 3007;
const NEW_WINDOW: u32 = 3008;
const UNDO: u32 = 3010;
const REDO: u32 = 3011;
const CUT: u32 = 3012;
const COPY: u32 = 3013;
const PASTE: u32 = 3014;
const DUPLICATE: u32 = 3015;
const DELETE: u32 = 3016;
const SELECT_ALL: u32 = 3017;
const FIT: u32 = 3020;
const ZOOM_IN: u32 = 3021;
const ZOOM_OUT: u32 = 3022;
const RULERS: u32 = 3023;
const GUIDES: u32 = 3024;
const MARGINS: u32 = 3025;
const BLEED: u32 = 3026;
const LOCK_GUIDES: u32 = 3027;
const SNAPPING: u32 = 3028;
const CLIP: u32 = 3029;
const PANELS: u32 = 3030;
const GROUP: u32 = 3040;
const UNGROUP: u32 = 3041;
const ALIGN: u32 = 3042; // + 0..6
const DISTRIBUTE_H: u32 = 3050;
const DISTRIBUTE_V: u32 = 3051;
const AUTO_LAYOUT: u32 = 3052;
const BOLD: u32 = 3060;
const ITALIC: u32 = 3061;
const BIGGER: u32 = 3062;
const SMALLER: u32 = 3063;
const TYPOGRAPHY: u32 = 3064;
const ADD_PAGE: u32 = 3070;
const DUPLICATE_PAGE: u32 = 3071;
const DELETE_PAGE: u32 = 3072;
const FACING: u32 = 3073;
const TOOL: u32 = 3080; // + 0..5

/// The menu bar's titles (the groups of `menu_entries`, in order).
pub const MENU_TITLES: [&str; 7] = ["File", "Edit", "View", "Tools", "Object", "Text", "Page"];

/// Zooming in or out from the menu or Ctrl+= / Ctrl+-: this factor.
const ZOOM_STEP: f64 = 1.25;

const ALIGNS: [(&str, &str, char); 6] = [
    ("Left", "Alt+A", 'a'),
    ("Right", "Alt+D", 'd'),
    ("Top", "Alt+W", 'w'),
    ("Bottom", "Alt+S", 's'),
    ("Centers across", "Alt+H", 'h'),
    ("Centers up and down", "Alt+V", 'v'),
];
const TOOLS: [(&str, &str, Option<Shape>); 5] = [
    ("Select and move", "V", None),
    ("Rectangle", "R", Some(Shape::Rectangle)),
    ("Ellipse", "O", Some(Shape::Ellipse)),
    ("Line", "L", Some(Shape::Line)),
    ("Text", "T", Some(Shape::Text)),
];

impl App {
    /// The menu's entries as things are now (what can be done, switches).
    fn menu_entries(&self) -> Vec<MenuEntry> {
        use MenuEntry as E;
        let selected = !self.canvas.tool.selection.ids.is_empty();
        let typing = self.is_editing_text();
        let text = typing || editor::text_style::read(&self.session.doc, &self.canvas.tool.selection.ids, None).is_some();
        let history = &self.session.history;
        let st = &self.settings;
        let pages = self.session.doc.pages.len();
        vec![
            E::group(
                "File",
                vec![
                    E::action(SEARCH, "Search commands…", "Ctrl+/", true),
                    E::action(NEW, "New document", "Ctrl+N", true).line(),
                    E::action(NEW_WINDOW, "New window", "", true),
                    E::action(OPEN, "Open…", "Ctrl+O", true),
                    E::action(SAVE, "Save now", "Ctrl+S", true).line(),
                    E::action(SAVE_COPY, "Save a copy…", "Ctrl+Shift+S", true),
                    E::action(LIBRARY, "Choose library folder…", "", true),
                    E::action(QUIT, "Quit", "Ctrl+Q", true).line(),
                ],
            ),
            E::group(
                "Edit",
                vec![
                    E::action(UNDO, "Undo", "Ctrl+Z", history.can_undo()),
                    E::action(REDO, "Redo", "Ctrl+Shift+Z", history.can_redo()),
                    E::action(CUT, "Cut", "Ctrl+X", selected || typing).line(),
                    E::action(COPY, "Copy", "Ctrl+C", selected || typing),
                    E::action(PASTE, "Paste", "Ctrl+V", true),
                    E::action(DUPLICATE, "Duplicate", "Ctrl+D", selected && !typing),
                    E::action(DELETE, "Delete", "Delete", selected && !typing),
                    E::action(SELECT_ALL, "Select all", "Ctrl+A", true).line(),
                ],
            ),
            E::group(
                "View",
                vec![
                    E::action(FIT, "Fit the page", "0", true),
                    E::action(ZOOM_IN, "Zoom in", "Ctrl+=", true),
                    E::action(ZOOM_OUT, "Zoom out", "Ctrl+-", true),
                    E::switch(RULERS, "Rulers", "Shift+R", st.show_rulers).line(),
                    E::switch(GUIDES, "Guides", "Ctrl+;", st.show_guides),
                    E::switch(MARGINS, "Margins", "", st.show_margins),
                    E::switch(BLEED, "Bleed", "", st.show_bleed),
                    E::switch(LOCK_GUIDES, "Lock guides", "", st.lock_guides),
                    E::switch(SNAPPING, "Snapping", "", st.snapping).line(),
                    E::switch(CLIP, "Clip content to pages", "", st.clip_content),
                    E::switch(PANELS, "Side panels", "Ctrl+\\", !st.panels_hidden).line(),
                ],
            ),
            E::group(
                "Tools",
                TOOLS.iter().enumerate().map(|(i, (name, key, _))| E::action(TOOL + i as u32, name, key, true)).collect(),
            ),
            E::group(
                "Object",
                vec![
                    E::group(
                        "Group",
                        vec![E::action(GROUP, "Group selection", "Ctrl+G", selected && !typing), E::action(UNGROUP, "Ungroup", "Ctrl+Shift+G", selected && !typing)],
                    ),
                    E::group(
                        "Align",
                        ALIGNS.iter().enumerate().map(|(i, (name, key, _))| E::action(ALIGN + i as u32, name, key, selected && !typing)).collect(),
                    ),
                    E::group(
                        "Distribute",
                        vec![
                            E::action(DISTRIBUTE_H, "Across", "Alt+Shift+H", selected && !typing),
                            E::action(DISTRIBUTE_V, "Up and down", "Alt+Shift+V", selected && !typing),
                        ],
                    ),
                    E::action(AUTO_LAYOUT, "Add auto layout", "Shift+A", selected && !typing),
                ],
            ),
            E::group(
                "Text",
                vec![
                    E::action(BOLD, "Bold", "Ctrl+B", text),
                    E::action(ITALIC, "Italic", "Ctrl+I", text),
                    E::action(BIGGER, "Bigger", "Ctrl+Shift+>", text),
                    E::action(SMALLER, "Smaller", "Ctrl+Shift+<", text),
                    E::action(TYPOGRAPHY, "Typography…", "", text).line(),
                ],
            ),
            E::group(
                "Page",
                vec![
                    E::action(ADD_PAGE, "Add page after", "Ctrl+Shift+N", true),
                    E::action(DUPLICATE_PAGE, "Duplicate page", "Ctrl+Shift+D", true),
                    E::action(DELETE_PAGE, "Delete page", "", pages > 1),
                    E::switch(FACING, "Facing pages (spreads)", "", self.session.doc.facing_pages).line(),
                ],
            ),
        ]
    }

    pub fn main_menu_open(&self) -> bool {
        self.main_menu.is_some()
    }

    /// Opens one menu of the menu bar, under its title.
    pub fn open_bar_menu(&mut self, i: usize) {
        let Some(r) = self.menu_title_rects().get(i).copied() else { return };
        let Some(group) = self.menu_entries().into_iter().nth(i) else { return };
        self.pages.menu = None;
        self.main_menu = Some(MainMenu::bar((r[0], crate::bars::TITLE_H - 2.0), group.children, self.window_size()));
        self.menu_title_open = Some(i);
        self.redraw();
    }

    /// Ctrl+/: the command search, in the middle of the title row.
    pub fn open_command_search(&mut self) {
        let (w, _) = self.window_size();
        self.pages.menu = None;
        self.main_menu = Some(MainMenu::search_only(((w - 300.0) / 2.0, 4.0), self.menu_entries(), self.window_size()));
        self.menu_title_open = None;
        self.redraw();
    }

    fn close_main_menu(&mut self) {
        self.main_menu = None;
        self.menu_title_open = None;
    }

    pub fn main_menu_hover(&mut self, p: (f64, f64)) {
        // Over another title of the menu bar: its menu opens instead.
        if let (Some(open), Some(i)) = (self.menu_title_open, self.menu_title_at(p)) {
            if open != i {
                self.open_bar_menu(i);
            }
            return;
        }
        if self.main_menu.as_mut().is_some_and(|m| m.hover(p)) {
            self.redraw();
        }
    }

    /// A press: on its own title it closes, on another title that menu
    /// opens, outside it closes (the press is used up).
    pub fn main_menu_press(&mut self, p: (f64, f64)) {
        if let Some(i) = self.menu_title_at(p) {
            if self.menu_title_open == Some(i) {
                self.close_main_menu();
            } else {
                self.open_bar_menu(i);
            }
            self.redraw();
            return;
        }
        if !self.main_menu.as_ref().is_some_and(|m| m.contains(p)) {
            self.close_main_menu();
            self.redraw();
        }
    }

    /// A release on an entry runs it.
    pub fn main_menu_release(&mut self, p: (f64, f64)) {
        if let Some(id) = self.main_menu.as_ref().and_then(|m| m.chosen_at(p)) {
            self.close_main_menu();
            self.menu_action(id);
        }
        self.redraw();
    }

    /// Keys while the menu is open: arrows move and open/close groups,
    /// Enter runs, Esc closes, typing searches.
    pub fn main_menu_key(&mut self, key: &Key<&str>, text: Option<&str>) {
        let (shift, ctrl) = (self.canvas.shift, self.canvas.ctrl);
        // Left/Right on a bar menu's first column: the neighbouring menu.
        if let (Some(i), Some(menu)) = (self.menu_title_open, self.main_menu.as_ref()) {
            let n = MENU_TITLES.len();
            let first_column = menu.open.is_empty();
            let has_group = menu.hot.is_some_and(|h| menu.entries.get(h).is_some_and(|e| !e.children.is_empty()));
            match key {
                Key::Named(NamedKey::ArrowLeft) if first_column => {
                    self.open_bar_menu((i + n - 1) % n);
                    return;
                }
                Key::Named(NamedKey::ArrowRight) if first_column && !has_group => {
                    self.open_bar_menu((i + 1) % n);
                    return;
                }
                _ => {}
            }
        }
        let Some(menu) = self.main_menu.as_mut() else { return };
        match key {
            Key::Named(NamedKey::Escape) => {
                if !menu.leave_group() {
                    self.close_main_menu();
                }
            }
            Key::Named(NamedKey::F10) => self.close_main_menu(),
            Key::Named(NamedKey::ArrowDown) => menu.step(true),
            Key::Named(NamedKey::ArrowUp) => menu.step(false),
            Key::Named(NamedKey::ArrowRight) => {
                menu.enter_group();
            }
            Key::Named(NamedKey::ArrowLeft) => {
                menu.leave_group();
            }
            Key::Named(NamedKey::Enter) => {
                if !menu.enter_group() {
                    if let Some(id) = menu.chosen() {
                        self.close_main_menu();
                        self.menu_action(id);
                    }
                }
            }
            Key::Named(NamedKey::Backspace) => menu.field_key(FieldKey::Backspace, shift, ctrl),
            Key::Named(NamedKey::Delete) => menu.field_key(FieldKey::Delete, shift, ctrl),
            Key::Named(NamedKey::Home) => menu.field_key(FieldKey::Home, shift, ctrl),
            Key::Named(NamedKey::End) => menu.field_key(FieldKey::End, shift, ctrl),
            _ if ctrl && matches!(key, Key::Character("a")) && menu.mode != MenuMode::Bar => menu.field_key(FieldKey::SelectAll, shift, ctrl),
            _ => {
                if let Some(t) = text.filter(|t| !ctrl && t.chars().all(|c| !c.is_control())) {
                    menu.type_text(t);
                }
            }
        }
        self.redraw();
    }

    /// As if this shortcut was pressed.
    fn press_shortcut(&mut self, ctrl: bool, shift: bool, alt: bool, letter: char) {
        let keep = (self.canvas.ctrl, self.canvas.shift, self.canvas.alt);
        (self.canvas.ctrl, self.canvas.shift, self.canvas.alt) = (ctrl, shift, alt);
        let s = letter.to_string();
        self.key(Key::Character(&s), Some(letter));
        (self.canvas.ctrl, self.canvas.shift, self.canvas.alt) = keep;
    }

    /// Zoom around the middle of the canvas.
    pub fn zoom_step(&mut self, zoom_in: bool) {
        let (cx, cy) = (self.viewport.width / 2.0, self.viewport.height / 2.0);
        let f = if zoom_in { ZOOM_STEP } else { 1.0 / ZOOM_STEP };
        self.viewport.zoom_at(&self.session.doc, f, cx, cy);
        self.update_overlay();
    }

    /// A view switch changed: remember it, apply it.
    fn view_switch(&mut self, f: impl FnOnce(&mut editor::settings::Settings)) {
        f(&mut self.settings);
        if let Err(e) = self.settings.save() {
            eprintln!("Could not save the settings: {e}");
        }
        self.apply_aid_settings();
        self.update_overlay();
    }

    /// Runs a menu entry.
    fn menu_action(&mut self, id: u32) {
        match id {
            SAVE => self.save_or_explain(),
            SEARCH => self.open_command_search(),
            NEW => self.new_document(),
            NEW_WINDOW => self.new_window(),
            OPEN => self.open_document(),
            SAVE_COPY => self.save_copy(),
            LIBRARY => self.choose_library(|_, _| {}),
            QUIT => self.quit_requested = true,
            UNDO => self.undo(false),
            REDO => self.undo(true),
            CUT => self.cut_selection(),
            COPY => {
                self.copy_selection();
            }
            PASTE => self.paste_clipboard(),
            DUPLICATE => self.press_shortcut(true, false, false, 'd'),
            DELETE => self.delete_selection(),
            SELECT_ALL => self.press_shortcut(true, false, false, 'a'),
            FIT => {
                self.viewport.fit();
                self.update_overlay();
            }
            ZOOM_IN => self.zoom_step(true),
            ZOOM_OUT => self.zoom_step(false),
            RULERS => self.view_switch(|s| s.show_rulers = !s.show_rulers),
            GUIDES => self.toggle_guides(),
            MARGINS => self.view_switch(|s| s.show_margins = !s.show_margins),
            BLEED => self.view_switch(|s| s.show_bleed = !s.show_bleed),
            LOCK_GUIDES => self.view_switch(|s| s.lock_guides = !s.lock_guides),
            SNAPPING => self.view_switch(|s| s.snapping = !s.snapping),
            CLIP => self.view_switch(|s| s.clip_content = !s.clip_content),
            PANELS => self.toggle_panels(),
            GROUP => self.press_shortcut(true, false, false, 'g'),
            UNGROUP => self.press_shortcut(true, true, false, 'g'),
            _ if (ALIGN..ALIGN + 6).contains(&id) => self.press_shortcut(false, false, true, ALIGNS[(id - ALIGN) as usize].2),
            DISTRIBUTE_H => self.press_shortcut(false, true, true, 'h'),
            DISTRIBUTE_V => self.press_shortcut(false, true, true, 'v'),
            AUTO_LAYOUT => self.auto_layout(),
            BOLD => self.press_shortcut(true, false, false, 'b'),
            ITALIC => self.press_shortcut(true, false, false, 'i'),
            BIGGER => self.press_shortcut(true, true, false, '>'),
            SMALLER => self.press_shortcut(true, true, false, '<'),
            TYPOGRAPHY => {
                self.right.typography = true;
                self.right.font_list = None;
                self.redraw();
            }
            ADD_PAGE => self.add_page(false),
            DUPLICATE_PAGE => self.add_page(true),
            DELETE_PAGE => self.delete_page(),
            FACING => {
                let on = !self.session.doc.facing_pages;
                self.run_page_command(Some(document::edit::Command::SetFacingPages { on }));
            }
            _ if (TOOL..TOOL + 5).contains(&id) => self.set_tool(TOOLS[(id - TOOL) as usize].2),
            _ => {}
        }
        self.redraw();
    }
}
