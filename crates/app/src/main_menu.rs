//! The menus (Step 13e-2): a menu bar in our own title row (File, Edit, ...;
//! owner's choice after trying one menu button), each opening under its
//! title, groups opening beside (Object > Align > Left); Ctrl+/ opens the
//! command search in the middle of the title row. Most entries simply do
//! what their shortcut does; the others have their own code here. Entries
//! needing file dialogs are greyed until 13e-3.

use crate::App;
use editor::draw::Shape;
use ui::{tr, FieldKey, MainMenu, MenuEntry, MenuMode};
use winit::keyboard::{Key, NamedKey};

// Entry ids (3000 and up).
const NEW: u32 = 3001;
const OPEN: u32 = 3002;
const PLACE_IMAGE: u32 = 3090;
const SAVE: u32 = 3003;
const SAVE_COPY: u32 = 3004;
const LIBRARY: u32 = 3005;
const QUIT: u32 = 3006;
const SEARCH: u32 = 3007;
const NEW_WINDOW: u32 = 3008;
const EXPORT: u32 = 3009;
const PRINT: u32 = 3091;
const HISTORY: u32 = 3092;
const UNDO: u32 = 3010;
const REDO: u32 = 3011;
const CUT: u32 = 3012;
const COPY: u32 = 3013;
const PASTE: u32 = 3014;
const DUPLICATE: u32 = 3015;
const DELETE: u32 = 3016;
const SELECT_ALL: u32 = 3017;
const FIND: u32 = 3018;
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
const TAB_RULER: u32 = 3036;
const ACTUAL: u32 = 3037;
const SCREEN_SIZE: u32 = 3038;
/// The zoom menu's ready-made zooms (+ 0..4).
const ZOOM_PERCENT: u32 = 3100;
const ZOOM_PERCENTS: [f64; 4] = [50.0, 100.0, 200.0, 400.0];
/// Memory use: Automatic, Light, Balanced, Fast.
const MEMORY: u32 = 3031; // + 0..4
const GROUP: u32 = 3040;
const UNGROUP: u32 = 3041;
const ALIGN: u32 = 3042; // + 0..6
const DISTRIBUTE_H: u32 = 3050;
const DISTRIBUTE_V: u32 = 3051;
const AUTO_LAYOUT: u32 = 3052;
const FLIP_H: u32 = 3053;
const FLIP_V: u32 = 3054;
const HIDE: u32 = 3055;
const LOCK: u32 = 3056;
const BOLD: u32 = 3060;
const ITALIC: u32 = 3061;
const BIGGER: u32 = 3062;
const SMALLER: u32 = 3063;
const TYPOGRAPHY: u32 = 3064;
const INSERT_PAGE_NUMBER: u32 = 3065;
const INSERT_PAGE_COUNT: u32 = 3066;
const FILL_PAGES: u32 = 3067;
const STORY_EDITOR: u32 = 3068;
const ADD_PAGE: u32 = 3070;
const DUPLICATE_PAGE: u32 = 3071;
const DELETE_PAGE: u32 = 3072;
const FACING: u32 = 3073;
const TOOL: u32 = 3080; // + 0..5
/// Text > Insert: the rest starts in the next column, frame, page.
const START_NEXT: u32 = 3090; // + 0..3
// The right-click menu's master entries (Step 21b-2).
const CTX_DETACH_OBJECT: u32 = 3200;
const CTX_BACK_TO_MASTER: u32 = 3201;
const CTX_MAKE_MASTER: u32 = 3202;
const CTX_DETACH_PAGE: u32 = 3203;
const CTX_MAKE_SPREAD: u32 = 3204;
const CTX_MASTER: u32 = 3210; // + 0 = none, 1.. = the masters

/// What a right-click on the page was over (Step 21b-2).
pub struct ContextTarget {
    pub page: usize,
    /// A master object the page shows (no object of its own on top).
    pub master_object: Option<document::model::Id>,
    /// The page's own copy of a master object it detached.
    pub copy: Option<document::model::Id>,
}

/// The menu bar's titles (the groups of `menu_entries`, in order).
pub const MENU_TITLE_IDS: [&str; 7] = ["menu-file", "menu-edit", "menu-view", "menu-tools", "menu-object", "menu-text", "menu-page"];

/// The menu bar's titles in the interface's language.
pub fn menu_titles() -> Vec<String> {
    MENU_TITLE_IDS.iter().map(|id| ui::i18n::tr(id)).collect()
}

/// Zooming in or out from the menu or Ctrl+= / Ctrl+-: this factor.
const ZOOM_STEP: f64 = 1.25;

const ALIGNS: [(&str, &str, char); 6] = [
    ("menu-align-left", "Alt+A", 'a'),
    ("menu-align-right", "Alt+D", 'd'),
    ("menu-align-top", "Alt+W", 'w'),
    ("menu-align-bottom", "Alt+S", 's'),
    ("menu-align-centers-across", "Alt+H", 'h'),
    ("menu-align-centers-up-and-down", "Alt+V", 'v'),
];
const TOOLS: [(&str, &str, Option<Shape>); 5] = [
    ("menu-tool-select-and-move", "V", None),
    ("menu-tool-rectangle", "R", Some(Shape::Rectangle)),
    ("menu-tool-ellipse", "O", Some(Shape::Ellipse)),
    ("menu-tool-line", "L", Some(Shape::Line)),
    ("menu-tool-text", "T", Some(Shape::Text)),
];

impl App {
    /// The menu's entries as things are now (what can be done, switches).
    fn menu_entries(&self) -> Vec<MenuEntry> {
        use MenuEntry as E;
        let selected = !self.canvas.tool.selection.ids.is_empty();
        let whole = self.whole_item_selected();
        let typing = self.is_editing_text();
        let text = typing || editor::text_style::read(&self.session.doc, &self.canvas.tool.selection.ids, None).is_some();
        let history = &self.session.history;
        let st = &self.settings;
        let pages = self.session.doc.pages.len();
        vec![
            E::group(
                &tr!("menu-file"),
                vec![
                    E::action(SEARCH, &tr!("menu-search-commands"), "Ctrl+/", true),
                    E::action(NEW, &tr!("menu-new-document"), "Ctrl+N", true).line(),
                    E::action(NEW_WINDOW, &tr!("menu-new-window"), "", true),
                    E::action(OPEN, &tr!("menu-open"), "Ctrl+O", true),
                    E::action(PLACE_IMAGE, &tr!("menu-place-image"), "Ctrl+Shift+K", true).line(),
                    E::action(SAVE, &tr!("menu-save-now"), "Ctrl+S", true).line(),
                    E::action(SAVE_COPY, &tr!("menu-save-a-copy"), "Ctrl+Shift+S", true),
                    E::switch(HISTORY, &tr!("menu-history"), "", self.history_open()),
                    E::action(EXPORT, &tr!("menu-export"), "Ctrl+Shift+E", true),
                    E::action(PRINT, &tr!("menu-print"), "Ctrl+P", true),
                    E::action(LIBRARY, &tr!("menu-choose-library-folder"), "", true),
                    E::action(QUIT, &tr!("menu-quit"), "Ctrl+Q", true).line(),
                ],
            ),
            E::group(
                &tr!("menu-edit"),
                vec![
                    E::action(UNDO, &tr!("menu-undo"), "Ctrl+Z", history.can_undo()),
                    E::action(REDO, &tr!("menu-redo"), "Ctrl+Shift+Z", history.can_redo()),
                    E::action(CUT, &tr!("menu-cut"), "Ctrl+X", selected || typing).line(),
                    E::action(COPY, &tr!("menu-copy"), "Ctrl+C", selected || typing || whole),
                    E::action(PASTE, &tr!("menu-paste"), "Ctrl+V", true),
                    E::action(DUPLICATE, &tr!("menu-duplicate"), "Ctrl+D", (selected && !typing) || whole),
                    E::action(DELETE, &tr!("menu-delete"), &tr!("key-delete"), (selected && !typing) || whole),
                    E::action(SELECT_ALL, &tr!("menu-select-all"), "Ctrl+A", true).line(),
                    E::action(FIND, &tr!("menu-find"), "Ctrl+F", true),
                ],
            ),
            E::group(
                &tr!("menu-view"),
                vec![
                    E::action(FIT, &tr!("menu-fit-the-page"), "0 / Ctrl+0", true),
                    E::action(ACTUAL, &tr!("menu-actual-size"), "Shift+0", true),
                    E::action(ZOOM_IN, &tr!("menu-zoom-in"), "Ctrl+=", true),
                    E::action(ZOOM_OUT, &tr!("menu-zoom-out"), "Ctrl+-", true),
                    E::action(SCREEN_SIZE, &tr!("menu-screen-size"), "", true),
                    E::switch(RULERS, &tr!("menu-rulers"), "Shift+R", st.show_rulers).line(),
                    E::switch(TAB_RULER, &tr!("menu-tab-ruler"), "", st.show_tab_ruler),
                    E::switch(GUIDES, &tr!("menu-guides"), "Ctrl+;", st.show_guides),
                    E::switch(MARGINS, &tr!("menu-margins"), "", st.show_margins),
                    E::switch(BLEED, &tr!("menu-bleed"), "", st.show_bleed),
                    E::switch(LOCK_GUIDES, &tr!("menu-lock-guides"), "", st.lock_guides),
                    E::switch(SNAPPING, &tr!("menu-snapping"), "", st.snapping).line(),
                    E::switch(CLIP, &tr!("menu-clip-content-to-pages"), "", st.clip_content),
                    E::switch(PANELS, &tr!("menu-side-panels"), "Ctrl+\\", !st.panels_hidden).line(),
                    E::group(
                        &tr!("menu-memory-use"),
                        {
                            use editor::memory::MemoryMode as M;
                            let automatic = match editor::memory::automatic() {
                                M::Light => tr!("menu-memory-light"),
                                M::Balanced => tr!("menu-memory-balanced"),
                                M::Fast => tr!("menu-memory-fast"),
                            };
                            vec![
                                E::switch(MEMORY, &tr!("menu-memory-automatic", mode = automatic), "", st.memory_mode.is_none()),
                                E::switch(MEMORY + 1, &tr!("menu-memory-light"), "", st.memory_mode == Some(M::Light)).line(),
                                E::switch(MEMORY + 2, &tr!("menu-memory-balanced"), "", st.memory_mode == Some(M::Balanced)),
                                E::switch(MEMORY + 3, &tr!("menu-memory-fast"), "", st.memory_mode == Some(M::Fast)),
                            ]
                        },
                    ),
                ],
            ),
            E::group(
                &tr!("menu-tools"),
                TOOLS.iter().enumerate().map(|(i, (name, key, _))| E::action(TOOL + i as u32, &ui::i18n::tr(name), key, true)).collect(),
            ),
            E::group(
                &tr!("menu-object"),
                vec![
                    E::group(
                        &tr!("menu-group"),
                        vec![E::action(GROUP, &tr!("menu-group-selection"), "Ctrl+G", selected && !typing), E::action(UNGROUP, &tr!("menu-ungroup"), "Ctrl+Shift+G", selected && !typing)],
                    ),
                    E::group(
                        &tr!("menu-align"),
                        ALIGNS.iter().enumerate().map(|(i, (name, key, _))| E::action(ALIGN + i as u32, &ui::i18n::tr(name), key, selected && !typing)).collect(),
                    ),
                    E::group(
                        &tr!("menu-distribute"),
                        vec![
                            E::action(DISTRIBUTE_H, &tr!("menu-across"), "Alt+Shift+H", selected && !typing),
                            E::action(DISTRIBUTE_V, &tr!("menu-up-and-down"), "Alt+Shift+V", selected && !typing),
                        ],
                    ),
                    E::action(AUTO_LAYOUT, &tr!("menu-add-auto-layout"), "Shift+A", selected && !typing),
                    E::action(FLIP_H, &tr!("menu-flip-horizontal"), "Shift+H", selected && !typing),
                    E::action(FLIP_V, &tr!("menu-flip-vertical"), "Shift+V", selected && !typing),
                    E::action(HIDE, &tr!("menu-hide-show"), "Ctrl+Shift+H", selected && !typing).line(),
                    E::action(LOCK, &tr!("menu-lock-unlock"), "Ctrl+Shift+L", selected && !typing),
                ],
            ),
            E::group(
                &tr!("menu-text"),
                vec![
                    E::action(BOLD, &tr!("menu-bold"), "Ctrl+B", text),
                    E::action(ITALIC, &tr!("menu-italic"), "Ctrl+I", text),
                    E::action(BIGGER, &tr!("menu-bigger"), "Ctrl+Shift+>", text),
                    E::action(SMALLER, &tr!("menu-smaller"), "Ctrl+Shift+<", text),
                    E::action(TYPOGRAPHY, &tr!("menu-typography"), "", text).line(),
                    E::group(&tr!("menu-insert"), self.insert_entries()).line(),
                    E::action(FILL_PAGES, &tr!("menu-fill-pages"), "", editor::flow::can_link(&self.session.doc)).line(),
                    E::switch(STORY_EDITOR, &tr!("menu-story-editor"), "Ctrl+E", self.story.open),
                ],
            ),
            E::group(
                &tr!("menu-page"),
                vec![
                    E::action(ADD_PAGE, &tr!("menu-add-page-after"), "Ctrl+Shift+N", true),
                    E::action(DUPLICATE_PAGE, &tr!("menu-duplicate-page"), "Ctrl+Shift+D", true),
                    E::action(DELETE_PAGE, &tr!("menu-delete-page"), "", pages > 1),
                    E::switch(FACING, &tr!("menu-facing-pages-spreads"), "", self.session.doc.facing_pages).line(),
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
            let n = MENU_TITLE_IDS.len();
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
                if let Some(text) = menu.typed_value().map(str::to_string) {
                    self.close_main_menu();
                    self.zoom_typed(&text);
                } else if !menu.enter_group() {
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

    /// The zoom button's menu (Step 20c), under its field for any %.
    pub fn zoom_entries(&self) -> Vec<MenuEntry> {
        type E = MenuEntry;
        let mut out = vec![
            E::action(FIT, &tr!("menu-fit-the-page"), "0 / Ctrl+0", true),
            E::action(ACTUAL, &tr!("menu-actual-size"), "Shift+0", true),
            E::action(ZOOM_IN, &tr!("menu-zoom-in"), "Ctrl+=", true),
            E::action(ZOOM_OUT, &tr!("menu-zoom-out"), "Ctrl+-", true),
        ];
        let now = self.viewport.zoom_percent(&self.session.doc).map(f64::round);
        for (i, p) in ZOOM_PERCENTS.iter().enumerate() {
            let e = E::switch(ZOOM_PERCENT + i as u32, &format!("{p:.0}%"), "", now == Some(*p));
            out.push(if i == 0 { e.line() } else { e });
        }
        out.push(E::action(SCREEN_SIZE, &tr!("menu-screen-size"), "", true).line());
        out
    }

    /// Text > Insert (Step 21c): special characters typed at the cursor.
    fn insert_entries(&self) -> Vec<MenuEntry> {
        let typing = self.is_editing_text();
        vec![
            MenuEntry::action(INSERT_PAGE_NUMBER, &tr!("menu-insert-page-number"), "", typing),
            MenuEntry::action(INSERT_PAGE_COUNT, &tr!("menu-insert-page-count"), "", typing),
            MenuEntry::action(START_NEXT, &tr!("menu-next-column"), "Ctrl+Shift+Enter", typing).line(),
            MenuEntry::action(START_NEXT + 1, &tr!("menu-next-frame"), "", typing),
            MenuEntry::action(START_NEXT + 2, &tr!("menu-next-page"), "Ctrl+Enter", typing),
        ]
    }

    /// The right-click menu on the page (Step 21b-2): editing, grouping,
    /// hide/lock, flipping, auto layout, and the master entries (one master
    /// object or a detached copy under the pointer, the page's master).
    pub fn context_entries(&self) -> Vec<MenuEntry> {
        type E = MenuEntry;
        let selected = !self.canvas.tool.selection.ids.is_empty();
        let whole = self.whole_item_selected();
        let typing = self.is_editing_text();
        let edit = selected && !typing;
        let mut out = vec![
            E::action(CUT, &tr!("menu-cut"), "Ctrl+X", selected || typing),
            E::action(COPY, &tr!("menu-copy"), "Ctrl+C", selected || typing || whole),
            E::action(PASTE, &tr!("menu-paste"), "Ctrl+V", true),
            E::action(DUPLICATE, &tr!("menu-duplicate"), "Ctrl+D", edit || whole),
            E::action(DELETE, &tr!("menu-delete"), &tr!("key-delete"), edit || whole),
        ];
        if typing {
            out.push(E::group(&tr!("menu-insert"), self.insert_entries()).line());
            return out;
        }
        out.extend([
            E::action(GROUP, &tr!("menu-group-selection"), "Ctrl+G", edit).line(),
            E::action(UNGROUP, &tr!("menu-ungroup"), "Ctrl+Shift+G", edit),
            E::action(AUTO_LAYOUT, &tr!("menu-add-auto-layout"), "Shift+A", edit),
            E::action(FLIP_H, &tr!("menu-flip-horizontal"), "Shift+H", edit).line(),
            E::action(FLIP_V, &tr!("menu-flip-vertical"), "Shift+V", edit),
            E::action(HIDE, &tr!("menu-hide-show"), "Ctrl+Shift+H", edit).line(),
            E::action(LOCK, &tr!("menu-lock-unlock"), "Ctrl+Shift+L", edit),
        ]);
        let doc = &self.session.doc;
        let Some(target) = self.context.as_ref() else { return out };
        // While a master is edited its sides are the pages: no master entries.
        if doc.editing.is_some() {
            return out;
        }
        let Some(page) = doc.pages.get(target.page) else { return out };
        let mut first = true;
        let mut push = |e: MenuEntry, out: &mut Vec<MenuEntry>| {
            out.push(if first { e.line() } else { e });
            first = false;
        };
        if target.master_object.is_some() {
            push(E::action(CTX_DETACH_OBJECT, &tr!("menu-detach-master"), "", true), &mut out);
        }
        if target.copy.is_some() {
            push(E::action(CTX_BACK_TO_MASTER, &tr!("menu-back-to-master"), "", true), &mut out);
        }
        let mut masters = vec![E::action(CTX_MAKE_MASTER, &tr!("menu-make-master"), "", true)];
        if editor::masters::in_two_page_spread(doc, target.page) {
            masters.push(E::action(CTX_MAKE_SPREAD, &tr!("menu-make-master-spread"), "", true));
        }
        if !doc.masters.is_empty() {
            masters.push(E::switch(CTX_MASTER, &tr!("menu-no-master"), "", page.master.is_none()).line());
            for (i, m) in doc.masters.iter().enumerate() {
                masters.push(E::switch(CTX_MASTER + 1 + i as u32, &m.name, "", page.master == Some(m.id)));
            }
            masters.push(E::action(CTX_DETACH_PAGE, &tr!("menu-detach-page"), "", page.master.is_some()).line());
        }
        push(E::group(&tr!("menu-master-page"), masters), &mut out);
        out
    }

    /// The right button went down on the page: what is under the pointer is
    /// selected as a click would select it (unless it already is), then the
    /// menu opens at the pointer.
    pub fn open_context_menu(&mut self) {
        let (wx, wy) = self.pointer;
        if self.is_editing_text() {
            let tol = self.tolerance();
            if !self.page_point(wx, wy).is_some_and(|at| self.in_edited_text(at, tol)) {
                self.finish_text_edit();
            }
        }
        let mut target = None;
        if !self.is_editing_text() && self.canvas.draw.is_none() {
            if let Some(page) = self.page_for_press(wx, wy) {
                self.switch_page(page);
            }
            if let Some(at) = self.page_point(wx, wy) {
                let tol = self.tolerance();
                let page = self.viewport.page;
                let doc = &self.session.doc;
                // An object a click would select: select it (one click).
                if self.canvas.tool.hover(doc, page, at, tol).is_some() {
                    self.canvas.last_click = None;
                    let keep = (self.canvas.shift, self.canvas.ctrl, self.canvas.alt);
                    (self.canvas.shift, self.canvas.ctrl, self.canvas.alt) = (false, false, false);
                    self.press(false);
                    self.release();
                    (self.canvas.shift, self.canvas.ctrl, self.canvas.alt) = keep;
                    self.canvas.last_click = None;
                }
                let doc = &self.session.doc;
                let own = doc.pages.get(page).and_then(|p| editor::hit::top_most(&p.objects, at.0, at.1, tol));
                let copy = own.filter(|o| o.from_master.is_some_and(|m| doc.pages[page].detached.contains(&m))).map(|o| o.id);
                let master_object = if own.is_none() { editor::masters::master_object_at(doc, page, at, tol) } else { None };
                target = Some(ContextTarget { page, master_object, copy });
            }
        }
        self.context = target;
        self.pages.menu = None;
        self.menu_title_open = None;
        self.main_menu = Some(MainMenu::context(self.mouse, self.context_entries(), self.window_size()));
        self.update_overlay();
        self.redraw();
    }

    /// The master entries of the right-click menu.
    fn context_action(&mut self, id: u32) {
        let Some(target) = self.context.take() else { return };
        let page = target.page;
        let session = &mut self.session;
        let (command, select) = match id {
            CTX_DETACH_OBJECT => match target.master_object.and_then(|m| editor::masters::detach_object(&mut session.doc, page, m)) {
                Some((c, copy)) => (Some(c), Some(copy)),
                None => (None, None),
            },
            CTX_BACK_TO_MASTER => (target.copy.and_then(|c| editor::masters::back_to_master(&session.doc, page, c)), None),
            CTX_MAKE_MASTER => (editor::masters::make_from_page(&mut session.doc, page, false).map(|(c, _)| c), None),
            CTX_MAKE_SPREAD => (editor::masters::make_from_page(&mut session.doc, page, true).map(|(c, _)| c), None),
            CTX_DETACH_PAGE => (editor::masters::detach(&mut session.doc, page), None),
            _ => {
                let master = match id - CTX_MASTER {
                    0 => None,
                    i => match session.doc.masters.get(i as usize - 1) {
                        Some(m) => Some(m.id),
                        None => return,
                    },
                };
                (editor::masters::set_master(&session.doc, page, master), None)
            }
        };
        let Some(command) = command else { return };
        if session.history.execute(&mut session.doc, command).is_ok() {
            self.canvas.tool.clear();
            if let Some(id) = select {
                self.canvas.tool.selection.ids = vec![id];
            }
            self.changed();
        }
        self.update_overlay();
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
            PLACE_IMAGE => self.place_image(),
            SAVE_COPY => self.save_copy(),
            HISTORY => self.toggle_history(),
            EXPORT => self.open_export(),
            PRINT => self.print(),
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
            DELETE if self.whole_item_selected() => self.delete_item(),
            DELETE => self.delete_selection(),
            SELECT_ALL => self.press_shortcut(true, false, false, 'a'),
            FIND => self.open_find(false),
            FIT => {
                self.fit_view();
                self.update_overlay();
            }
            ZOOM_IN => self.zoom_step(true),
            ZOOM_OUT => self.zoom_step(false),
            ACTUAL => self.zoom_to(100.0),
            SCREEN_SIZE => self.open_screen_size(),
            _ if (ZOOM_PERCENT..ZOOM_PERCENT + 4).contains(&id) => self.zoom_to(ZOOM_PERCENTS[(id - ZOOM_PERCENT) as usize]),
            RULERS => self.view_switch(|s| s.show_rulers = !s.show_rulers),
            GUIDES => self.toggle_guides(),
            MARGINS => self.view_switch(|s| s.show_margins = !s.show_margins),
            BLEED => self.view_switch(|s| s.show_bleed = !s.show_bleed),
            LOCK_GUIDES => self.view_switch(|s| s.lock_guides = !s.lock_guides),
            SNAPPING => self.view_switch(|s| s.snapping = !s.snapping),
            CLIP => self.view_switch(|s| s.clip_content = !s.clip_content),
            TAB_RULER => self.toggle_tab_ruler(),
            PANELS => self.toggle_panels(),
            _ if (MEMORY..MEMORY + 4).contains(&id) => {
                use editor::memory::MemoryMode as M;
                self.choose_memory([None, Some(M::Light), Some(M::Balanced), Some(M::Fast)][(id - MEMORY) as usize]);
            }
            GROUP => self.press_shortcut(true, false, false, 'g'),
            UNGROUP => self.press_shortcut(true, true, false, 'g'),
            _ if (ALIGN..ALIGN + 6).contains(&id) => self.press_shortcut(false, false, true, ALIGNS[(id - ALIGN) as usize].2),
            DISTRIBUTE_H => self.press_shortcut(false, true, true, 'h'),
            DISTRIBUTE_V => self.press_shortcut(false, true, true, 'v'),
            AUTO_LAYOUT => self.auto_layout(),
            FLIP_H => self.flip_selection(true),
            FLIP_V => self.flip_selection(false),
            HIDE => self.press_shortcut(true, true, false, 'h'),
            LOCK => self.press_shortcut(true, true, false, 'l'),
            BOLD => self.press_shortcut(true, false, false, 'b'),
            ITALIC => self.press_shortcut(true, false, false, 'i'),
            BIGGER => self.press_shortcut(true, true, false, '>'),
            SMALLER => self.press_shortcut(true, true, false, '<'),
            INSERT_PAGE_NUMBER => self.insert_char(document::text::PAGE_NUMBER),
            FILL_PAGES => self.fill_pages(),
            STORY_EDITOR => self.toggle_story_editor(),
            _ if (START_NEXT..START_NEXT + 3).contains(&id) => self.start_next(editor::flow::BREAKS[(id - START_NEXT) as usize]),
            INSERT_PAGE_COUNT => self.insert_char(document::text::PAGE_COUNT),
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
            _ if (CTX_DETACH_OBJECT..CTX_MASTER + 1000).contains(&id) => self.context_action(id),
            _ => {}
        }
        self.redraw();
    }
}
