//! The version history (the clock button in the toolbar, File > Version
//! history): a list in the place of the right panel. A click on a row goes
//! to that version at once; the row's menu names it, or brings back only one
//! canvas. The rows are `editor::history_view`; this file places them and
//! passes the clicks. Only the rows in view are made.

use crate::bars::TOOLBAR_H;
use crate::App;
use document::describe::{Did, Kind, What};
use document::history::Version;
use document::model::Id;
use editor::history_view::{graph, local, rows, Dot, Filter, Fold, Graph, Row};
use editor::session::Keeping;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use ui::{icon, tr, ChoiceOption, Control, Icon, Menu, MenuItem, Panel, PanelEvent};

// The controls above the list.
const CLOSE: u32 = 4000;
const KEEP: u32 = 4001;
const FILTER: u32 = 4002;
const CLEAR: u32 = 4003;
const NAME: u32 = 4004;
const GRAPH: u32 = 4005;
const HOW_LONG: u32 = 4006;
const WIDEN: u32 = 4007;
const LANES_LEFT: u32 = 4008;
const LANES_RIGHT: u32 = 4009;
/// A row, its fold arrow and its menu button: these plus its place.
const ROW: u32 = 2_000_000;
const FOLD: u32 = 3_000_000;
const MORE: u32 = 4_000_000;
/// The row's menu.
const GO: u32 = 1700;
const SET_NAME: u32 = 1701;
const DELETE_FROM: u32 = 1702;
const DELETE_LINE: u32 = 1703;
/// Only this canvas / beside, for the canvases offered (two each).
const ONLY: u32 = 1710;
const BESIDE: u32 = 1720;

pub fn is_history_menu(id: u32) -> bool {
    (GO..BESIDE + 10).contains(&id)
}

const PAD: f64 = 12.0;
const LINE: f64 = 26.0;
const INDENT: f64 = 14.0;
/// The room for the fold arrow before a row.
const ARROW: f64 = 20.0;

/// The graph's lanes: how far apart, and their lines and dots.
const LANE: f64 = 13.0;
const LINE_W: f64 = 2.0;
const DOT: f64 = 3.5;
/// The lanes' colours, readable on light and dark.
const COLORS: [render::ui::Rgba; editor::history_view::COLORS] = [
    render::ui::Rgba(0x3d, 0x8b, 0xff, 0xff),
    render::ui::Rgba(0xe8, 0x8a, 0x1a, 0xff),
    render::ui::Rgba(0x2f, 0xa8, 0x6b, 0xff),
    render::ui::Rgba(0xc0, 0x5a, 0xd6, 0xff),
    render::ui::Rgba(0xd9, 0x4f, 0x5c, 0xff),
    render::ui::Rgba(0x1f, 0xa6, 0xb8, 0xff),
    render::ui::Rgba(0xa8, 0x8b, 0x2c, 0xff),
    render::ui::Rgba(0xe0, 0x6a, 0xa8, 0xff),
];
/// The words beside the graph keep at least this much; some lanes are always
/// shown, and the canvas keeps its part of the window.
const TEXT_W: f64 = 190.0;
const LANES_LEAST: usize = 3;
const CANVAS_LEFT: f64 = 280.0;

/// The rows, with the graph beside them (a list: no lanes).
type Rows = Rc<Graph>;

#[derive(Default)]
pub struct HistoryPanel {
    pub open: bool,
    scroll: f64,
    /// The first lane shown, when not all fit.
    lane: usize,
    filter: u8,
    folds: HashSet<Fold>,
    /// The version whose name is being typed.
    naming: Option<u64>,
    /// The version the open menu is for, and the canvases it offers.
    menu_for: Option<(u64, Vec<Id>)>,
    /// The rows as last worked out, and for what.
    known: RefCell<Option<((u64, u64, Filter, bool), Rows)>>,
}

/// The middle of a dot's lane; of one out of view: at the edge it is past.
fn lane_x(left: f64, dot: Dot, first: usize, fit: usize) -> f64 {
    let lane = dot.lane.clamp(first, first + fit.max(1) - 1) - first;
    left + (lane as f64 + 0.5) * LANE - 2.0
}

fn kind_word(kind: Kind) -> String {
    let id = match kind {
        Kind::Group => "group",
        Kind::Frame => "frame",
        Kind::Rect => "rect",
        Kind::Ellipse => "ellipse",
        Kind::Picture => "picture",
        Kind::Line => "line",
        Kind::Shape => "shape",
        Kind::Text => "text",
        Kind::Other => "object",
    };
    ui::i18n::tr(&format!("history-kind-{id}"))
}

/// "Moved: text", "Deleted: 3 objects".
pub fn what_text(what: &What) -> String {
    let about = match (what.kind, what.count) {
        (_, 0) => None,
        (Some(k), 1) => Some(kind_word(k)),
        (_, n) => Some(tr!("history-objects", count = n)),
    };
    let did = match what.did {
        Did::Start => "start",
        Did::Added => "added",
        Did::Deleted => "deleted",
        Did::Moved => "moved",
        Did::Resized => "resized",
        Did::Turned => "turned",
        Did::Look => "look",
        Did::Typed => "typed",
        Did::TextLook => "text-look",
        Did::Renamed => "renamed",
        Did::Switched => "switched",
        Did::PageAdded => "page-added",
        Did::PageDeleted => "page-deleted",
        Did::PageMoved => "page-moved",
        Did::PageSettings => "page-settings",
        Did::TextStyles => "text-styles",
        Did::Masters => "masters",
        Did::Guides => "guides",
        Did::CanvasAdded => "canvas-added",
        Did::CanvasDeleted => "canvas-deleted",
        Did::CanvasMoved => "canvas-moved",
        Did::CanvasBack => "canvas-back",
        Did::Changed => "changed",
    };
    let did_text = ui::i18n::tr(&format!("history-{did}"));
    // (Typing is always in a text; only these say what they were about.)
    match about.filter(|_| matches!(what.did, Did::Added | Did::Deleted | Did::Moved | Did::Resized | Did::Turned | Did::Look)) {
        Some(about) => tr!("history-about", did = did_text, what = about),
        None => did_text,
    }
}

fn clock(time: u64) -> String {
    let t = local(time);
    format!("{:02}:{:02}", t.hour, t.minute)
}

fn day_text(time: u64) -> String {
    let now = document::history::now();
    let (d, today) = (local(time), local(now));
    if d.date() == today.date() {
        return tr!("history-today");
    }
    if d.date() == local(now.saturating_sub(24 * 3600)).date() {
        return tr!("history-yesterday");
    }
    let month = ui::i18n::tr(&format!("month-{}", d.month));
    if d.year == today.year {
        tr!("history-day", day = d.day, month = month)
    } else {
        tr!("history-day-year", day = d.day, month = month, year = d.year.to_string())
    }
}

/// About how much that is: "820 KB", "3.4 MB".
fn size_text(bytes: u64) -> String {
    match bytes {
        0..1_000_000 => format!("{} KB", bytes.div_ceil(1000)),
        1_000_000..1_000_000_000 => format!("{:.1} MB", bytes as f64 / 1e6),
        _ => format!("{:.2} GB", bytes as f64 / 1e9),
    }
}

impl App {
    /// The list stands in the right panel's place.
    pub fn history_open(&self) -> bool {
        self.history.open && self.right_width() > 0.0
    }

    pub fn toggle_history(&mut self) {
        let open = !self.history_open();
        self.history.open = open;
        self.history.naming = None;
        self.right.state = Default::default();
        self.right.typography = false;
        self.right.line_style = false;
        self.right.font_list = None;
        self.right.scroll = 0.0;
        if open && self.settings.panels_hidden {
            self.toggle_panels();
        }
        // (Its width can be another one.)
        self.canvas_area_changed();
        if open {
            self.history_show_here();
        }
        self.update_overlay();
    }

    /// Another document: nothing unfolded, the list at its top.
    pub fn history_replaced(&mut self) {
        self.history = HistoryPanel { open: self.history.open, ..Default::default() };
    }

    fn history_filter(&self) -> Filter {
        match self.history.filter {
            1 => Filter::Canvas(self.session.doc.item.id),
            2 => Filter::Named,
            _ => Filter::All,
        }
    }

    /// As a graph, or as a list? (Not chosen: a list with Light memory use.)
    fn history_as_graph(&self) -> bool {
        self.settings.history_graph.unwrap_or(self.memory != editor::memory::MemoryMode::Light)
    }

    fn history_rows(&self) -> Rows {
        let h = &self.session.history;
        let as_graph = self.history_as_graph() && self.history_filter() == Filter::All;
        // (The graph is the same wherever the document is.)
        let key = (h.changes, if as_graph { 0 } else { h.here() }, self.history_filter(), as_graph);
        if let Some((k, r)) = &*self.history.known.borrow() {
            if *k == key {
                return r.clone();
            }
        }
        let made = Rc::new(if as_graph { graph(h) } else { Graph { rows: rows(h, self.history_filter(), &self.history.folds), ..Graph::default() } });
        *self.history.known.borrow_mut() = Some((key, made.clone()));
        made
    }

    fn history_fold(&mut self, fold: Fold) {
        if !self.history.folds.remove(&fold) {
            self.history.folds.insert(fold);
        }
        *self.history.known.borrow_mut() = None;
    }

    /// The panel's width while the history is open (its own: a graph of many
    /// lines needs more room than the properties).
    pub fn history_width(&self) -> Option<f64> {
        let wanted = self.settings.history_width.unwrap_or(self.settings.right_panel_width);
        self.history.open.then(|| wanted.clamp(crate::right_panel::MIN_WIDTH, self.history_widest()))
    }

    fn history_widest(&self) -> f64 {
        let window = self.window().map_or(1200.0, |w| w.surface_size().width as f64 / w.scale_factor());
        (window - self.left_width() - CANVAS_LEFT).max(crate::right_panel::MAX_WIDTH)
    }

    /// The first lane shown, and how many fit.
    fn history_lanes(&self) -> (usize, usize) {
        let lanes = self.history_rows().lanes;
        let room = self.right_width() - 2.0 * PAD - TEXT_W;
        let fit = ((room / LANE).floor().max(0.0) as usize).max(LANES_LEAST).min(lanes);
        (self.history.lane.min(lanes - fit), fit)
    }

    /// The list's top and bottom in the window.
    fn history_area(&self) -> (f64, f64) {
        let lines = if self.session.keeping() == Keeping::Yes { 5.0 } else { 4.0 };
        let lines = if self.history_lanes().1 < self.history_rows().lanes { lines + 1.0 } else { lines };
        (TOOLBAR_H + 8.0 + lines * 30.0 + 8.0, self.window_size().1)
    }

    /// Scrolled so that the current version is in view.
    fn history_show_here(&mut self) {
        let here = self.session.history.here();
        let at = self.history_rows().rows.iter().position(|r| matches!(r, Row::Version { id, .. } if *id == here));
        let (top, bottom) = self.history_area();
        let Some(y) = at.map(|i| i as f64 * LINE) else { return };
        // Its lane too.
        let dot = at.and_then(|i| *self.history_rows().dots.get(i)?);
        let (first, fit) = self.history_lanes();
        if let Some(d) = dot.filter(|d| d.lane < first || d.lane >= first + fit) {
            self.history.lane = (d.lane + 1).saturating_sub(fit.div_ceil(2));
        }
        if y < self.history.scroll || y + LINE > self.history.scroll + bottom - top {
            self.history.scroll = (y - (bottom - top) / 3.0).max(0.0);
        }
    }

    /// Scrolls by so many window pixels. False: it was at its end already.
    pub fn history_scroll(&mut self, dy: f64) -> bool {
        let (top, bottom) = self.history_area();
        let most = (self.history_rows().rows.len() as f64 * LINE + 12.0 - (bottom - top)).max(0.0);
        let new = (self.history.scroll + dy).clamp(0.0, most);
        let moved = new != self.history.scroll;
        self.history.scroll = new;
        self.redraw();
        moved
    }

    /// The keyboard's focus steps past the rows in view: the list moves on.
    pub fn history_step(&mut self, by: i64, index: usize, count: usize) -> bool {
        self.history_open() && ((by > 0 && index + 1 >= count) || (by < 0 && self.history.scroll > 0.0 && self.history_first_row() == Some(index))) && self.history_scroll(by as f64 * LINE)
    }

    /// The place of the first row among the controls that can have the focus.
    fn history_first_row(&self) -> Option<usize> {
        let controls = self.history_controls().controls;
        controls.iter().filter(|c| !matches!(c, Control::Heading { .. } | Control::Note { .. })).position(|c| c.id().is_some_and(|id| id >= ROW))
    }

    /// The panel's controls: the switch and buttons, then the rows in view.
    pub fn history_controls(&self) -> Panel {
        let mut c = Vec::new();
        let (w, _) = self.window_size();
        let (left, right) = (w - self.right_width() + PAD, w - PAD);
        let mut y = TOOLBAR_H + 8.0;
        let line = |y: f64| [left, y + 2.0, right, y + 26.0];
        c.push(Control::Heading { rect: [left, y, right - 60.0, y + 28.0], text: tr!("history-title") });
        let as_graph = self.history_as_graph();
        let (glyph, tip) = if as_graph { (Icon::List, tr!("history-show-list")) } else { (Icon::GitBranch, tr!("history-show-graph")) };
        c.push(Control::IconButton { id: GRAPH, rect: [right - 56.0, y + 1.0, right - 30.0, y + 27.0], icon: icon(glyph), active: false, tip });
        c.push(Control::IconButton { id: CLOSE, rect: [right - 26.0, y + 1.0, right, y + 27.0], icon: icon(Icon::X), active: false, tip: tr!("history-close") });
        y += 30.0;
        c.push(Control::Toggle { id: KEEP, rect: line(y), label: tr!("history-keep"), on: self.session.keeping() == Keeping::Yes });
        y += 30.0;
        let option = |text: String| ChoiceOption { icon: None, text: Some(text), tip: String::new() };
        if self.session.keeping() == Keeping::Yes {
            let options = vec![option(tr!("history-30-days")), option(tr!("history-everything"))];
            c.push(Control::Choice { id: HOW_LONG, rect: line(y), options, selected: Some(usize::from(self.session.keeps_all())) });
            y += 30.0;
        }
        let options = vec![option(tr!("history-all")), option(tr!("history-this-canvas")), option(tr!("history-named"))];
        c.push(Control::Choice { id: FILTER, rect: line(y), options, selected: Some(self.history.filter as usize) });
        y += 30.0;
        c.push(Control::Button { id: CLEAR, rect: line(y), text: tr!("history-clear") });

        let (top, bottom) = self.history_area();
        let all = self.history_rows();
        let (rows, dots) = (&all.rows, &all.dots);
        // Too narrow for all lines: it says so, and can be made wider.
        let (lane, fit) = self.history_lanes();
        if fit < all.lanes {
            y += 30.0;
            c.push(Control::Note { rect: [left, y, right, y + 28.0], text: tr!("history-too-narrow", count = all.lanes - fit), dim: false });
            let mut x = right;
            for (id, glyph, tip, can) in [(LANES_RIGHT, Icon::ChevronRight, tr!("history-lanes-right"), lane + fit < all.lanes), (LANES_LEFT, Icon::ChevronLeft, tr!("history-lanes-left"), lane > 0)] {
                x -= 26.0;
                if can {
                    c.push(Control::IconButton { id, rect: [x, y + 1.0, x + 24.0, y + 27.0], icon: icon(glyph), active: false, tip });
                }
            }
            if self.right_width() + 1.0 < self.history_widest() {
                let text = tr!("history-widen");
                let w = ui::small_label_width(&text) + 20.0;
                c.push(Control::Button { id: WIDEN, rect: [x - 6.0 - w, y + 2.0, x - 6.0, y + 26.0], text });
            }
        }
        let graph_left = left;
        let left = left + fit as f64 * LANE;
        if rows.is_empty() {
            c.push(Control::Note { rect: [left, top, right, top + LINE], text: tr!("history-none"), dim: true });
        }
        let first = (self.history.scroll / LINE).floor() as usize;
        let versions = self.session.history.versions();
        let here = self.session.history.here();
        let several = self.session.doc.waiting.iter().filter(|i| !i.info.loose).count() + usize::from(!self.session.doc.item.loose) > 1;
        for (i, row) in rows.iter().enumerate().skip(first) {
            let y = top + (i - first) as f64 * LINE;
            if y + LINE > bottom {
                break;
            }
            match *row {
                Row::Day(time) => c.push(Control::Note { rect: [left, y, right, y + LINE], text: day_text(time), dim: true }),
                Row::Lines { depth, count, open, .. } => {
                    let x = left + depth.min(6) as f64 * INDENT;
                    c.push(Control::Section { id: FOLD + i as u32, rect: [x, y, right, y + LINE], text: tr!("history-lines", count = count), open });
                }
                Row::Version { id, depth, fold, more } => {
                    let Some(v) = versions.get(&id) else { continue };
                    let x = left + depth.min(6) as f64 * INDENT;
                    if let Some((_, open)) = fold {
                        let arrow = icon(if open { Icon::ChevronDown } else { Icon::ChevronRight });
                        c.push(Control::IconButton { id: FOLD + i as u32, rect: [x, y + 3.0, x + ARROW, y + LINE - 3.0], icon: arrow, active: false, tip: tr!("history-steps", count = more + 1) });
                    }
                    let aside = if all.lanes == 0 { ARROW + 2.0 } else { 0.0 };
                    let rect = [x + aside, y, right, y + LINE];
                    let dot = dots.get(i).copied().flatten();
                    // (Said by screen readers: which line it is on.)
                    let spoken = dot.map_or(String::new(), |d| tr!("history-on-line", number = d.lane + 1));
                    let dot = dot.map(|d| {
                        let x = lane_x(graph_left, d, lane, fit);
                        [x - LANE / 2.0 - 1.0, y, x + LANE / 2.0 + 1.0, y + LINE]
                    });
                    if self.history.naming == Some(id) && self.right.state.editing.as_ref().is_some_and(|(e, _)| *e == NAME) {
                        c.push(Control::Field { id: NAME, rect: [rect[0], y + 1.0, right, y + LINE - 1.0], text: v.name.clone().unwrap_or_default(), label: None, scrub: false });
                        continue;
                    }
                    // Its menu's button: on the row under the mouse, the
                    // current one, and always for the keyboard.
                    let hot = self.right.state.hot;
                    let with_menu = id == here || self.focus.visible || hot == Some(ROW + i as u32) || hot == Some(MORE + i as u32);
                    let end = if with_menu { right - 26.0 } else { right };
                    c.push(Control::Row { id: ROW + i as u32, rect: [rect[0], y, end, y + LINE], dot, text: self.version_text(v, fold.map(|f| f.0), more), note: self.version_note(v, several), spoken, current: id == here, strong: v.name.is_some() });
                    if with_menu {
                        c.push(Control::IconButton { id: MORE + i as u32, rect: [right - 24.0, y + 2.0, right, y + LINE - 2.0], icon: icon(Icon::Ellipsis), active: false, tip: tr!("history-more") });
                    }
                }
            }
        }
        Panel { controls: c }
    }

    /// The graph beside the rows in view: the lines, then the dots on them.
    pub fn history_lines(&self, out: &mut Vec<render::ui::UiItem>) {
        use render::kurbo::{stroke, BezPath, Circle, Shape, Stroke, StrokeOpts};
        use render::ui::UiItem;
        let all = self.history_rows();
        if all.lanes == 0 {
            return;
        }
        let (top, bottom) = self.history_area();
        let first = (self.history.scroll / LINE).floor() as usize;
        let count = ((bottom - top) / LINE).floor() as usize;
        let left = self.window_size().0 - self.right_width() + PAD;
        let (lane, fit) = self.history_lanes();
        let shown = |l: usize| l >= lane && l < lane + fit;
        let x = |l: usize| lane_x(left, Dot { lane: l, color: 0 }, lane, fit);
        // The middle of a row (also of one out of view).
        let middle = |row: usize| top + (row as f64 - first as f64 + 0.5) * LINE;
        let end = top + count as f64 * LINE;
        for e in all.edges.iter().filter(|e| e.top < first + count && e.bottom >= first && (shown(e.at.lane) || shown(e.to))) {
            let color = COLORS[e.at.color];
            let (a, b) = (x(e.at.lane), x(e.to));
            let bend = a != b;
            // Down its own lane, to the row where it ends.
            let (from, to) = (middle(e.top), if bend { middle(e.bottom) - LINE / 2.0 } else { middle(e.bottom) });
            let (from, to) = (from.max(top), to.min(end));
            if shown(e.at.lane) && to > from {
                out.push(UiItem::Rect { rect: [a - LINE_W / 2.0, from, a + LINE_W / 2.0, to], color, radius: 0.0 });
            }
            if bend && (first..first + count).contains(&e.bottom) {
                let m = middle(e.bottom);
                let mut p = BezPath::new();
                if shown(e.at.lane) {
                    let r = if a > b { LANE * 0.8 } else { -LANE * 0.8 };
                    p.move_to((a, m - LINE / 2.0));
                    p.quad_to((a, m), (a - r, m));
                } else {
                    p.move_to((a, m));
                }
                p.line_to((b, m));
                out.push(UiItem::Shape { path: stroke(p, &Stroke::new(LINE_W), &StrokeOpts::default(), 0.1), color });
            }
        }
        let here = self.session.history.here();
        for (i, dot) in all.dots.iter().enumerate().skip(first).take(count) {
            let Some(d) = *dot else { continue };
            let (x, y, color) = (x(d.lane), middle(i), COLORS[d.color]);
            let hot = self.right.state.hot == Some(ROW + i as u32);
            let is_here = matches!(all.rows[i], Row::Version { id, .. } if id == here);
            if !shown(d.lane) {
                // Its line is further to that side: an arrow in its colour.
                let s = if d.lane < lane { -1.0 } else { 1.0 };
                let mut p = BezPath::new();
                p.move_to((x - s * 2.5, y - 4.5));
                p.line_to((x + s * 3.5, y));
                p.line_to((x - s * 2.5, y + 4.5));
                p.close_path();
                out.push(UiItem::Shape { path: p, color });
                continue;
            }
            let mut circle = |r: f64, color| out.push(UiItem::Shape { path: Circle::new((x, y), r).to_path(0.1), color });
            if is_here {
                // Where the document is: a ring round the dot.
                circle(DOT + 3.0, self.theme.text);
                circle(DOT + 1.5, self.theme.bar);
            }
            circle(if hot && !is_here { DOT + 1.5 } else { DOT }, color);
        }
    }

    fn version_text(&self, v: &Version, fold: Option<Fold>, more: usize) -> String {
        let text = v.name.clone().unwrap_or_else(|| what_text(&v.what));
        match fold {
            Some(Fold::Line(_)) => tr!("history-line", what = text, count = more + 1),
            Some(_) => tr!("history-times", what = text, count = more + 1),
            None => text,
        }
    }

    fn version_note(&self, v: &Version, several: bool) -> String {
        let doc = &self.session.doc;
        let canvas = v.canvas.as_ref().filter(|_| several).map(|(id, name)| match doc.items().find(|(i, ..)| i.id == *id) {
            Some((i, ..)) if i.loose => tr!("item-loose"),
            Some((i, ..)) => document::items::shown_name(i),
            None => name.clone(),
        });
        // (In the list of one canvas or of names, the day stands with it.)
        let time = if self.history.filter == 2 { format!("{}, {}", day_text(v.time), clock(v.time)) } else { clock(v.time) };
        canvas.map_or(time.clone(), |c| format!("{} · {time}", ui::fit(&c, 70.0, ui::small_text_size(), 400)))
    }

    pub fn history_event(&mut self, event: PanelEvent) {
        match event {
            PanelEvent::Click(CLOSE) => self.toggle_history(),
            PanelEvent::Click(KEEP) => self.switch_keeping(),
            PanelEvent::Click(CLEAR) => self.ask_clear_history(),
            PanelEvent::Click(GRAPH) => {
                self.settings.history_graph = Some(!self.history_as_graph());
                if let Err(e) = self.settings.save() {
                    eprintln!("Could not save the settings: {e}");
                }
                self.history.scroll = 0.0;
                self.history_show_here();
            }
            PanelEvent::Click(WIDEN) => {
                let needed = 2.0 * PAD + TEXT_W + self.history_rows().lanes as f64 * LANE + 1.0;
                self.settings.history_width = Some(needed.min(self.history_widest()));
                if let Err(e) = self.settings.save() {
                    eprintln!("Could not save the settings: {e}");
                }
                self.canvas_area_changed();
            }
            PanelEvent::Click(id @ (LANES_LEFT | LANES_RIGHT)) => {
                let (lane, fit) = self.history_lanes();
                let step = fit.div_ceil(2);
                self.history.lane = if id == LANES_LEFT { lane.saturating_sub(step) } else { lane + step };
            }
            PanelEvent::Choose(HOW_LONG, i) => {
                self.session.set_keep_all(i == 1);
                self.changed();
            }
            PanelEvent::Choose(FILTER, i) => {
                self.history.filter = i as u8;
                self.history.scroll = 0.0;
                self.history_show_here();
            }
            PanelEvent::Commit(NAME, text) => {
                if let Some(id) = self.history.naming.take() {
                    if self.session.name_version(id, &text) && self.session.has_unsaved_changes() {
                        self.changed();
                    }
                }
            }
            PanelEvent::Click(id) if id >= ROW => {
                let index = (id % 1_000_000) as usize;
                let Some(&row) = self.history_rows().rows.get(index) else { return };
                match (row, id / 1_000_000 * 1_000_000) {
                    (Row::Lines { at, .. }, _) => self.history_fold(Fold::Lines(at)),
                    (Row::Version { fold: Some((fold, _)), .. }, FOLD) => self.history_fold(fold),
                    (Row::Version { id, .. }, ROW) => self.go_to_version(id),
                    (Row::Version { id, .. }, MORE) => self.open_version_menu(id, self.mouse),
                    _ => {}
                }
                // (Folded together: the list may be shorter now.)
                self.history_scroll(0.0);
            }
            _ => {}
        }
        self.redraw();
    }

    /// A right click on a row.
    pub fn history_right_click(&mut self, p: (f64, f64)) {
        let id = self.history_controls().controls.iter().find_map(|c| c.id().filter(|id| (ROW..FOLD).contains(id) && c.holds(p)));
        let row = id.map(|id| (id - ROW) as usize).or_else(|| self.history_line_at(p));
        let row = row.and_then(|i| self.history_rows().rows.get(i).copied());
        if let Some(Row::Version { id, .. }) = row {
            self.open_version_menu(id, p);
        }
        self.redraw();
    }

    /// The line of the graph at a point, between its dots: the row of the
    /// step above it.
    fn history_line_at(&self, p: (f64, f64)) -> Option<usize> {
        let all = self.history_rows();
        let (top, bottom) = self.history_area();
        let (lane, fit) = self.history_lanes();
        let left = self.window_size().0 - self.right_width() + PAD;
        if all.lanes == 0 || p.1 < top || p.1 >= bottom {
            return None;
        }
        let row = ((p.1 - top) / LINE) as usize + (self.history.scroll / LINE).floor() as usize;
        let on = |l: usize| l >= lane && l < lane + fit && (lane_x(left, Dot { lane: l, color: 0 }, lane, fit) - p.0).abs() <= LANE / 2.0;
        all.edges.iter().find(|e| e.top <= row && row < e.bottom && on(e.at.lane)).map(|e| e.top)
    }

    fn open_version_menu(&mut self, id: u64, p: (f64, f64)) {
        let Some(v) = self.session.history.versions().get(&id) else { return };
        let named = v.name.is_some();
        let other = id != self.session.history.here();
        // The canvas worked in, and the one this version changed.
        let mut canvases = Vec::new();
        if let Some(then) = self.session.document_at(id).filter(|_| other) {
            for canvas in [Some(self.session.doc.item.id), v.canvas.as_ref().map(|c| c.0)].into_iter().flatten() {
                if !canvases.contains(&canvas) && then.item_index(canvas).is_some() {
                    canvases.push(canvas);
                }
            }
        }
        let item = |id, label: String| MenuItem { id, label, shortcut: String::new(), enabled: true, picture: None };
        let mut entries = Vec::new();
        if other {
            entries.push(item(GO, tr!("history-go")));
        }
        for (i, canvas) in canvases.iter().enumerate() {
            let now = self.session.doc.items().find(|(info, ..)| info.id == *canvas).map(|(info, ..)| info.loose);
            let name = self.canvas_name(*canvas, id);
            if now.is_some() {
                entries.push(item(ONLY + i as u32, tr!("history-only", name = name.clone())));
            }
            if now != Some(true) {
                entries.push(item(BESIDE + i as u32, tr!("history-beside", name = name)));
            }
        }
        entries.push(item(SET_NAME, if named { tr!("history-rename") } else { tr!("history-set-name") }));
        // Deleting: from this step on, or the whole line it is on (the one
        // the document began with cannot go).
        let history = &self.session.history;
        if history.versions().get(&id).is_some_and(|v| v.from.is_some()) {
            let start = history.line_start(id);
            if start != Some(id) {
                let alone = history.with_all_after(id).len() == 1;
                entries.push(item(DELETE_FROM, if alone { tr!("history-delete-step") } else { tr!("history-delete-from") }));
            }
            if start.is_some() {
                entries.push(item(DELETE_LINE, tr!("history-delete-line")));
            }
        }
        self.history.menu_for = Some((id, canvases));
        self.pages.menu = Some(Menu::new(p, entries, self.window_size()));
        self.redraw();
    }

    fn canvas_name(&self, canvas: Id, version: u64) -> String {
        match self.session.doc.items().find(|(i, ..)| i.id == canvas) {
            Some((i, ..)) if i.loose => tr!("item-loose"),
            Some((i, ..)) => document::items::shown_name(i),
            None => self.session.history.versions().get(&version).and_then(|v| v.canvas.clone()).filter(|c| c.0 == canvas).map_or(String::new(), |c| c.1),
        }
    }

    pub fn history_menu_choose(&mut self, choice: u32) {
        let Some((id, canvases)) = self.history.menu_for.take() else { return };
        match choice {
            GO => self.go_to_version(id),
            DELETE_FROM => self.ask_delete_branch(id),
            DELETE_LINE => {
                if let Some(start) = self.session.history.line_start(id) {
                    self.ask_delete_branch(start);
                }
            }
            SET_NAME => {
                self.history.naming = Some(id);
                let name = self.session.history.versions().get(&id).and_then(|v| v.name.clone()).unwrap_or_default();
                let mut field = ui::TextField::small(name);
                field.key(ui::FieldKey::SelectAll, false, false);
                self.right.state.editing = Some((NAME, field));
            }
            _ => {
                let beside = choice >= BESIDE;
                let Some(&canvas) = canvases.get((choice - if beside { BESIDE } else { ONLY }) as usize) else { return };
                let time = self.session.history.versions().get(&id).map_or(0, |v| v.time);
                let name = beside.then(|| format!("{} · {}", self.canvas_name(canvas, id), clock(time)));
                let home = self.session.doc.item.id;
                self.change_state(|app| Ok(app.session.bring_back_canvas(id, canvas, name)));
                if self.session.doc.item.id != home {
                    self.fit_view();
                }
            }
        }
        self.redraw();
    }

    /// Deleting a step and everything after it: asked first, with what goes.
    fn ask_delete_branch(&mut self, id: u64) {
        let history = &self.session.history;
        let all = history.with_all_after(id);
        let named: Vec<String> = all.iter().filter_map(|id| history.versions().get(id)?.name.clone()).collect();
        let mut text = tr!("history-delete-text", count = all.len());
        if !named.is_empty() {
            text = format!("{text} {}", tr!("history-delete-named", names = named.join(", ")));
        }
        if all.contains(&history.here()) {
            text = format!("{text} {}", tr!("history-delete-here"));
        }
        self.ask(&tr!("history-delete-ask"), &text, &[tr!("button-cancel"), tr!("history-delete-do")], move |app, choice| {
            if choice == Some(1) && !app.canvas.tool.is_moving() {
                app.finish_text_edit();
                let canvas = app.session.doc.item.id;
                app.change_state(|app| Ok(app.session.delete_branch(id)));
                if app.session.doc.item.id != canvas {
                    app.fit_view();
                }
            }
        });
    }

    fn go_to_version(&mut self, id: u64) {
        if self.canvas.tool.is_moving() || id == self.session.history.here() {
            return;
        }
        self.finish_text_edit();
        let canvas = self.session.doc.item.id;
        self.change_state(|app| Ok(app.session.go_to_version(id)));
        // On another canvas: it may be anywhere.
        if self.session.doc.item.id != canvas {
            self.fit_view();
        }
    }

    /// The document's switch: is the history kept in its file?
    fn switch_keeping(&mut self) {
        if self.session.keeping() != Keeping::Yes {
            self.session.keep_history(true, false);
            self.changed();
            return;
        }
        self.ask(&tr!("history-off"), &tr!("history-off-text"), &[tr!("history-off-keep"), tr!("history-off-delete"), tr!("button-cancel")], |app, choice| {
            if let Some(i @ (0 | 1)) = choice {
                app.session.keep_history(false, i == 1);
                app.changed();
            }
        });
    }

    fn ask_clear_history(&mut self) {
        let (count, bytes) = self.session.old_versions();
        if count == 0 {
            return self.toast(&tr!("history-nothing-to-clear"));
        }
        let text = if bytes > 0 { tr!("history-clear-text", count = count, size = size_text(bytes)) } else { tr!("history-clear-text-window", count = count) };
        self.ask(&tr!("history-clear-ask"), &text, &[tr!("button-cancel"), tr!("history-clear-do")], |app, choice| {
            if choice == Some(1) {
                app.finish_text_edit();
                app.session.clear_versions();
                app.history.scroll = 0.0;
                app.canvas.save_at.get_or_insert_with(std::time::Instant::now);
                app.update_overlay();
            }
        });
    }
}
