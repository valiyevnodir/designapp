//! The left panel of the new window (Step 13c): the pages as small
//! pictures, one per row, with their numbers, and under each page its
//! layers (13c-2; opened with the ▸ next to the number, as decided in
//! Steps 10e/10f). A click on a page goes there and fits it; dragging a
//! page moves it between two others (a blue line shows where);
//! right-click opens the page menu; the panel's right edge can be dragged
//! to make it wider (remembered); Ctrl+\ or Shift+\ hides the side panels.
//! Layer rows: click selects (Shift adds or removes at the same level),
//! double-click renames, dragging moves objects in the stacking order, into
//! or out of groups and frames, or onto another page's picture.

use crate::bars::TOOLBAR_H;
use crate::App;
use document::edit::{Command, Parent};
use document::model::{Document, Id, ObjectKind, Segment};
use editor::layers::{self, Drop, LayerRow};
use std::collections::HashSet;
use std::time::{Duration, Instant};
use ui::{tr, icon, FieldKey, Icon, Label, Menu, MenuItem, TextField, Widgets};
use winit::keyboard::{Key, NamedKey};

/// The panel's title row.
const HEADER_H: f64 = 32.0;
/// Space above each picture, between it and its number, and below.
const ROW_TOP: f64 = 10.0;
const NUMBER_H: f64 = 20.0;
const ROW_BOTTOM: f64 = 2.0;
/// The pictures leave this much room at the panel's sides.
const SIDE: f64 = 24.0;
/// The tallest picture is at most this many times the widest's width.
const TALL: f64 = 1.25;
/// How far the mouse must move before a page or a layer is dragged.
const DRAG_START_PX: f64 = 8.0;
/// The width handle: this close to the panel's edge.
const EDGE_GRAB_PX: f64 = 4.0;
pub const MIN_WIDTH: f64 = 140.0;
pub const MAX_WIDTH: f64 = 420.0;
/// Scrolling the list while something is dragged near its top or bottom.
const EDGE_ZONE_PX: f64 = 40.0;
const EDGE_SPEED_MIN: f64 = 60.0;
const EDGE_SPEED_MAX: f64 = 1400.0;
/// Two-finger scrolling speed in the list (like the canvas).
const TOUCHPAD_SPEED: f64 = 2.0;
const WHEEL_STEP: f64 = 60.0;
/// Layer rows: height, where level 0 starts, indent per level.
const LAYER_H: f64 = 24.0;
const LAYER_LEFT: f64 = 8.0;
const LAYER_INDENT: f64 = 12.0;
/// Drop lines are indented more than the rows, so levels stand out.
const DROP_INDENT: f64 = 18.0;
/// The strip below a page's last row (stepping out of groups).
const BELOW_LAST_PX: f64 = 20.0;
/// Holding dragged layers over a closed page this long opens its layers.
const SPRING: Duration = Duration::from_millis(500);
/// Two clicks on one row this close in time = a double-click (rename).
pub(crate) const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// Page menu entries.
const ADD: u32 = 1;
const DUPLICATE: u32 = 2;
const DELETE: u32 = 3;
/// Master page entries (Step 21): make one, detach, and choose one (no
/// master = `MASTER_NONE`, the masters in order from `MASTER_FIRST`).
const MAKE_MASTER: u32 = 10;
const DETACH_MASTER: u32 = 11;
const MASTER_NONE: u32 = 12;
const MAKE_MASTER_SPREAD: u32 = 13;
const MASTER_FIRST: u32 = 100;
/// Page numbering (Step 21c-2): start again at this page / go on from the
/// page before.
const SECTION_START: u32 = 14;
const SECTION_CONTINUE: u32 = 15;

/// A press on a page picture: maybe the start of a drag.
struct PagePress {
    /// The canvas it is in, and its place there.
    item: usize,
    page: usize,
    start: (f64, f64),
    dragging: bool,
}

/// A press on a layer row: a click, or the start of dragging layers.
struct LayerPress {
    page: usize,
    id: Id,
    start: (f64, f64),
    dragging: bool,
    /// What a drag moves: the selection if the row is in it, else the row.
    ids: Vec<Id>,
    /// The row was already selected at the press (it is selected alone on
    /// release, so several selected rows can be dragged together).
    was_selected: bool,
    shift: bool,
}

/// Where dragged layers would land, as drawn.
enum Mark {
    /// A line between rows, starting at x (the level it drops to).
    Line { x: f64, y: f64 },
    /// A box around a group or frame row (into it).
    Box([f64; 4]),
    /// A frame around a page picture (onto that page).
    Page(usize),
}

#[derive(Default)]
pub struct PagesPanel {
    /// How far the list is scrolled down (window pixels).
    pub(crate) scroll: f64,
    /// A press on a master row (Step 21b), and the master a menu is for.
    pub(crate) master_press: Option<crate::masters_panel::MasterPress>,
    pub(crate) menu_master: Option<Id>,
    /// The current page and list scroll before a master was opened (Esc
    /// goes back there).
    pub(crate) before_master: Option<(usize, f64)>,
    press: Option<PagePress>,
    layer_press: Option<LayerPress>,
    /// Dragging the panel's edge: where it started and the width then.
    resizing: Option<(f64, f64)>,
    /// The page list has the keyboard (Delete deletes the current page).
    pub focused: bool,
    /// The right-click menu, open.
    pub menu: Option<Menu>,
    /// The current page the list last showed (to scroll to a new one).
    pub(crate) shown_current: Option<usize>,
    /// Edge scrolling while dragging: when the list last moved.
    edge_last: Option<Instant>,
    /// The panel width the canvas was last laid out for.
    pub applied_width: Option<f64>,
    /// Pages whose layers are open, and open groups and frames (not saved).
    pub(crate) open_pages: HashSet<Id>,
    /// Canvases whose pages are listed.
    pub(crate) open_items: HashSet<Id>,
    /// What was opened with its arrow: it stays open until it is closed
    /// that way. Everything else opens and closes with the selection.
    by_hand: HashSet<Id>,
    last_place: Option<usize>,
    /// The scrollbar is dragged: the mouse and the scroll at the press.
    bar_drag: Option<(f64, f64)>,
    /// The loose object the list last scrolled to.
    shown_loose: Option<Id>,
    open_groups: HashSet<Id>,
    /// The selection and current page the open state last followed.
    pub(crate) last_selection: Vec<Id>,
    layers_current: Option<usize>,
    /// The last click on a layer row (for double-clicks).
    pub(crate) last_row_click: Option<(Instant, Id)>,
    /// A layer being renamed, and its field.
    pub(crate) rename: Option<(Id, TextField)>,
    /// The active item being renamed (`crate::items`).
    pub(crate) item_rename: Option<TextField>,
    /// Dragged layers held over a closed page picture: which, since when.
    spring: Option<(usize, Instant)>,
    /// The mouse is over this layer row (its object's blue box shows).
    hovered_row: Option<Id>,
}

/// One layer row (window pixels).
pub(crate) struct Line {
    row: LayerRow,
    rect: [f64; 4],
    /// The ▸ that opens a group or frame.
    chevron: Option<[f64; 4]>,
    /// Where the type icon and the name start.
    icon_x: f64,
    text_x: f64,
}

/// One page's part of the list (window pixels).
struct Row {
    /// The whole block: picture, number and the open layers.
    row: [f64; 4],
    picture: [f64; 4],
    /// The picture and its number (clicks there are page clicks).
    page_area: [f64; 4],
    /// The ▸ next to the number, and where the number starts.
    toggle: [f64; 4],
    number_x: f64,
    lines: Vec<Line>,
    /// "No objects", for an open page without objects.
    empty: Option<[f64; 4]>,
}

/// What a point of the panel is on.
enum Hit {
    Toggle(usize),
    Page(usize),
    Chevron(Id),
    Layer(usize, Id),
    /// The eye / lock at a layer row's end (Step 17a).
    Switch(Id, editor::layers::Switch),
    /// Step 21b: the Masters title (folds), its "+", a master's name, a
    /// master's side picture (0 = left or the only one), a page waiting
    /// while a master is edited.
    MastersFold,
    MasterAdd,
    MasterName(Id),
    MasterSide(Id, usize),
    Waiting(usize),
    /// The canvas's "+", and an item's row.
    ItemAdd,
    Item(usize),
    /// The ▸ of an item, its "Pages" + and one of its pages (of an item that
    /// is not the active one).
    ItemToggle(usize),
    PageAdd(usize),
    ItemPage(usize, usize),
    /// A loose object's row (or its ▸, or its eye or lock).
    Loose(Id),
}

/// Where a dragged page would land: before page `at` of a canvas, shown as a
/// line (at this height) or a box around the canvas's row.
struct PageDrop {
    item: usize,
    at: usize,
    line: Option<f64>,
    row: Option<[f64; 4]>,
}

/// Where a canvas's name starts in its row, and the "Pages" line's text.
const ITEM_TEXT: f64 = 46.0;

/// The fold key of the Masters part (in `Settings::folded_sections`).
pub(crate) const MASTERS_FOLD: &str = "masters";
/// A master's name line.
const NAME_H: f64 = 24.0;
/// A master spread side by side must be at least this part of the
/// panel's picture width tall, else its sides go one under the other.
const SHORTEST_SPREAD: f64 = 0.4;

/// The whole list as laid out (window pixels).
pub(crate) struct ListLayout {
    rows: Vec<Row>,
    pub(crate) extras: Vec<Extra>,
    total: f64,
}

/// The parts of the list that are not the pages (Step 21b).
pub(crate) enum Extra {
    MastersTitle { row: [f64; 4], fold: [f64; 4], add: [f64; 4] },
    MasterName { id: Id, row: [f64; 4] },
    MasterSide { id: Id, side: usize, page: Id, picture: [f64; 4], area: [f64; 4] },
    /// The tint behind all the masters.
    MastersBack { rect: [f64; 4] },
    PagesTitle { row: [f64; 4], add: [f64; 4] },
    /// An item of the canvas; when it is open, its "Pages" line and its
    /// pages follow.
    Item { index: usize, row: [f64; 4], chevron: [f64; 4], open: bool },
    PagesHead { index: usize, row: [f64; 4], add: [f64; 4] },
    ItemPage { index: usize, number: usize, page: Id, picture: [f64; 4], area: [f64; 4] },
    /// A row of a loose object (or of something inside it).
    Loose(Line),
    Waiting { index: usize, page: Id, picture: [f64; 4], area: [f64; 4] },
}

/// Width of the eye and lock buttons at a layer row's end.
const SWITCH_W: f64 = 18.0;

/// Where a layer row's eye (rightmost) and lock sit.
fn switch_rects(rect: &[f64; 4], width: f64) -> [(editor::layers::Switch, [f64; 4]); 2] {
    let r = width - 8.0;
    [
        (editor::layers::Switch::Hidden, [r - SWITCH_W, rect[1], r, rect[3]]),
        (editor::layers::Switch::Locked, [r - 2.0 * SWITCH_W, rect[1], r - SWITCH_W, rect[3]]),
    ]
}

/// An arrow was clicked: what was open closes, what was closed opens and
/// stays open.
fn toggle_by_hand(open: &mut HashSet<Id>, by_hand: &mut HashSet<Id>, id: Id) {
    if open.remove(&id) {
        by_hand.remove(&id);
    } else {
        open.insert(id);
        by_hand.insert(id);
    }
}

fn inside(r: &[f64; 4], p: (f64, f64)) -> bool {
    p.0 >= r[0] && p.0 < r[2] && p.1 >= r[1] && p.1 < r[3]
}

/// The type icon of an object (Lucide).
fn kind_icon(kind: &ObjectKind) -> char {
    icon(match kind {
        // A rectangle filled with a picture is a picture (like Figma's layers).
        ObjectKind::Rect(r) if r.style.image.is_some() => Icon::Image,
        ObjectKind::Rect(_) => Icon::Square,
        ObjectKind::Ellipse(_) => Icon::Circle,
        ObjectKind::Path(p) if p.segments.iter().any(|s| matches!(s, Segment::Close)) => Icon::Pentagon,
        ObjectKind::Path(_) => Icon::Slash,
        ObjectKind::Group(_) => Icon::Group,
        ObjectKind::Frame(f) if f.layout.is_some() => Icon::Columns3,
        ObjectKind::Frame(_) => Icon::Frame,
        ObjectKind::Text(_) => Icon::Type,
    })
}

/// `text` cut with "…" to fit `width` pixels.
pub(crate) fn fitted(text: &str, width: f64) -> String {
    if ui::label_width(text) <= width {
        return text.to_string();
    }
    let mut chars: Vec<char> = text.chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let t: String = chars.iter().collect::<String>() + "\u{2026}";
        if ui::label_width(&t) <= width {
            return t;
        }
    }
    String::new()
}

impl App {
    /// The left panel's width (0 when the panels are hidden).
    pub fn left_width(&self) -> f64 {
        if self.settings.panels_hidden {
            0.0
        } else {
            self.settings.left_panel_width.clamp(MIN_WIDTH, MAX_WIDTH)
        }
    }

    /// One picture scale for all pages, so their sizes compare: the largest
    /// page fits the panel's width (and is never taller than 1.25 times it).
    fn thumb_scale(&self) -> f64 {
        let doc = &self.session.doc;
        let box_w = (self.left_width() - 2.0 * SIDE).max(20.0);
        let pages = || doc.items().filter(|(i, ..)| !i.loose).flat_map(|(_, pages, _)| pages).chain(doc.editing.iter().flat_map(|_| &doc.pages));
        let max_w = pages().map(|p| p.width.to_pt()).fold(1.0, f64::max);
        let max_h = pages().map(|p| p.height.to_pt()).fold(1.0, f64::max);
        (box_w / max_w).min(box_w * TALL / max_h)
    }

    /// The list's top and bottom (window pixels).
    fn list_area(&self) -> (f64, f64) {
        let (_, h) = self.window_size();
        (TOOLBAR_H, h)
    }

    /// The list's top and bottom (for the Masters part).
    pub(crate) fn list_top_bottom(&self) -> (f64, f64) {
        self.list_area()
    }

    /// The page whose picture is under a window point.
    pub(crate) fn page_picture_at(&self, p: (f64, f64)) -> Option<usize> {
        match self.hit(p) {
            Some(Hit::Page(i)) => Some(i),
            _ => None,
        }
    }

    /// A page picture's rectangle (window pixels).
    pub(crate) fn page_picture_rect(&self, page: usize) -> Option<[f64; 4]> {
        self.page_rows().0.get(page).map(|r| r.picture)
    }

    /// The label under a page picture: its number, or while a master is
    /// edited which side it is.
    fn page_label(&self, i: usize) -> String {
        let doc = &self.session.doc;
        let Some(e) = &doc.editing else { return place_and_number(&doc.pages, i) };
        if doc.master(e.master).is_some_and(|m| m.one_page) {
            return String::new();
        }
        match document::pages::side(doc, i) {
            document::pages::Side::Left => tr!("master-left"),
            document::pages::Side::Right => tr!("master-right"),
            // One side: the master's name above says it all.
            document::pages::Side::Single => String::new(),
        }
    }

    /// Where every page and layer row is now (scrolled), and the list's full height.
    fn page_rows(&self) -> (Vec<Row>, f64) {
        let layout = self.list_layout();
        (layout.rows, layout.total)
    }

    /// The whole list (Step 21b): the "Masters" title, each master's name
    /// with its side pictures (while it is edited its sides are the pages,
    /// with their layers), the "Pages" title and the pages (while a master
    /// is edited, small pictures of the pages waiting).
    pub(crate) fn list_layout(&self) -> ListLayout {
        let scale = self.thumb_scale();
        let width = self.left_width();
        let (top, _) = self.list_area();
        let doc = &self.session.doc;
        let editing = doc.editing.as_ref().map(|e| e.master);
        let folded = editing.is_none() && self.settings.folded_sections.iter().any(|s| s == MASTERS_FOLD);
        let mut y = top - self.pages.scroll;
        let mut rows = Vec::new();
        let mut extras = Vec::new();
        // A small picture with a label under it (masters' sides, waiting pages).
        let thumb = |w: f64, h: f64, y: f64, label: bool| {
            let (w, h) = ((w * scale).round().max(4.0), (h * scale).round().max(4.0));
            let x = ((width - w) / 2.0).round();
            let picture = [x, y + ROW_TOP, x + w, y + ROW_TOP + h];
            let end = picture[3] + if label { NUMBER_H } else { 4.0 } + ROW_BOTTOM;
            (picture, [0.0, y, width, end])
        };
        let title = |y: f64| [0.0, y, width, y + HEADER_H];
        let row = title(y);
        extras.push(Extra::MastersTitle { row, fold: [0.0, y, width - 40.0, y + HEADER_H], add: [width - 34.0, y + 3.0, width - 8.0, y + HEADER_H - 3.0] });
        y += HEADER_H;
        if !folded {
            let tint_top = y;
            let box_w = width - 2.0 * SIDE;
            for m in &doc.masters {
                extras.push(Extra::MasterName { id: m.id, row: [0.0, y, width, y + NAME_H] });
                y += NAME_H;
                if editing == Some(m.id) {
                    for (i, page) in doc.pages.iter().enumerate() {
                        let r = self.page_row(i, page, y, scale, width);
                        y = r.row[3];
                        rows.push(r);
                    }
                    continue;
                }
                // One spread picture (owner, 21 Dec): the two sides side by
                // side, as wide as the panel allows; one under the other only
                // when side by side would be too short to see.
                let sides: Vec<&document::model::Page> = m.shown_sides(doc.facing_pages);
                let spread_w: f64 = sides.iter().map(|p| p.width.to_pt()).sum();
                let spread_h = sides.iter().map(|p| p.height.to_pt()).fold(0.0, f64::max);
                let s = scale.min(box_w / spread_w);
                let beside = sides.len() == 1 || spread_h * s >= SHORTEST_SPREAD * box_w;
                if beside {
                    let total = (spread_w * s).round();
                    let mut x = ((width - total) / 2.0).round();
                    let top = y + ROW_TOP;
                    let bottom = top + (spread_h * s).round().max(4.0);
                    for (side, page) in sides.iter().enumerate() {
                        let w = (page.width.to_pt() * s).round().max(4.0);
                        let h = (page.height.to_pt() * s).round().max(4.0);
                        let picture = [x, bottom - h, x + w, bottom];
                        let area = [if side == 0 { 0.0 } else { x }, y, if side + 1 == sides.len() { width } else { x + w }, bottom + ROW_TOP];
                        extras.push(Extra::MasterSide { id: m.id, side, page: page.id, picture, area });
                        x += w;
                    }
                    y = bottom + ROW_TOP;
                } else {
                    // One under the other, touching, like one spread folded
                    // across (owner, 21 Dec): only the thin line between them.
                    let mut top = y + ROW_TOP;
                    for (side, page) in sides.iter().enumerate() {
                        let w = (page.width.to_pt() * scale).round().max(4.0);
                        let h = (page.height.to_pt() * scale).round().max(4.0);
                        let x = ((width - w) / 2.0).round();
                        let picture = [x, top, x + w, top + h];
                        let area = [0.0, if side == 0 { y } else { top }, width, top + h + if side + 1 == sides.len() { ROW_TOP } else { 0.0 }];
                        extras.push(Extra::MasterSide { id: m.id, side, page: page.id, picture, area });
                        top += h;
                    }
                    y = top + ROW_TOP;
                }
            }
            if !doc.masters.is_empty() {
                extras.push(Extra::MastersBack { rect: [0.0, tint_top, width - 1.0, y] });
            }
        }
        extras.push(Extra::PagesTitle { row: title(y), add: [width - 34.0, y + 3.0, width - 8.0, y + HEADER_H - 3.0] });
        y += HEADER_H;
        use document::items::Top;
        for entry in document::items::top_level(doc) {
            let index = match entry {
                Top::Item(index) if self.copying_item() && index + 1 == doc.item_count() => continue,
                Top::Item(index) => index,
                Top::Loose(id) => {
                    let object = doc.items().filter(|(i, ..)| i.loose).flat_map(|(_, pages, _)| &pages[0].objects).find(|o| o.id == id);
                    for line in object.map_or(Vec::new(), |o| self.lines_of(std::slice::from_ref(o), y, width)) {
                        y = line.rect[3];
                        extras.push(Extra::Loose(line));
                    }
                    continue;
                }
            };
            let Some((info, pages, _)) = doc.items().nth(index) else { continue };
            // (The one being worked in opens by itself the first time.)
            let open = self.pages.open_items.contains(&info.id);
            extras.push(Extra::Item { index, row: [0.0, y, width, y + NAME_H], chevron: [4.0, y, 24.0, y + NAME_H], open });
            y += NAME_H;
            if !open {
                continue;
            }
            extras.push(Extra::PagesHead { index, row: [0.0, y, width, y + NAME_H], add: [width - 34.0, y, width - 8.0, y + NAME_H] });
            y += NAME_H;
            if index != doc.place {
                for (number, page) in pages.iter().enumerate() {
                    let (picture, area) = thumb(page.width.to_pt(), page.height.to_pt(), y, true);
                    extras.push(Extra::ItemPage { index, number, page: page.id, picture, area });
                    y = area[3];
                }
            } else if let Some(e) = &doc.editing {
                for (index, page) in e.pages.iter().enumerate() {
                    let (picture, area) = thumb(page.width.to_pt(), page.height.to_pt(), y, true);
                    extras.push(Extra::Waiting { index, page: page.id, picture, area });
                    y = area[3];
                }
            } else {
                for (i, page) in doc.pages.iter().enumerate() {
                    let r = self.page_row(i, page, y, scale, width);
                    y = r.row[3];
                    rows.push(r);
                }
            }
        }
        let total = y + self.pages.scroll - top + ROW_TOP;
        ListLayout { rows, extras, total }
    }

    /// The layer rows of some objects, from `y` down.
    fn lines_of(&self, objects: &[document::model::Object], mut y: f64, width: f64) -> Vec<Line> {
        let page = document::model::Page::blank(Id::default(), document::model::Size::a4(), objects.to_vec());
        let rows = layers::rows(&page, &self.pages.open_groups, &self.canvas.tool.selection.ids);
        rows.into_iter()
            .map(|row| {
                let x = LAYER_LEFT + LAYER_INDENT * row.depth as f64;
                let rect = [0.0, y, width, y + LAYER_H];
                y += LAYER_H;
                Line { rect, chevron: row.has_children.then_some([x, rect[1], x + 16.0, rect[3]]), icon_x: x + 16.0, text_x: x + 16.0 + 20.0, row }
            })
            .collect()
    }

    /// One page's part of the list, starting at `y`.
    fn page_row(&self, i: usize, page: &document::model::Page, y: f64, scale: f64, width: f64) -> Row {
        let selected = &self.canvas.tool.selection.ids;
        let (w, h) = ((page.width.to_pt() * scale).round().max(4.0), (page.height.to_pt() * scale).round().max(4.0));
        let x = ((width - w) / 2.0).round();
        let picture = [x, y + ROW_TOP, x + w, y + ROW_TOP + h];
        let number_top = picture[3];
        let number_w = ui::label_width(&self.page_label(i));
        let group_x = ((width - (14.0 + 4.0 + number_w)) / 2.0).round();
        let toggle = [group_x - 6.0, number_top, group_x + 16.0, number_top + NUMBER_H];
        let page_area = [0.0, y, width, number_top + NUMBER_H];
        let mut ly = number_top + NUMBER_H;
        let mut lines = Vec::new();
        let mut empty = None;
        if self.pages.open_pages.contains(&page.id) {
            for row in layers::rows(page, &self.pages.open_groups, selected) {
                let x = LAYER_LEFT + LAYER_INDENT * row.depth as f64;
                let chevron = row.has_children.then_some([x, ly, x + 16.0, ly + LAYER_H]);
                lines.push(Line { rect: [0.0, ly, width, ly + LAYER_H], chevron, icon_x: x + 16.0, text_x: x + 16.0 + 20.0, row });
                ly += LAYER_H;
            }
            if lines.is_empty() {
                empty = Some([0.0, ly, width, ly + LAYER_H]);
                ly += LAYER_H;
            }
            ly += 4.0;
        }
        let end = ly + ROW_BOTTOM;
        Row { row: [0.0, y, width, end], picture, page_area, toggle, number_x: group_x + 18.0, lines, empty }
    }

    pub(crate) fn clamp_page_scroll(&mut self) {
        let (top, bottom) = self.list_area();
        let (_, total) = self.page_rows();
        self.pages.scroll = self.pages.scroll.clamp(0.0, (total - (bottom - top)).max(0.0));
    }

    /// Is a window point on the left panel (or on its width handle)?
    pub fn on_left_panel(&self, p: (f64, f64)) -> bool {
        let w = self.left_width();
        w > 0.0 && p.1 >= TOOLBAR_H && p.0 < w + EDGE_GRAB_PX
    }

    fn on_width_handle(&self, p: (f64, f64)) -> bool {
        let w = self.left_width();
        w > 0.0 && p.1 >= TOOLBAR_H && (p.0 - w).abs() <= EDGE_GRAB_PX
    }

    /// What a window point of the list is on.
    fn hit(&self, p: (f64, f64)) -> Option<Hit> {
        let (top, bottom) = self.list_area();
        if p.1 < top || p.1 >= bottom {
            return None;
        }
        let ListLayout { rows, extras, .. } = self.list_layout();
        for e in &extras {
            match *e {
                Extra::MastersTitle { add, fold, .. } => {
                    if inside(&add, p) {
                        return Some(Hit::MasterAdd);
                    }
                    if inside(&fold, p) {
                        return Some(Hit::MastersFold);
                    }
                }
                Extra::MasterName { id, row } if inside(&row, p) => return Some(Hit::MasterName(id)),
                Extra::MasterSide { id, side, area, .. } if inside(&area, p) => return Some(Hit::MasterSide(id, side)),
                Extra::Waiting { index, area, .. } if inside(&area, p) => return Some(Hit::Waiting(index)),
                Extra::PagesTitle { add, .. } if inside(&add, p) => return Some(Hit::ItemAdd),
                Extra::Item { index, chevron, .. } if inside(&chevron, p) => return Some(Hit::ItemToggle(index)),
                Extra::Item { index, row, .. } if inside(&row, p) => return Some(Hit::Item(index)),
                Extra::PagesHead { index, add, .. } if inside(&add, p) => return Some(Hit::PageAdd(index)),
                Extra::ItemPage { index, number, area, .. } if inside(&area, p) => return Some(Hit::ItemPage(index, number)),
                Extra::Loose(ref line) if inside(&line.rect, p) => {
                    if line.chevron.is_some_and(|c| inside(&c, p)) {
                        return Some(Hit::Chevron(line.row.id));
                    }
                    let switch = switch_rects(&line.rect, self.left_width()).into_iter().find(|(_, r)| inside(r, p));
                    return Some(switch.map_or(Hit::Loose(line.row.id), |(s, _)| Hit::Switch(line.row.id, s)));
                }
                _ => {}
            }
        }
        for (i, r) in rows.iter().enumerate() {
            if inside(&r.toggle, p) {
                return Some(Hit::Toggle(i));
            }
            if inside(&r.page_area, p) {
                return Some(Hit::Page(i));
            }
            for line in &r.lines {
                if line.chevron.is_some_and(|c| inside(&c, p)) {
                    return Some(Hit::Chevron(line.row.id));
                }
                if inside(&line.rect, p) {
                    for (switch, rect) in switch_rects(&line.rect, self.left_width()) {
                        if inside(&rect, p) {
                            return Some(Hit::Switch(line.row.id, switch));
                        }
                    }
                    return Some(Hit::Layer(i, line.row.id));
                }
            }
        }
        None
    }

    /// Where a dragged page would land with the mouse at this height: beside
    /// the page picture there, or (a canvas's row) after its last page.
    /// None: where it is already.
    fn page_drop(&self, press: &PagePress, y: f64) -> Option<PageDrop> {
        let doc = &self.session.doc;
        if doc.editing.is_some() {
            return None;
        }
        let ListLayout { rows, extras, .. } = self.list_layout();
        // Every page in the list: its canvas, place, block and picture.
        let mut blocks: Vec<(usize, usize, [f64; 4], [f64; 4])> = rows.iter().enumerate().map(|(i, r)| (doc.place, i, r.row, r.picture)).collect();
        for e in &extras {
            match *e {
                Extra::Item { index, row, .. } if index != press.item && y >= row[1] && y < row[3] => {
                    let at = doc.items().nth(index)?.1.len();
                    return Some(PageDrop { item: index, at, line: None, row: Some(row) });
                }
                Extra::PagesHead { index, row, .. } if y >= row[1] && y < row[3] => {
                    let stays = index == press.item && press.page == 0;
                    return (!stays).then_some(PageDrop { item: index, at: 0, line: Some(row[3] + ROW_TOP / 2.0), row: None });
                }
                Extra::ItemPage { index, number, picture, area, .. } => blocks.push((index, number, area, picture)),
                _ => {}
            }
        }
        // The page there, else the last one above.
        blocks.sort_by(|a, b| a.2[1].total_cmp(&b.2[1]));
        let &(item, number, row, picture) = blocks.iter().rev().find(|b| b.2[1] <= y).or(blocks.first())?;
        let below = y > (picture[1] + picture[3]) / 2.0;
        let at = number + below as usize;
        let stays = item == press.item && (at == press.page || at == press.page + 1);
        (!stays).then_some(PageDrop { item, at, line: Some(if below { row[3] } else { row[1] } + ROW_TOP / 2.0), row: None })
    }

    /// Something holds the panel (a page or layer drag, the width handle).
    pub fn panel_holding(&self) -> bool {
        if self.pages.master_press.is_some() || self.pages.bar_drag.is_some() {
            return true;
        }
        self.pages.press.is_some() || self.pages.layer_press.is_some() || self.pages.resizing.is_some()
    }

    fn panel_dragging(&self) -> bool {
        self.pages.press.as_ref().is_some_and(|d| d.dragging) || self.pages.layer_press.as_ref().is_some_and(|d| d.dragging)
    }

    /// The pointer shape over the panel.
    pub fn panel_cursor(&self, p: (f64, f64)) -> winit::cursor::CursorIcon {
        use winit::cursor::CursorIcon;
        if self.pages.resizing.is_some() || self.on_width_handle(p) {
            CursorIcon::ColResize
        } else if self.panel_dragging() {
            CursorIcon::Grabbing
        } else {
            CursorIcon::Default
        }
    }

    /// Before drawing: which pages' layers are open. Going to another page
    /// closes the others (except when the selection itself moved there:
    /// then both stay open); a new selection opens its page's layers and
    /// the groups around it.
    pub fn sync_layers_open(&mut self) {
        let doc = &self.session.doc;
        let selected = self.canvas.tool.selection.ids.clone();
        let current = self.viewport.page;
        let p = &mut self.pages;
        if p.last_place != Some(doc.place) {
            p.last_place = Some(doc.place);
            // The canvas worked in opens; the others close again.
            p.open_items.retain(|id| p.by_hand.contains(id));
            p.open_items.insert(doc.item.id);
        }
        let selection_changed = p.last_selection != selected;
        if p.layers_current != Some(current) {
            p.layers_current = Some(current);
            let current_id = doc.pages.get(current).map(|pg| pg.id);
            if selection_changed || selected.is_empty() {
                p.open_pages.retain(|id| Some(*id) == current_id || p.by_hand.contains(id));
            } else {
                p.open_pages.extend(current_id);
            }
        }
        if selection_changed {
            p.last_selection = selected.clone();
            // Groups and frames opened for an earlier selection close.
            p.open_groups.retain(|id| p.by_hand.contains(id));
            if let Some(page) = selected.first().and_then(|id| document::pages::page_of_object(doc, *id)) {
                p.open_pages.insert(doc.pages[page].id);
                for id in &selected {
                    p.open_groups.extend(layers::ancestors(doc, *id));
                }
            }
        }
    }

    // --- The mouse ---------------------------------------------------------------

    /// A press on the panel (window point): `right` = the right button.
    pub fn panel_press(&mut self, p: (f64, f64), right: bool) {
        self.finish_text_edit();
        if !right && self.on_width_handle(p) {
            self.pages.resizing = Some((p.0, self.left_width()));
            return;
        }
        // The scrollbar: its thumb is dragged; a click beside it goes there.
        if let Some((track, thumb)) = self.scrollbar().filter(|(t, _)| !right && p.0 >= t[0] - 2.0 && p.0 <= t[2] + 1.0) {
            if !(p.1 >= thumb[1] && p.1 < thumb[3]) {
                let total = self.list_layout().total;
                let middle = (thumb[3] - thumb[1]) / 2.0;
                let room = (track[3] - track[1] - 2.0 * middle).max(1.0);
                self.pages.scroll = (p.1 - track[1] - middle) / room * (total - (track[3] - track[1]));
                self.clamp_page_scroll();
            }
            self.pages.bar_drag = Some((p.1, self.pages.scroll));
            self.redraw();
            return;
        }
        // A rename in progress: a click in its field places the cursor; a
        // click anywhere else applies it first.
        if let Some(field) = self.rename_field_rect() {
            if inside(&field, p) && !right {
                let shift = self.canvas.shift;
                if let Some((_, f)) = self.pages.rename.as_mut() {
                    f.click(p.0 - field[0] - ui::FIELD_PAD, shift);
                }
                self.redraw();
                return;
            }
            self.apply_rename();
        }
        if let Some(field) = self.item_rename_rect() {
            if inside(&field, p) && !right {
                let shift = self.canvas.shift;
                if let Some(f) = self.pages.item_rename.as_mut() {
                    f.click(p.0 - field[0] - ui::FIELD_PAD, shift);
                }
                self.redraw();
                return;
            }
            self.apply_rename();
        }
        let editing = self.session.doc.editing.is_some();
        let hit = self.hit(p);
        match hit {
            // While a master is edited its sides (shown as pages) open the
            // master's own menu.
            Some(Hit::Page(_) | Hit::Toggle(_)) if right && editing => {
                if let Some(id) = self.session.doc.editing.as_ref().map(|e| e.master) {
                    self.masters_press(p, id, None, true);
                }
            }
            Some(Hit::Page(page) | Hit::Toggle(page)) if right => {
                // The page becomes current, then its menu opens.
                self.pages.focused = true;
                self.go_to_page_from_list(page, false);
                let last = self.session.doc.pages.len() > 1;
                let items = vec![
                    MenuItem { id: ADD, label: tr!("menu-add-page-after"), shortcut: "Ctrl+Shift+N".into(), enabled: true, picture: None },
                    MenuItem { id: DUPLICATE, label: tr!("menu-duplicate-page"), shortcut: "Ctrl+Shift+D".into(), enabled: true, picture: None },
                    MenuItem { id: DELETE, label: tr!("menu-delete-page"), shortcut: tr!("key-delete"), enabled: last, picture: None },
                ];
                let numbered = self.session.doc.pages.get(page).is_some_and(|pg| pg.section.is_some());
                let section = if numbered {
                    MenuItem { id: SECTION_CONTINUE, label: tr!("menu-continue-numbering"), shortcut: String::new(), enabled: true, picture: None }
                } else {
                    MenuItem { id: SECTION_START, label: tr!("menu-start-numbering"), shortcut: String::new(), enabled: true, picture: None }
                };
                let items = items.into_iter().chain([section]).chain(self.master_menu_items(page)).collect();
                self.pages.menu = Some(Menu::new(p, items, self.window_size()));
            }
            // A master's name or picture: its menu (right) or open/drag (left).
            Some(Hit::MasterName(id)) => self.masters_press(p, id, None, right),
            Some(Hit::MasterSide(id, side)) => self.masters_press(p, id, Some(side), right),
            Some(Hit::Item(index)) if right => self.open_item_menu(index, p),
            Some(Hit::Item(index)) => {
                self.pages.focused = false;
                let id = self.session.doc.items().nth(index).map_or(Id::default(), |(i, ..)| i.id);
                if self.second_click(id) {
                    self.open_item(index);
                    self.start_item_rename();
                    return;
                }
                self.open_item(index);
            }
            Some(Hit::ItemToggle(index)) if !right => {
                let id = self.session.doc.items().nth(index).map(|(i, ..)| i.id);
                if let Some(id) = id {
                    toggle_by_hand(&mut self.pages.open_items, &mut self.pages.by_hand, id);
                    self.clamp_page_scroll();
                }
            }
            Some(Hit::PageAdd(index)) if !right => {
                self.add_page_to(index);
            }
            Some(Hit::ItemPage(item, page)) if !right => {
                self.pages.focused = true;
                self.pages.press = Some(PagePress { item, page, start: p, dragging: false });
            }
            Some(Hit::Loose(id)) if !right => {
                self.pages.focused = false;
                let twice = self.second_click(id);
                let shift = self.canvas.shift;
                let was_selected = self.canvas.tool.selection.ids.contains(&id);
                if !was_selected {
                    self.select_loose(id, shift);
                }
                if twice {
                    self.start_rename(id);
                    return;
                }
                let ids = if self.canvas.tool.selection.ids.contains(&id) { self.canvas.tool.selection.ids.clone() } else { vec![id] };
                self.pages.layer_press = Some(LayerPress { page: 0, id, start: p, dragging: false, ids, was_selected, shift });
            }
            Some(Hit::ItemAdd) if !right => self.add_item(),
            _ if right => {}
            Some(Hit::Toggle(page)) => {
                self.pages.focused = true;
                if let Some(id) = self.session.doc.pages.get(page).map(|pg| pg.id) {
                    toggle_by_hand(&mut self.pages.open_pages, &mut self.pages.by_hand, id);
                }
            }
            Some(Hit::Page(page)) => {
                self.pages.focused = true;
                self.pages.press = Some(PagePress { item: self.session.doc.place, page, start: p, dragging: false });
            }
            Some(Hit::Switch(id, switch)) => {
                // Hide/show or lock/unlock that row's object (one undo step).
                self.pages.focused = false;
                if self.session.doc.find_object(id).is_none() {
                    // (A loose object while another canvas is worked in.)
                    self.select_loose(id, false);
                }
                self.toggle_layers(&[id], switch);
            }
            Some(Hit::Chevron(id)) => {
                toggle_by_hand(&mut self.pages.open_groups, &mut self.pages.by_hand, id);
            }
            Some(Hit::Layer(page, id)) => {
                self.pages.focused = false;
                if self.second_click(id) {
                    self.start_rename(id);
                    return;
                }
                let shift = self.canvas.shift;
                let was_selected = self.canvas.tool.selection.ids.contains(&id);
                if !was_selected {
                    self.select_from_list(page, id, shift);
                }
                let ids = if self.canvas.tool.selection.ids.contains(&id) { self.canvas.tool.selection.ids.clone() } else { vec![id] };
                self.pages.layer_press = Some(LayerPress { page, id, start: p, dragging: false, ids, was_selected, shift });
            }
            Some(Hit::MastersFold) if !right => {
                // While a master is open, folding the masters also closes it
                // (back to the page that was current before), and the list
                // keeps the pages where they were.
                let pages_top = |app: &Self| {
                    app.list_layout().extras.iter().find_map(|e| match e {
                        Extra::PagesTitle { row, .. } => Some(row[1]),
                        _ => None,
                    })
                };
                let editing = self.session.doc.editing.is_some();
                if editing {
                    self.end_master_edit();
                }
                let before = pages_top(self);
                let folded = &mut self.settings.folded_sections;
                match folded.iter().position(|s| s == MASTERS_FOLD) {
                    Some(i) if !editing => {
                        folded.remove(i);
                    }
                    Some(_) => {}
                    None => folded.push(MASTERS_FOLD.to_string()),
                }
                if let Err(e) = self.settings.save() {
                    eprintln!("Could not save the settings: {e}");
                }
                if editing {
                    if let (Some(a), Some(b)) = (before, pages_top(self)) {
                        self.pages.scroll += b - a;
                    }
                }
                self.clamp_page_scroll();
            }
            Some(Hit::MasterAdd) if !right => self.add_master(),
            Some(Hit::Waiting(index)) if !right => {
                // A click on a page: back from the master to that page.
                self.end_master_edit();
                self.go_to_page_from_list(index, true);
            }
            None => self.pages.focused = true,
            _ => {}
        }
        self.update_overlay();
    }

    /// The mouse moved over the panel, or while the panel holds it.
    pub fn panel_moved(&mut self, p: (f64, f64)) {
        if let Some((start_x, start_w)) = self.pages.resizing {
            self.settings.left_panel_width = (start_w + p.0 - start_x).clamp(MIN_WIDTH, MAX_WIDTH);
            self.canvas_area_changed();
            return;
        }
        if self.pages.bar_drag.is_some() {
            self.drag_scrollbar(p.1);
            return;
        }
        if self.pages.master_press.is_some() {
            self.masters_moved(p);
            return;
        }
        if let Some(press) = self.pages.press.as_mut() {
            if !press.dragging && (p.0 - press.start.0).hypot(p.1 - press.start.1) >= DRAG_START_PX {
                press.dragging = true;
            }
        } else if let Some(press) = self.pages.layer_press.as_mut() {
            if !press.dragging && (p.0 - press.start.0).hypot(p.1 - press.start.1) >= DRAG_START_PX {
                press.dragging = true;
            }
            // Held over a closed page's picture: its layers open after a moment.
            if press.dragging {
                let over = match self.hit(p) {
                    Some(Hit::Page(i)) => self.session.doc.pages.get(i).filter(|pg| !self.pages.open_pages.contains(&pg.id)).map(|_| i),
                    _ => None,
                };
                match (over, self.pages.spring) {
                    (Some(i), Some((s, _))) if s == i => {}
                    (Some(i), _) => self.pages.spring = Some((i, Instant::now())),
                    (None, _) => self.pages.spring = None,
                }
            }
        } else {
            // Just moving over the list: a layer row shows its object's box.
            let row = match self.hit(p) {
                Some(Hit::Layer(_, id) | Hit::Chevron(id) | Hit::Switch(id, _) | Hit::Loose(id)) => Some(id),
                _ => None,
            };
            if row != self.pages.hovered_row || row != self.canvas.hovered {
                self.pages.hovered_row = row;
                self.canvas.hovered = row;
                self.update_overlay();
            }
            return;
        }
        if self.panel_dragging() && self.pages.edge_last.is_none() && self.page_edge_speed() != 0.0 {
            self.pages.edge_last = Some(Instant::now());
        }
        self.redraw();
    }

    /// The mouse left the panel: no row hovered any more.
    pub fn panel_left(&mut self) {
        if self.pages.hovered_row.take().is_some() {
            self.canvas.hovered = None;
            self.update_overlay();
        }
    }

    /// Let go: the end of a width change (remembered), a click on a page
    /// (go there, fit it and open its layers), a dragged page dropped
    /// between two others, a click on a layer row, or dragged layers dropped.
    pub fn panel_release(&mut self) {
        if self.pages.resizing.take().is_some() {
            if let Err(e) = self.settings.save() {
                eprintln!("Could not save the settings: {e}");
            }
            return;
        }
        if self.pages.bar_drag.take().is_some() {
            self.redraw();
            return;
        }
        self.pages.edge_last = None;
        self.pages.spring = None;
        if self.pages.master_press.is_some() {
            self.masters_release();
            return;
        }
        if let Some(press) = self.pages.layer_press.take() {
            if press.dragging {
                if let Some((drop, _)) = self.drop_at(self.mouse, &press.ids) {
                    self.move_layers(&press.ids, drop);
                } else if let Some((to, _)) = self.drop_elsewhere(self.mouse) {
                    self.send_layers(&press.ids, to);
                }
            } else if press.was_selected {
                // A click on a selected row: Shift takes it out, otherwise
                // it is selected alone.
                self.select_from_list(press.page, press.id, press.shift);
            }
            self.update_overlay();
            return;
        }
        let Some(press) = self.pages.press.take() else { return };
        if !press.dragging {
            // A page of another canvas: work there, and show it.
            if press.item != self.session.doc.place {
                if self.enter_item(press.item) {
                    self.go_to_page_from_list(press.page, true);
                }
                return;
            }
            if let Some(id) = self.session.doc.pages.get(press.page).map(|pg| pg.id) {
                self.pages.open_pages.insert(id);
            }
            self.go_to_page_from_list(press.page, true);
            return;
        }
        if let Some(drop) = self.page_drop(&press, self.mouse.1) {
            self.drop_page(document::items::Found { item: press.item, page: press.page }, drop.item, drop.at);
        }
        self.update_overlay();
    }

    /// Esc while dragging a page or layers: nothing changes.
    pub fn panel_cancel(&mut self) -> bool {
        self.pages.edge_last = None;
        self.pages.spring = None;
        let had = self.pages.press.take().is_some() | self.pages.layer_press.take().is_some() | self.pages.master_press.take().is_some();
        if had {
            self.update_overlay();
        }
        had
    }

    /// The spring-loaded page: when to wake up for it, opening it when due.
    pub fn panel_timers(&mut self) -> Option<Instant> {
        let (page, since) = self.pages.spring?;
        let due = since + SPRING;
        if Instant::now() < due {
            return Some(due);
        }
        self.pages.spring = None;
        if let Some(id) = self.session.doc.pages.get(page).map(|pg| pg.id) {
            self.pages.open_pages.insert(id);
        }
        self.redraw();
        None
    }

    /// Two-finger scrolling or the wheel over the list.
    pub fn panel_scroll(&mut self, dy_lines: Option<f64>, dy_pixels: Option<f64>) {
        let dy = dy_lines.map(|l| l * WHEEL_STEP).or(dy_pixels.map(|p| p * TOUCHPAD_SPEED)).unwrap_or(0.0);
        self.pages.scroll -= dy;
        self.clamp_page_scroll();
        self.redraw();
    }

    fn page_edge_speed(&self) -> f64 {
        if !self.panel_dragging() {
            return 0.0;
        }
        let (top, bottom) = self.list_area();
        let y = self.mouse.1;
        let depth = if y < top + EDGE_ZONE_PX {
            -(top + EDGE_ZONE_PX - y)
        } else if y > bottom - EDGE_ZONE_PX {
            y - (bottom - EDGE_ZONE_PX)
        } else {
            return 0.0;
        };
        let t = (depth.abs() / EDGE_ZONE_PX).min(1.0);
        depth.signum() * (EDGE_SPEED_MIN + (EDGE_SPEED_MAX - EDGE_SPEED_MIN) * t * t)
    }

    /// One frame of scrolling the list while something is dragged at its
    /// edge. True while it goes on.
    pub fn page_edge_step(&mut self) -> bool {
        let Some(last) = self.pages.edge_last else { return false };
        let speed = self.page_edge_speed();
        if speed == 0.0 {
            self.pages.edge_last = None;
            return false;
        }
        let now = Instant::now();
        let dt = now.duration_since(last).as_secs_f64().min(0.05);
        self.pages.edge_last = Some(now);
        self.pages.scroll += speed * dt;
        self.clamp_page_scroll();
        true
    }

    /// Before drawing: when the current page changed, scroll the list just
    /// far enough to show its picture.
    pub fn reveal_current_page(&mut self) {
        // A loose object that was just selected: its row.
        let selected = self.canvas.tool.selection.ids.first().copied().filter(|_| self.session.doc.item.loose);
        if self.pages.shown_loose != selected {
            self.pages.shown_loose = selected;
            let row = self.list_layout().extras.iter().find_map(|e| match e {
                Extra::Loose(l) if Some(l.row.id) == selected => Some(l.rect),
                _ => None,
            });
            let (top, bottom) = self.list_area();
            if let Some(r) = row {
                if r[1] < top {
                    self.pages.scroll -= top - r[1];
                } else if r[3] > bottom {
                    self.pages.scroll += r[3] - bottom + ROW_TOP;
                }
                self.clamp_page_scroll();
            }
        }
        let current = self.viewport.page;
        if self.pages.shown_current == Some(current) {
            return;
        }
        self.pages.shown_current = Some(current);
        let (rows, _) = self.page_rows();
        let Some(row) = rows.get(current) else { return };
        let area = row.page_area;
        let (top, bottom) = self.list_area();
        if area[1] < top {
            self.pages.scroll -= top - area[1];
        } else if area[3] > bottom {
            self.pages.scroll += (area[3] - bottom).min(area[1] - top);
        }
        self.clamp_page_scroll();
    }

    // --- Layers ------------------------------------------------------------------

    /// A layer row was clicked: select its object (its page becomes
    /// current); Shift adds or removes it at the same level. Working inside
    /// the group or frame it is in (Esc steps out).
    pub(crate) fn select_from_list(&mut self, page: usize, id: Id, shift: bool) {
        if page != self.viewport.page {
            self.canvas.tool.clear();
            self.viewport.set_page(&self.session.doc, page);
        }
        let doc = &self.session.doc;
        let parent = document::edit::locate(doc, id).map(|(p, _)| p);
        let tool = &mut self.canvas.tool;
        let same_level = tool.selection.ids.first().and_then(|first| document::edit::locate(doc, *first)).map(|(p, _)| p) == parent;
        if shift && same_level && !tool.selection.ids.is_empty() {
            if let Some(at) = tool.selection.ids.iter().position(|x| *x == id) {
                tool.selection.ids.remove(at);
            } else {
                tool.selection.ids.push(id);
            }
        } else {
            tool.selection.ids = vec![id];
        }
        tool.selection.scope = match parent {
            Some(Parent::Group(g)) => Some(g),
            _ => None,
        };
        // The list follows this selection without closing anything.
        self.pages.last_selection = self.canvas.tool.selection.ids.clone();
        self.pages.layers_current = Some(self.viewport.page);
        self.update_overlay();
    }

    /// Dragged layers were dropped (one undo step). They stay selected;
    /// their page becomes the current page.
    /// Hide/show or lock/unlock objects (layer row buttons, Ctrl+Shift+H /
    /// L, the Object menu): one undo step.
    pub fn toggle_layers(&mut self, ids: &[Id], switch: layers::Switch) {
        let session = &mut self.session;
        let done = layers::toggle(&session.doc, ids, switch).is_some_and(|c| session.history.execute(&mut session.doc, c).is_ok());
        if done {
            self.changed();
        }
    }

    fn move_layers(&mut self, ids: &[Id], drop: Drop) {
        let session = &mut self.session;
        let done = layers::move_layers(&session.doc, ids, drop).is_some_and(|c| session.history.execute(&mut session.doc, c).is_ok());
        if !done {
            return;
        }
        let doc = &self.session.doc;
        let first = ids.first().copied();
        let page = first.and_then(|id| document::pages::page_of_object(doc, id));
        let parent = first.and_then(|id| document::edit::locate(doc, id)).map(|(p, _)| p);
        if let Some(page) = page {
            self.viewport.set_page(doc, page);
        }
        let doc = &self.session.doc;
        let tool = &mut self.canvas.tool;
        tool.selection.ids = ids.iter().copied().filter(|id| document::edit::locate(doc, *id).map(|(p, _)| p) == parent).collect();
        tool.selection.scope = match parent {
            Some(Parent::Group(g)) => Some(g),
            _ => None,
        };
        self.pages.last_selection = self.canvas.tool.selection.ids.clone();
        self.pages.layers_current = Some(self.viewport.page);
        if let Some(pg) = page.and_then(|p| self.session.doc.pages.get(p)) {
            self.pages.open_pages.insert(pg.id);
        }
        self.changed();
    }

    /// Where dragged layers would land with the mouse at `p`, and the mark
    /// to show (Figma's rule, as in the GTK app): the middle half of a group
    /// or frame row = into it; otherwise a line between two rows (above a
    /// row in its top part, below it in its bottom half). Below the last
    /// object in a group the line stays inside the group; dragging further
    /// down, into the top of the next row (or the strip below a page's last
    /// row), steps out one level at a time. Right below an open group's row
    /// = into it, in front. A page picture = onto that page, in front.
    fn drop_at(&self, p: (f64, f64), ids: &[Id]) -> Option<(Drop, Mark)> {
        let (rows, _) = self.page_rows();
        let y = p.1;
        for r in &rows {
            let n = r.lines.len();
            for (k, line) in r.lines.iter().enumerate() {
                let (top, height) = (line.rect[1], LAYER_H);
                if k + 1 == n && y >= top + height && y < top + height + BELOW_LAST_PX {
                    let t = (y - top - height) / BELOW_LAST_PX;
                    return gap_drop(&r.lines, n, Some(t), ids);
                }
                if y < top || y >= top + height {
                    continue;
                }
                let f = (y - top) / height;
                if line.row.holder && (0.25..=0.75).contains(&f) {
                    if ids.contains(&line.row.id) {
                        return None;
                    }
                    return Some((Drop::Into(line.row.id), Mark::Box(line.rect)));
                }
                if f >= 0.5 {
                    return gap_drop(&r.lines, k + 1, None, ids);
                }
                let top_part = if line.row.holder { 0.25 } else { 0.5 };
                return gap_drop(&r.lines, k, Some(f / top_part), ids);
            }
        }
        let index = rows.iter().position(|r| inside(&r.page_area, p))?;
        Some((Drop::OntoPage(self.session.doc.pages.get(index)?.id), Mark::Page(index)))
    }

    /// Dragged layers over another canvas (its row, its "Pages" line or a
    /// page's picture), or over the "Canvas" title, a loose object or the
    /// empty space below the list (out of every page: None). With the box to
    /// frame.
    fn drop_elsewhere(&self, p: (f64, f64)) -> Option<(Option<document::items::Found>, [f64; 4])> {
        use document::items::Found;
        let doc = &self.session.doc;
        let (top, bottom) = self.list_area();
        if p.0 < 0.0 || p.0 >= self.left_width() || p.1 < top || p.1 >= bottom {
            return None;
        }
        let ListLayout { extras, total, .. } = self.list_layout();
        let mut end = top;
        for e in &extras {
            let (to, r) = match *e {
                Extra::Item { index, row, .. } | Extra::PagesHead { index, row, .. } => {
                    end = end.max(row[3]);
                    if index == doc.place {
                        continue;
                    }
                    (Some(Found { item: index, page: 0 }), row)
                }
                Extra::ItemPage { index, number, picture, area, .. } => {
                    if inside(&area, p) {
                        return Some((Some(Found { item: index, page: number }), picture));
                    }
                    continue;
                }
                Extra::Loose(ref line) => (None, line.rect),
                Extra::PagesTitle { row, .. } => (None, row),
                _ => continue,
            };
            if inside(&r, p) {
                return (to.is_some() || !doc.item.loose).then_some((to, r));
            }
        }
        let list_end = (top - self.pages.scroll + total).max(end);
        (p.1 > list_end && !doc.item.loose).then_some((None, [0.0, list_end, self.left_width(), bottom]))
    }

    /// The list's scrollbar: its track and thumb (None: everything fits).
    fn scrollbar(&self) -> Option<([f64; 4], [f64; 4])> {
        let (top, bottom) = self.list_area();
        let height = bottom - top;
        let total = self.list_layout().total;
        if total <= height + 1.0 || height <= 0.0 {
            return None;
        }
        let right = self.left_width() - 3.0;
        let length = (height * height / total).max(28.0);
        let y = top + (height - length) * (self.pages.scroll / (total - height)).clamp(0.0, 1.0);
        Some(([right - 6.0, top, right, bottom], [right - 6.0, y, right, y + length]))
    }

    /// The scrollbar follows the mouse.
    fn drag_scrollbar(&mut self, y: f64) {
        let (Some((from, scroll)), Some((track, thumb))) = (self.pages.bar_drag, self.scrollbar()) else { return };
        let total = self.list_layout().total;
        let height = track[3] - track[1];
        let room = (height - (thumb[3] - thumb[1])).max(1.0);
        self.pages.scroll = scroll + (y - from) * (total - height) / room;
        self.clamp_page_scroll();
        self.redraw();
    }

    // --- Renaming ------------------------------------------------------------------

    /// Is this click on a row the second one in a row?
    fn second_click(&mut self, id: Id) -> bool {
        let now = Instant::now();
        let double = self.pages.last_row_click.is_some_and(|(t, last)| last == id && now.duration_since(t) < DOUBLE_CLICK);
        self.pages.last_row_click = (!double).then_some((now, id));
        double
    }

    fn start_rename(&mut self, id: Id) {
        let Some(object) = self.session.doc.find_object(id) else { return };
        self.pages.rename = Some((id, TextField::new(layers::shown_name(object))));
        self.update_overlay();
    }

    pub fn renaming_layer(&self) -> bool {
        self.pages.rename.is_some() || self.pages.item_rename.is_some()
    }

    /// The items' rows in view, for screen readers.
    pub(crate) fn access_items(&self) -> Vec<(usize, [f64; 4])> {
        let (top, bottom) = self.list_area();
        let extras = self.list_layout().extras;
        extras.iter().filter_map(|e| if let Extra::Item { index, row, .. } = e { Some((*index, *row)) } else { None }).filter(|(_, r)| r[1] >= top && r[3] <= bottom).collect()
    }

    /// The loose objects' rows in view, for screen readers.
    pub(crate) fn access_loose(&self) -> Vec<(Id, String, [f64; 4])> {
        let (top, bottom) = self.list_area();
        let extras = self.list_layout().extras;
        extras.iter().filter_map(|e| if let Extra::Loose(l) = e { Some((l.row.id, l.row.name.clone(), l.rect)) } else { None }).filter(|(_, _, r)| r[1] >= top && r[3] <= bottom).collect()
    }

    /// The field over the active item's row while it is renamed.
    fn item_rename_rect(&self) -> Option<[f64; 4]> {
        self.pages.item_rename.as_ref()?;
        let place = self.session.doc.place;
        self.list_layout().extras.iter().find_map(|e| match e {
            Extra::Item { index, row, .. } if *index == place => Some([ITEM_TEXT - ui::FIELD_PAD, row[1] + 1.0, row[2] - 8.0, row[3] - 1.0]),
            _ => None,
        })
    }

    /// The rename field (window pixels), if its row is shown.
    fn rename_field_rect(&self) -> Option<[f64; 4]> {
        let (id, _) = self.pages.rename.as_ref()?;
        if self.session.doc.master(*id).is_some() {
            return self.master_rename_rect(*id);
        }
        let ListLayout { rows, extras, .. } = self.list_layout();
        let loose = extras.iter().filter_map(|e| if let Extra::Loose(l) = e { Some(l) } else { None });
        let line = rows.iter().flat_map(|r| r.lines.iter()).chain(loose).find(|l| l.row.id == *id)?;
        Some([line.text_x - ui::FIELD_PAD, line.rect[1] + 1.0, line.rect[2] - 6.0, line.rect[3] - 1.0])
    }

    /// Enter, or a click outside the field: the new name (one undo step;
    /// empty or the type name = no own name).
    pub fn apply_rename(&mut self) {
        if let Some(field) = self.pages.item_rename.take() {
            self.apply_item_rename(&field.text);
            self.update_overlay();
            return;
        }
        let Some((id, field)) = self.pages.rename.take() else { return };
        if self.apply_master_rename(id, &field.text) {
            self.update_overlay();
            return;
        }
        let session = &mut self.session;
        if layers::rename(&session.doc, id, &field.text).is_some_and(|c| session.history.execute(&mut session.doc, c).is_ok()) {
            self.changed();
        }
        self.update_overlay();
    }

    /// Keys while renaming: Enter applies, Esc keeps the old name, the rest
    /// edits the field.
    pub fn rename_key(&mut self, key: &Key<&str>, letter: Option<char>, text: Option<&str>) {
        let (shift, ctrl) = (self.canvas.shift, self.canvas.ctrl);
        let field_key = match key {
            Key::Named(NamedKey::Enter) => {
                self.apply_rename();
                return;
            }
            Key::Named(NamedKey::Escape) => {
                self.pages.rename = None;
                self.pages.item_rename = None;
                self.update_overlay();
                return;
            }
            Key::Named(NamedKey::ArrowLeft) => Some(FieldKey::Left),
            Key::Named(NamedKey::ArrowRight) => Some(FieldKey::Right),
            Key::Named(NamedKey::Home) => Some(FieldKey::Home),
            Key::Named(NamedKey::End) => Some(FieldKey::End),
            Key::Named(NamedKey::Backspace) => Some(FieldKey::Backspace),
            Key::Named(NamedKey::Delete) => Some(FieldKey::Delete),
            _ if ctrl && letter == Some('a') => Some(FieldKey::SelectAll),
            _ => None,
        };
        let field = self.pages.rename.as_mut().map(|(_, f)| f).or(self.pages.item_rename.as_mut());
        let Some(field) = field else { return };
        match field_key {
            Some(k) => field.key(k, shift, ctrl),
            None => {
                if let Some(t) = text.filter(|_| !ctrl) {
                    field.insert(t);
                }
            }
        }
        self.redraw();
    }

    // --- Page actions ------------------------------------------------------------

    /// Go to a page; `fit` = also fit it into the window (a click), like 0.
    fn go_to_page_from_list(&mut self, page: usize, fit: bool) {
        self.canvas.nothing = false;
        if page != self.viewport.page {
            self.canvas.tool.clear();
        }
        if fit {
            self.viewport.go_to_page(&self.session.doc, page);
        } else {
            self.viewport.set_page(&self.session.doc, page);
        }
        self.update_overlay();
    }

    /// A page change as one undo step; `make` gives the command and the page
    /// to show afterwards.
    fn page_command(&mut self, make: impl FnOnce(&mut Document) -> Option<(Command, usize)>) {
        // While a master is edited the list shows its sides: no page actions.
        if self.session.doc.editing.is_some() {
            return;
        }
        let session = &mut self.session;
        let done = make(&mut session.doc).and_then(|(command, then)| session.history.execute(&mut session.doc, command).ok().map(|_| then));
        if let Some(then) = done {
            self.canvas.tool.clear();
            self.viewport.go_to_page(&self.session.doc, then);
            self.changed();
        }
    }

    /// A new empty page after the current one, with its size (Ctrl+Shift+N);
    /// or a copy of the current page with its objects (Ctrl+Shift+D).
    pub fn add_page(&mut self, duplicate: bool) {
        let current = self.viewport.page;
        self.page_command(|doc| {
            if current >= doc.pages.len() {
                return None;
            }
            let page = if duplicate { document::pages::duplicate(doc, current) } else { document::pages::blank_like(doc, current) };
            Some((Command::InsertPage { index: current + 1, page }, current + 1))
        });
    }

    /// Delete the current page with its objects (not the last page; Ctrl+Z
    /// brings it back).
    pub fn delete_page(&mut self) {
        let current = self.viewport.page;
        self.page_command(|doc| {
            let id = doc.pages.get(current)?.id;
            (doc.pages.len() > 1).then(|| (Command::DeletePage { id }, current.min(doc.pages.len() - 2)))
        });
    }

    pub(crate) fn move_page(&mut self, from: usize, to: usize) {
        self.page_command(|doc| {
            let id = doc.pages.get(from)?.id;
            (to < doc.pages.len() && to != from).then_some((Command::MovePage { id, index: to }, to))
        });
    }

    /// The master page entries of a page's right-click menu: make a master,
    /// the master in use ✓ (or none), detach.
    fn master_menu_items(&self, page: usize) -> Vec<MenuItem> {
        let doc = &self.session.doc;
        let Some(p) = doc.pages.get(page) else { return Vec::new() };
        let item = |id, label: String, enabled| MenuItem { id, label, shortcut: String::new(), enabled, picture: None };
        let mark = |on: bool, name: String| if on { format!("✓ {name}") } else { format!("     {name}") };
        let mut items = vec![item(MAKE_MASTER, tr!("menu-make-master"), true)];
        if editor::masters::in_two_page_spread(doc, page) {
            items.push(item(MAKE_MASTER_SPREAD, tr!("menu-make-master-spread"), true));
        }
        if !doc.masters.is_empty() {
            items.push(item(MASTER_NONE, mark(p.master.is_none(), tr!("menu-no-master")), true));
            for (i, m) in doc.masters.iter().enumerate() {
                items.push(item(MASTER_FIRST + i as u32, mark(p.master == Some(m.id), m.name.clone()), true));
            }
            items.push(item(DETACH_MASTER, tr!("menu-detach-master"), !doc.master_objects(page).is_empty()));
        }
        items
    }

    /// Make a master from the current page (one page), or from its whole
    /// spread (left + right).
    pub fn make_master(&mut self, spread: bool) {
        let current = self.viewport.page;
        self.page_command(|doc| editor::masters::make_from_page(doc, current, spread).map(|(c, _)| (c, current)));
    }

    /// The current page uses the master at `index` in the list (None: no
    /// master); its detached copies of master objects go.
    pub fn choose_master(&mut self, index: Option<usize>) {
        let current = self.viewport.page;
        self.page_command(|doc| {
            let master = match index {
                Some(i) => Some(doc.masters.get(i)?.id),
                None => None,
            };
            editor::masters::set_master(doc, current, master).map(|c| (c, current))
        });
    }

    /// The current page gets its own copies of its master's objects.
    pub fn detach_master(&mut self) {
        let current = self.viewport.page;
        self.page_command(|doc| editor::masters::detach(doc, current).map(|c| (c, current)));
    }

    /// Page numbering starts again at 1 at the current page (in the style
    /// it had), or goes on from the page before.
    pub fn start_numbering(&mut self, start: bool) {
        let current = self.viewport.page;
        self.page_command(|doc| {
            let page = doc.pages.get(current)?;
            let section = start.then(|| {
                let style = doc.pages[..=current].iter().rev().find_map(|p| p.section).map(|s| s.style).unwrap_or_default();
                document::model::Section { start: 1, style }
            });
            (page.section != section).then_some((Command::SetSection { page: page.id, section }, current))
        });
    }

    // --- The menu ----------------------------------------------------------------

    pub fn menu_open(&self) -> bool {
        self.pages.menu.is_some()
    }

    pub fn menu_hover(&mut self, p: (f64, f64)) {
        if self.pages.menu.as_mut().is_some_and(|m| m.hover(p)) {
            self.redraw();
        }
    }

    /// A press while the menu is open: outside, it closes; inside, nothing
    /// yet (the entry is chosen when the button is let go over it).
    pub fn menu_press(&mut self, p: (f64, f64)) {
        if !self.pages.menu.as_ref().is_some_and(|m| m.contains(p)) {
            self.pages.menu = None;
            self.redraw();
        }
    }

    pub fn menu_release(&mut self, p: (f64, f64)) {
        let chosen = self.pages.menu.as_mut().and_then(|m| {
            m.hover(p);
            m.item_at(p).and(m.chosen())
        });
        if let Some(id) = chosen {
            self.menu_choose(id);
        }
    }

    /// Keys while the menu is open: arrows move, Enter chooses, Esc closes.
    pub fn menu_key(&mut self, key: &winit::keyboard::Key<&str>) {
        use winit::keyboard::{Key, NamedKey};
        let Some(menu) = self.pages.menu.as_mut() else { return };
        match key {
            Key::Named(NamedKey::ArrowDown) => menu.step(true),
            Key::Named(NamedKey::ArrowUp) => menu.step(false),
            Key::Named(NamedKey::Enter) => {
                if let Some(id) = menu.chosen() {
                    self.menu_choose(id);
                }
                return;
            }
            Key::Named(NamedKey::Escape) => self.pages.menu = None,
            _ => {}
        }
        self.redraw();
    }

    fn menu_choose(&mut self, id: u32) {
        self.pages.menu = None;
        match id {
            ADD => self.add_page(false),
            DUPLICATE => self.add_page(true),
            DELETE => self.delete_page(),
            crate::masters_panel::MASTER_EDIT..=crate::masters_panel::MASTER_APPLY_ALL => self.master_menu_choose(id),
            MAKE_MASTER => self.make_master(false),
            MAKE_MASTER_SPREAD => self.make_master(true),
            DETACH_MASTER => self.detach_master(),
            SECTION_START => self.start_numbering(true),
            SECTION_CONTINUE => self.start_numbering(false),
            MASTER_NONE => self.choose_master(None),
            MASTER_FIRST..1000 => self.choose_master(Some((id - MASTER_FIRST) as usize)),
            _ if crate::history_panel::is_history_menu(id) => self.history_menu_choose(id),
            _ if crate::items::is_item_menu(id) => self.item_menu_choose(id),
            _ if crate::page_panel::is_page_menu(id) => self.page_menu_choose(id),
            _ if crate::text_panel::is_text_menu(id) => self.text_menu_choose(id),
            _ if crate::line_panel::is_arrow_menu(id) => self.arrow_menu_choose(id),
            _ if crate::export::is_export_menu(id) => self.export_menu_choose(id),
            _ => {}
        }
        self.update_overlay();
    }

    /// Ctrl+\ : hide or show the side panels (remembered).
    pub fn toggle_panels(&mut self) {
        self.settings.panels_hidden = !self.settings.panels_hidden;
        self.pages.press = None;
        self.pages.layer_press = None;
        self.apply_rename();
        self.pages.focused = false;
        if let Err(e) = self.settings.save() {
            eprintln!("Could not save the settings: {e}");
        }
        self.canvas_area_changed();
    }

    // --- Drawing -----------------------------------------------------------------

    /// The open menus and message box (also with the panels hidden).
    pub fn menu_widgets(&self, out: &mut Widgets) {
        out.menu = self.pages.menu.clone();
        out.main_menu = self.main_menu.clone();
        out.message = self.dialogs.message.clone().map(|mut m| {
            m.set_window(self.window_size());
            m
        });
    }

    /// The panel, added to the widgets of the picture.
    pub fn panel_widgets(&self, out: &mut Widgets) {
        let width = self.left_width();
        if width <= 0.0 {
            return;
        }
        let (_, h) = self.window_size();
        let theme = &self.theme;
        out.bars.push(([0.0, TOOLBAR_H, width, h], false));
        // The panel's right edge (brighter while it is held).
        let edge = if self.pages.resizing.is_some() { theme.active } else { theme.divider };
        out.rects.push(([width - 1.0, TOOLBAR_H, width, h], edge));
        let (top, bottom) = self.list_area();
        let (rows, _) = self.page_rows();
        let current = self.viewport.page;
        let dragged = self.pages.press.as_ref().filter(|d| d.dragging);
        let doc = &self.session.doc;
        // Everything in the list is cut to its visible part (never over the
        // title row or the toolbar).
        let first_rect = out.rects.len();
        self.list_extras_widgets(out, top, bottom);
        let text_y = |r: &[f64; 4]| r[1] + ((r[3] - r[1]) - ui::text_size() * 1.2) / 2.0;
        for (i, r) in rows.iter().enumerate() {
            if r.row[3] < top || r.row[1] > bottom {
                continue;
            }
            let pic = r.picture;
            out.pages.push((i, pic, [0.0, top, width, bottom]));
            if let Some(m) = doc.pages.get(i).and_then(|p| p.master) {
                master_badge(out, theme, doc, m, pic, top, bottom);
            }
            // The picture's edge: blue for the current page.
            let (color, t) = if i == current && !self.nothing_selected() { (theme.active, 2.0) } else { (theme.divider, 1.0) };
            out.rects.push(([pic[0] - t, pic[1] - t, pic[2] + t, pic[1]], color));
            out.rects.push(([pic[0] - t, pic[3], pic[2] + t, pic[3] + t], color));
            out.rects.push(([pic[0] - t, pic[1], pic[0], pic[3]], color));
            out.rects.push(([pic[2], pic[1], pic[2] + t, pic[3]], color));
            if dragged.is_some_and(|d| d.item == doc.place && d.page == i) {
                // The page being dragged looks lifted (paler).
                let mut veil = theme.bar;
                veil.3 = 150;
                out.rects.push((pic, veil));
            }
            // ▸ / ▾ and the number.
            if r.toggle[1] >= top {
                let open = doc.pages.get(i).is_some_and(|pg| self.pages.open_pages.contains(&pg.id));
                let chevron = icon(if open { Icon::ChevronDown } else { Icon::ChevronRight });
                out.icons.push((chevron, r.toggle[0] + 6.0, r.toggle[1] + (NUMBER_H - 14.0) / 2.0, 14.0, true));
                out.labels.push(Label { x: r.number_x, y: text_y(&r.toggle), text: self.page_label(i), dim: false });
            }
            self.layer_lines(out, r, top, bottom, width);
        }
        // The blue line where a dragged page would land.
        if let Some(drop) = dragged.and_then(|d| self.page_drop(d, self.mouse.1)) {
            if let Some(y) = drop.line {
                out.rects.push(([SIDE / 2.0, y - 1.0, width - SIDE / 2.0, y + 1.0], theme.active));
            }
            if let Some(r) = drop.row {
                let r = [r[0] + 2.0, r[1], r[2] - 3.0, r[3]];
                for edge in [[r[0], r[1], r[2], r[1] + 2.0], [r[0], r[3] - 2.0, r[2], r[3]], [r[0], r[1], r[0] + 2.0, r[3]], [r[2] - 2.0, r[1], r[2], r[3]]] {
                    out.rects.push((edge, theme.active));
                }
            }
        }
        // Where dragged layers would land.
        if let Some(press) = self.pages.layer_press.as_ref().filter(|d| d.dragging) {
            let outline = |r: [f64; 4], out: &mut Widgets| {
                out.rects.push(([r[0], r[1], r[2], r[1] + 2.0], theme.active));
                out.rects.push(([r[0], r[3] - 2.0, r[2], r[3]], theme.active));
                out.rects.push(([r[0], r[1], r[0] + 2.0, r[3]], theme.active));
                out.rects.push(([r[2] - 2.0, r[1], r[2], r[3]], theme.active));
            };
            match self.drop_at(self.mouse, &press.ids).map(|(_, m)| m) {
                Some(Mark::Line { x, y }) => out.rects.push(([x, y - 1.0, width - 6.0, y + 1.0], theme.active)),
                Some(Mark::Box(r)) => outline([r[0] + 2.0, r[1], width - 3.0, r[3]], out),
                Some(Mark::Page(i)) => {
                    if let Some(r) = rows.get(i) {
                        let p = r.picture;
                        outline([p[0] - 3.0, p[1] - 3.0, p[2] + 3.0, p[3] + 3.0], out);
                    }
                }
                None => {
                    if let Some((_, r)) = self.drop_elsewhere(self.mouse) {
                        outline([r[0] + 2.0, r[1], r[2] - 3.0, r[3]], out);
                    }
                }
            }
        }
        for (r, _) in &mut out.rects[first_rect..] {
            r[1] = r[1].max(top);
            r[3] = r[3].min(bottom);
        }
        out.rects.retain(|(r, _)| r[3] > r[1]);
        if let Some((_, thumb)) = self.scrollbar() {
            let held = self.pages.bar_drag.is_some();
            let over = self.mouse.0 >= thumb[0] - 2.0 && self.mouse.0 <= thumb[2] + 1.0;
            out.rects.push((thumb, if held || over { theme.dim } else { theme.divider }));
        }
        // The rename field.
        if let (Some((_, field)), Some(rect)) = (self.pages.rename.as_ref(), self.rename_field_rect()) {
            if rect[1] >= top && rect[3] <= bottom {
                out.fields.push((rect, field.clone(), true));
            }
        }
        if let (Some(field), Some(rect)) = (self.pages.item_rename.as_ref(), self.item_rename_rect()) {
            if rect[1] >= top && rect[3] <= bottom {
                out.fields.push((rect, field.clone(), true));
            }
        }
        self.masters_widgets(out);
    }
}

impl App {
    /// The layer rows of a page.
    fn layer_lines(&self, out: &mut Widgets, r: &Row, top: f64, bottom: f64, width: f64) {
        let shown = |r: &[f64; 4]| r[1] >= top - 1.0 && r[3] <= bottom + LAYER_H;
        let text_y = |r: &[f64; 4]| r[1] + ((r[3] - r[1]) - ui::text_size() * 1.2) / 2.0;
        // The layer rows.
        if let Some(e) = r.empty.filter(|e| shown(e) && e[1] >= top) {
            out.labels.push(Label { x: LAYER_LEFT + 16.0, y: text_y(&e), text: tr!("layers-empty"), dim: true });
        }
        for line in &r.lines {
            self.layer_line(out, line, top, bottom, width);
        }
    }

    /// One layer row (on a page, or a loose object's).
    fn layer_line(&self, out: &mut Widgets, line: &Line, top: f64, bottom: f64, width: f64) {
        let theme = &self.theme;
        let doc = &self.session.doc;
        let shown = |r: &[f64; 4]| r[1] >= top - 1.0 && r[3] <= bottom + LAYER_H;
        let text_y = |r: &[f64; 4]| r[1] + ((r[3] - r[1]) - ui::text_size() * 1.2) / 2.0;
        let renaming = self.pages.rename.as_ref().map(|(id, _)| *id);
        // (A loose object may wait while another canvas is worked in.)
        let object = doc.find_object(line.row.id).or_else(|| doc.items().filter(|(i, ..)| i.loose).find_map(|(_, pages, _)| layers::object_in(&pages[0].objects, line.row.id)));
        if !shown(&line.rect) {
            return;
        }
        if line.row.selected {
            out.rects.push(([line.rect[0], line.rect[1], width - 1.0, line.rect[3]], theme.selection));
        } else if self.canvas.hovered == Some(line.row.id) {
            out.rects.push(([line.rect[0], line.rect[1], width - 1.0, line.rect[3]], theme.hover));
        }
        if line.rect[1] < top {
            return;
        }
        let iy = line.rect[1] + (LAYER_H - 14.0) / 2.0;
        if let Some(c) = line.chevron {
            let ch = icon(if line.row.open { Icon::ChevronDown } else { Icon::ChevronRight });
            out.icons.push((ch, c[0], line.rect[1] + (LAYER_H - 12.0) / 2.0, 12.0, true));
        }
        // Hidden and locked objects (Step 17a): a crossed-out eye
        // and a closed lock at the row's end, always shown; an open
        // eye and lock only while the mouse is over the row (Figma).
        // Hidden ones (also inside a hidden group) are dimmed.
        let (own_hidden, own_locked) = object.map_or((false, false), |o| (o.hidden, o.locked));
        let dim = own_hidden || editor::layers::is_hidden(doc, line.row.id);
        if let Some(object) = object {
            out.icons.push((kind_icon(&object.kind), line.icon_x, iy, 14.0, dim));
        }
        let over = self.pages.hovered_row == Some(line.row.id) && self.mouse.0 >= 0.0 && self.mouse.0 < width;
        let mut right = width - 8.0;
        for (switch, rect) in switch_rects(&line.rect, width) {
            let (on, on_icon, off_icon) = match switch {
                editor::layers::Switch::Hidden => (own_hidden, Icon::EyeOff, Icon::Eye),
                editor::layers::Switch::Locked => (own_locked, Icon::Lock, Icon::LockOpen),
            };
            if on || over {
                out.icons.push((icon(if on { on_icon } else { off_icon }), rect[0] + 2.0, iy, 14.0, !on));
                right = right.min(rect[0]);
            }
        }
        if renaming == Some(line.row.id) {
            return;
        }
        let name = fitted(&line.row.name, right - line.text_x);
        out.labels.push(Label { x: line.text_x, y: text_y(&line.rect), text: name, dim });
    }
}

impl App {
    /// The list's titles, masters and waiting pages (Step 21b).
    fn list_extras_widgets(&self, out: &mut Widgets, top: f64, bottom: f64) {
        let width = self.left_width();
        let theme = &self.theme;
        let doc = &self.session.doc;
        let text_h = ui::text_size() * 1.2;
        let clip = [0.0, top, width, bottom];
        let renaming = self.pages.rename.as_ref().map(|(id, _)| *id);
        let editing = doc.editing.as_ref().map(|e| e.master);
        let frame = |out: &mut Widgets, p: [f64; 4]| {
            out.rects.push(([p[0] - 1.0, p[1] - 1.0, p[2] + 1.0, p[1]], theme.divider));
            out.rects.push(([p[0] - 1.0, p[3], p[2] + 1.0, p[3] + 1.0], theme.divider));
            out.rects.push(([p[0] - 1.0, p[1], p[0], p[3]], theme.divider));
            out.rects.push(([p[2], p[1], p[2] + 1.0, p[3]], theme.divider));
        };
        let under = |out: &mut Widgets, p: [f64; 4], text: String| {
            if !text.is_empty() && p[3] >= top && p[3] + NUMBER_H <= bottom {
                let x = ((p[0] + p[2]) / 2.0 - ui::label_width(&text) / 2.0).round();
                out.labels.push(Label { x, y: p[3] + (NUMBER_H - text_h) / 2.0, text, dim: false });
            }
        };
        let mut prev_side: Option<[f64; 4]> = None;
        for e in &self.list_layout().extras {
            match e {
                Extra::MastersTitle { row, add, .. } => {
                    if row[1] < top {
                        continue;
                    }
                    let folded = editing.is_none() && self.settings.folded_sections.iter().any(|s| s == MASTERS_FOLD);
                    let ty = row[1] + (HEADER_H - text_h) / 2.0;
                    out.icons.push((icon(if folded { Icon::ChevronRight } else { Icon::ChevronDown }), 8.0, row[1] + (HEADER_H - 14.0) / 2.0, 14.0, true));
                    out.labels.push(Label { x: 26.0, y: ty, text: tr!("masters-title"), dim: false });
                    out.buttons.push(ui::Button { id: crate::masters_panel::MASTER_ADD_BUTTON, rect: *add, icon: Some(icon(Icon::Plus)), label: None, active: false, tip: tr!("master-add-tip") });
                }
                Extra::MasterName { id, row } => {
                    if editing == Some(*id) {
                        out.rects.push(([row[0], row[1], width - 1.0, row[3]], theme.selection));
                    }
                    if row[1] < top || renaming == Some(*id) {
                        continue;
                    }
                    let name = doc.master(*id).map(|m| m.name.clone()).unwrap_or_default();
                    out.labels.push(Label { x: 12.0, y: row[1] + (NAME_H - text_h) / 2.0, text: fitted(&name, width - 24.0), dim: editing != Some(*id) });
                }
                Extra::MasterSide { page, picture, side, .. } => {
                    out.page_ids.push((*page, *picture, clip));
                    // The second side shares the first one's edge: one thin
                    // line between them, like the fold of one spread.
                    let p = *picture;
                    if *side == 0 {
                        frame(out, p);
                    } else if prev_side.is_some_and(|q: [f64; 4]| q[3] <= p[1]) {
                        out.rects.push(([p[0] - 1.0, p[3], p[2] + 1.0, p[3] + 1.0], theme.divider));
                        out.rects.push(([p[0] - 1.0, p[1], p[0], p[3]], theme.divider));
                        out.rects.push(([p[2], p[1], p[2] + 1.0, p[3]], theme.divider));
                    } else {
                        out.rects.push(([p[0], p[1] - 1.0, p[2] + 1.0, p[1]], theme.divider));
                        out.rects.push(([p[0], p[3], p[2] + 1.0, p[3] + 1.0], theme.divider));
                        out.rects.push(([p[2], p[1], p[2] + 1.0, p[3]], theme.divider));
                    }
                    prev_side = Some(p);
                }
                Extra::MastersBack { rect } => {
                    let r = [rect[0], rect[1].max(top), rect[2], rect[3].min(bottom)];
                    if r[3] > r[1] {
                        out.backs.push((r, theme.tint));
                    }
                }
                Extra::PagesTitle { row, add } => {
                    out.rects.push(([0.0, row[1], width - 1.0, row[1] + 1.0], theme.divider));
                    if row[1] < top {
                        continue;
                    }
                    let ty = row[1] + (HEADER_H - text_h) / 2.0;
                    out.labels.push(Label { x: 12.0, y: ty, text: tr!("items-title"), dim: false });
                    out.buttons.push(ui::Button { id: crate::items::ITEM_ADD_BUTTON, rect: *add, icon: Some(icon(Icon::Plus)), label: None, active: false, tip: tr!("item-add-tip") });
                }
                Extra::Item { index, row, open, .. } => {
                    // Marked when the canvas itself is selected (a click on
                    // its name), not when something in it is.
                    let active = *index == doc.place && editing.is_none();
                    let chosen = self.session.doc.items().nth(*index).is_some_and(|(i, ..)| self.canvas.tool.selection.ids.contains(&i.id));
                    let selected = (active && self.whole_item_selected()) || (chosen && editing.is_none());
                    let r = [row[0], row[1].max(top), width - 1.0, row[3].min(bottom)];
                    if r[3] > r[1] && (selected || inside(row, self.mouse)) {
                        out.rects.push((r, if selected { theme.selection } else { theme.hover }));
                    }
                    if row[1] < top || row[3] > bottom {
                        continue;
                    }
                    let iy = row[1] + (NAME_H - 14.0) / 2.0;
                    out.icons.push((icon(if *open { Icon::ChevronDown } else { Icon::ChevronRight }), 8.0, iy + 1.0, 12.0, true));
                    out.icons.push((icon(Icon::Frame), 26.0, iy, 14.0, false));
                    if !(active && self.pages.item_rename.is_some()) {
                        let ty = row[1] + (NAME_H - text_h) / 2.0;
                        out.labels.push(Label { x: ITEM_TEXT, y: ty, text: fitted(&self.item_name(*index), width - ITEM_TEXT - 12.0), dim: false });
                    }
                }
                Extra::PagesHead { index, row, add } => {
                    if row[1] < top || row[3] > bottom {
                        continue;
                    }
                    out.labels.push(Label { x: 26.0, y: row[1] + (NAME_H - text_h) / 2.0, text: tr!("pages-title"), dim: true });
                    out.buttons.push(ui::Button { id: crate::items::PAGE_ADD + *index as u32, rect: *add, icon: Some(icon(Icon::Plus)), label: None, active: false, tip: tr!("page-add-tip") });
                }
                Extra::ItemPage { index, number, page, picture, .. } => {
                    out.page_ids.push((*page, *picture, clip));
                    frame(out, *picture);
                    if self.pages.press.as_ref().is_some_and(|d| d.dragging && d.item == *index && d.page == *number) {
                        let mut veil = theme.bar;
                        veil.3 = 150;
                        out.rects.push((*picture, veil));
                    }
                    let pages = doc.items().nth(*index).map_or(&[][..], |(_, p, _)| p);
                    if let Some(m) = pages.get(*number).and_then(|p| p.master) {
                        master_badge(out, theme, doc, m, *picture, top, bottom);
                    }
                    under(out, *picture, place_and_number(pages, *number));
                }
                Extra::Loose(line) => self.layer_line(out, line, top, bottom, width),
                Extra::Waiting { index, page, picture, .. } => {
                    out.page_ids.push((*page, *picture, clip));
                    frame(out, *picture);
                    if let Some(m) = doc.editing.as_ref().and_then(|e| e.pages.get(*index)).and_then(|p| p.master) {
                        master_badge(out, theme, doc, m, *picture, top, bottom);
                    }
                    under(out, *picture, doc.editing.as_ref().map_or_else(|| (index + 1).to_string(), |e| place_and_number(&e.pages, *index)));
                }
            }
        }
    }
}

/// A page's label under its picture: its place, and its printed number
/// when that differs ("5 · 1"; Step 21c-2).
fn place_and_number(pages: &[document::model::Page], i: usize) -> String {
    let place = (i + 1).to_string();
    let printed = document::pages::printed_number(pages, i);
    if printed == place { place } else { format!("{place} · {printed}") }
}

/// The letter of the master a page uses ("A" for "A-Master"), in a small box
/// at the picture's top-left corner (InDesign's way; owner, 21 Dec).
fn master_badge(out: &mut Widgets, theme: &ui::Theme, doc: &document::model::Document, master: Id, pic: [f64; 4], top: f64, bottom: f64) {
    let Some(m) = doc.master(master) else { return };
    let Some(letter) = m.name.chars().find(|c| c.is_alphanumeric()) else { return };
    let letter: String = letter.to_uppercase().collect();
    let size = ui::text_size() * 1.2;
    let w = (ui::label_width(&letter) + 8.0).max(size + 2.0).round();
    let r = [pic[0] + 3.0, pic[1] + 3.0, pic[0] + 3.0 + w, pic[1] + 3.0 + size + 2.0];
    if r[1] < top || r[3] > bottom || r[2] > pic[2] || r[3] > pic[3] {
        return;
    }
    out.rects.push(([r[0] - 1.0, r[1] - 1.0, r[2] + 1.0, r[3] + 1.0], theme.divider));
    out.rects.push((r, theme.bar));
    let x = ((r[0] + r[2]) / 2.0 - ui::label_width(&letter) / 2.0).round();
    out.labels.push(Label { x, y: r[1] + 1.0, text: letter, dim: false });
}

/// The drop place for the line between row `gap - 1` and row `gap` of a
/// page's layers (0 = above the first row, len = below the last). `out`:
/// None = at the level of the row above (inside its group); Some(t), t from
/// 0 to 1 = coming down into the row below: stepping out of the groups the
/// row above is in, one level at a time as t grows, to the level of the row
/// below (or the page) at the end.
fn gap_drop(lines: &[Line], gap: usize, out: Option<f64>, ids: &[Id]) -> Option<(Drop, Mark)> {
    let n = lines.len();
    if n == 0 {
        return None;
    }
    let above = gap.checked_sub(1).map(|i| &lines[i].row);
    let below = lines.get(gap).map(|l| &l.row);
    let (drop, depth) = match (above, below) {
        (Some(a), _) if a.open => (Drop::Into(a.id), a.depth + 1),
        (Some(a), b) => {
            let deepest = a.depth;
            let shallowest = b.map_or(0, |b| b.depth).min(deepest);
            let d = match out {
                None => deepest,
                Some(t) => {
                    let steps = deepest - shallowest;
                    if steps == 0 {
                        deepest
                    } else {
                        let band = (t.clamp(0.0, 0.999) * steps as f64).floor() as usize;
                        deepest - 1 - band
                    }
                }
            };
            // The object at that level just above the line.
            let anchor = lines[..gap].iter().rev().find(|l| l.row.depth == d)?;
            (Drop::Behind(anchor.row.id), d)
        }
        (None, Some(b)) => (Drop::InFront(b.id), b.depth),
        (None, None) => return None,
    };
    let target = match drop {
        Drop::InFront(t) | Drop::Behind(t) | Drop::Into(t) => t,
        Drop::OntoPage(_) => return None,
    };
    if ids.contains(&target) {
        return None;
    }
    let y = if gap < n { lines[gap].rect[1] } else { lines[n - 1].rect[3] };
    Some((drop, Mark::Line { x: LAYER_LEFT + DROP_INDENT * depth as f64, y }))
}

/// A page of the list for screen readers: its number, picture and open layer rows.
pub struct AccessPage {
    pub index: usize,
    pub picture: [f64; 4],
    pub layers: Vec<(editor::layers::LayerRow, [f64; 4])>,
}

impl App {
    /// The page list as it is now (for screen readers).
    pub fn access_pages(&self) -> Vec<AccessPage> {
        let (rows, _) = self.page_rows();
        rows.into_iter()
            .enumerate()
            .map(|(index, r)| AccessPage { index, picture: r.picture, layers: r.lines.into_iter().map(|l| (l.row, l.rect)).collect() })
            .collect()
    }

    /// A screen reader chose a page: go there.
    pub fn access_go_to_page(&mut self, index: usize) {
        self.go_to_page_from_list(index, true);
    }

    /// A screen reader chose a layer row: select it.
    pub fn access_select_layer(&mut self, page: usize, id: Id) {
        self.select_from_list(page, id, false);
    }
}

impl App {
    /// The layer name being typed (for Ctrl+C / X / V).
    pub fn layer_rename_field(&mut self) -> Option<&mut ui::TextField> {
        self.pages.rename.as_mut().map(|(_, f)| f)
    }
}
