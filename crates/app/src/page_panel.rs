//! The right panel with nothing selected (Step 13d-2): the page settings,
//! as decided in Steps 10c and 11d, in sections that fold away (remembered):
//! Document size (preset list, W/H, upright/sideways), This page (its own
//! size, Reset), Facing pages, Margins (own for this page, link), Bleed
//! (link), Columns and rows, Guides (ready-made grids, a grid of columns and
//! rows fitted to the margins or the page, remove the grid, clear the
//! hand-made guides). Every change is one undo step.

use document::numbers::Across;
use editor::page_numbers::Change as NumberChange;
use crate::App;
use document::edit::Command;
use document::model::{GridFit, GridPattern, GuideGrid};
use document::scale::{scale_document, Ratio};
use document::units::{Density, Length};
use editor::input::parse_length_at;
use editor::pagesize::{self, SizeChange, PRESETS};
use ui::{icon, tr, ChoiceOption, Control, Icon, Menu, MenuItem};

// Control ids (200 and up: page settings).
const SEC_SIZE: u32 = 200;
const SEC_PAGE: u32 = 201;
const SEC_MARGINS: u32 = 202;
const SEC_GRID: u32 = 203;
const SEC_BLEED: u32 = 204;
const SEC_GUIDES: u32 = 205;
const DOC_PRESET: u32 = 210;
const DOC_W: u32 = 211;
const DOC_H: u32 = 212;
const DOC_TURN: u32 = 213;
/// Pixel density (Step 20): the ppi field, its ready-made values, the px
/// fold-out (closed by default) and the size on paper inside it.
const DOC_PPI: u32 = 214;
const PPI_PRESET: u32 = 215;
const SEC_PIXELS: u32 = 216;
const PAPER_W: u32 = 217;
const PAPER_H: u32 = 218;
/// The link between width and height (document, paper and page sizes).
const SIZE_LINK: u32 = 219;
const PPI_PRESETS: [f64; 4] = [72.0, 96.0, 150.0, 300.0];
/// The fold-out's name in `folded_sections` (there: OPEN, it starts closed).
const PIXELS_OPEN: &str = "pixels-open";
const PAGE_PRESET: u32 = 220;
const PAGE_W: u32 = 221;
const PAGE_H: u32 = 222;
const PAGE_TURN: u32 = 223;
const PAGE_RESET: u32 = 224;
const FACING: u32 = 230;
const OWN_AIDS: u32 = 240;
/// Margins: top, bottom, inside, outside (241..244).
const MARGIN: u32 = 241;
const MARGIN_LINK: u32 = 245;
/// Columns, column gap, rows, row gap (250..253).
const GRID: u32 = 250;
/// Bleed: top, bottom, inside, outside (260..263).
const BLEED: u32 = 260;
const BLEED_LINK: u32 = 264;
const READY: u32 = 270;
/// The guide grid: columns, column gap, rows, row gap (280..283).
const GUIDE_GRID: u32 = 280;
const GUIDE_FIT: u32 = 284;
const GUIDE_REMOVE: u32 = 285;
const GUIDE_CLEAR: u32 = 286;
/// Page numbering (Step 21c-2): start again here, the start number, its style.
const NUMBER_START: u32 = 290;
const NUMBER_AT: u32 = 291;
const NUMBER_STYLE: u32 = 292;
/// Automatic page numbers of the master being edited (Step 21c-3): the
/// section, on/off, top/bottom, inside/center/outside, words, distance.
const SEC_NUMBERS: u32 = 293;
const AUTO_SHOW: u32 = 294;
const AUTO_BOTTOM: u32 = 295;
const AUTO_ACROSS: u32 = 296;
const AUTO_TEXT: u32 = 297;
const AUTO_DISTANCE: u32 = 298;
/// Menu entries of the preset lists: document 1000 + i, this page 1100 + i.
const MENU_DOC: u32 = 1000;
const MENU_PAGE: u32 = 1100;

pub fn is_page_id(id: u32) -> bool {
    (200..400).contains(&id)
}

pub fn is_page_menu(id: u32) -> bool {
    (MENU_DOC..MENU_PAGE + 100).contains(&id)
}

/// The three numbers of a px document's size (Step 20b): pixels, ppi and
/// the size on paper. Typing one changes the one of the other two that was
/// typed longest ago (owner's answer 7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Qty {
    Pixels,
    Ppi,
    Paper,
}

/// Most recently typed first. At the start the pixels count most and the
/// size on paper least: typing px moves the size on paper, typing a ppi
/// moves the size on paper, typing a size on paper moves the ppi.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PxOrder(pub [Qty; 3]);

impl Default for PxOrder {
    fn default() -> Self {
        PxOrder([Qty::Pixels, Qty::Ppi, Qty::Paper])
    }
}

impl PxOrder {
    /// The number that follows when `typed` is typed: the other one typed
    /// longest ago.
    pub fn follower(&self, typed: Qty) -> Qty {
        *self.0.iter().rev().find(|q| **q != typed).expect("three numbers")
    }

    /// `typed` was just typed.
    pub fn typed(&mut self, typed: Qty) {
        let rest: Vec<Qty> = self.0.iter().copied().filter(|q| *q != typed).collect();
        self.0 = [typed, rest[0], rest[1]];
    }
}

/// `a * b / (c * d)` as a density (lowest terms; approximated only when it
/// would not stay within `Density::LIMIT`).
fn density_of(a: i64, b: i64, c: i64, d: i64) -> Option<Density> {
    Density::from_fraction(a as i128 * b as i128, c as i128 * d as i128)
}

/// `size` with one side (`width` or not) set to `v` and the other in
/// proportion (rounded once to the length unit).
fn proportional(size: document::model::Size, width: bool, v: Length) -> document::model::Size {
    let scale = |other: Length, along: Length| Ratio::reduced(v.units() as i128, along.units() as i128).map_or(other, |r| r.of(other));
    if width {
        document::model::Size { width: v, height: scale(size.height, size.width) }
    } else {
        document::model::Size { width: scale(size.width, size.height), height: v }
    }
}

/// A px count typed (or dragged), as the length it has at `density`, back as
/// a whole number of 1/1000 px (a typed "1920" is exactly 1920 px, even when
/// the length it went through was rounded to the length unit).
fn milli_pixels(density: Density, v: Length) -> i64 {
    (density.pixels_in(v) * 1000.0).round() as i64
}

/// A ppi value for showing: up to 3 decimals, "ppi" after it.
fn format_ppi(ppi: f64) -> String {
    let t = format!("{ppi:.3}");
    format!("{} ppi", t.trim_end_matches('0').trim_end_matches('.'))
}

/// The most a ppi count may be dragged to.
pub fn page_count_max(id: u32) -> u32 {
    match id {
        DOC_PPI => 10_000,
        NUMBER_AT => document::model::Section::MAX_START,
        _ => 1000,
    }
}

/// The ready-made words of a page number, with `n` and `count` put in.
fn number_words(n: &str, count: &str) -> [String; 4] {
    [
        n.to_string(),
        tr!("page-number-words-page", n = n.to_string()),
        tr!("page-number-words-of", n = n.to_string(), count = count.to_string()),
        tr!("page-number-words-page-of", n = n.to_string(), count = count.to_string()),
    ]
}

/// The same with the page number and page count characters.
fn number_texts() -> [String; 4] {
    use document::text::{PAGE_COUNT, PAGE_NUMBER};
    number_words(&PAGE_NUMBER.to_string(), &PAGE_COUNT.to_string())
}

const ROW: f64 = 32.0;
const FIELD_H: f64 = 26.0;

/// The ready-made guide grids (in the margins).
const READY_MADE: [&str; 5] = ["½", "⅓", "guides-golden", "guides-6-col", "guides-12-col"];

impl App {
    fn folded(&self, name: &str) -> bool {
        self.settings.folded_sections.iter().any(|s| s == name)
    }

    /// The guide grid fields' values: the page's grid of columns and rows, or
    /// one column and row with the page's gaps.
    fn guide_divide(&self) -> (u32, Length, u32, Length, GridFit) {
        let doc = &self.session.doc;
        let page = self.viewport.page.min(doc.pages.len().saturating_sub(1));
        let aids = document::aids::grid_of(doc, page);
        match doc.pages.get(page).and_then(|p| p.guide_grid) {
            Some(GuideGrid { pattern: GridPattern::Divide { columns, column_gap, rows, row_gap }, fit }) => (columns, column_gap, rows, row_gap, fit),
            Some(g) => (1, aids.column_gap, 1, aids.row_gap, g.fit),
            None => (1, aids.column_gap, 1, aids.row_gap, GridFit::Margins),
        }
    }

    /// The page settings' controls, from `y` down.
    pub fn page_controls(&self, c: &mut Vec<Control>, mut y: f64, left: f64, right: f64) {
        let doc = &self.session.doc;
        let page = self.viewport.page.min(doc.pages.len().saturating_sub(1));
        let Some(info) = pagesize::info(doc, page) else { return };
        let unit = doc.unit();
        let row = |y: f64| [left, y + (ROW - FIELD_H) / 2.0, right, y + (ROW + FIELD_H) / 2.0];
        let section = |id: u32, text: String, name: &str, y: &mut f64, c: &mut Vec<Control>| -> bool {
            let open = !self.folded(name);
            c.push(Control::Section { id, rect: [left - 4.0, *y + 2.0, right, *y + ROW - 2.0], text, open });
            *y += ROW;
            open
        };
        // Two labelled length fields side by side, room for a button at the end.
        let pair = |a: (u32, &str, String), b: (u32, &str, String), y: f64, end: f64, label_w: f64, c: &mut Vec<Control>| {
            let r = row(y);
            let half = (r[2] - end - r[0] - 8.0) / 2.0;
            for (i, (id, label, text)) in [a, b].into_iter().enumerate() {
                let x0 = r[0] + i as f64 * (half + 8.0);
                c.push(Control::Field { id, rect: [x0 + label_w, r[1], x0 + half, r[3]], text, label: Some((label.to_string(), [x0, r[1], x0 + label_w - 2.0, r[3]])), scrub: true });
            }
        };
        // The width-height link at the end of a size row.
        let link = |y: f64, c: &mut Vec<Control>| {
            let r = row(y);
            c.push(Control::IconButton {
                id: SIZE_LINK,
                rect: [right - 26.0, r[1], right, r[3]],
                icon: icon(if self.right.size_linked { Icon::Link } else { Icon::Unlink }),
                active: self.right.size_linked,
                tip: tr!("panel-link-size"),
            });
        };
        let preset_text = |size: document::model::Size| match pagesize::preset_of(size) {
            Some(i) => format!("{} \u{25BE}", pagesize::preset_label(i, unit)),
            None => format!("{} \u{25BE}", tr!("page-custom")),
        };
        let turn = |id: u32, size: document::model::Size, y: f64, c: &mut Vec<Control>| {
            let r = row(y);
            let options = [tr!("page-upright"), tr!("page-sideways")].into_iter().map(|t| ChoiceOption { icon: None, text: Some(t), tip: String::new() }).collect();
            c.push(Control::Choice { id, rect: r, options, selected: Some(pagesize::is_sideways(size) as usize) });
        };

        y = self.detached_rows(c, crate::items::OF_MASTER, y, left, right);
        if self.nothing_selected() {
            for line in crate::text_panel::wrap(&tr!("nothing-selected-hint"), right - left) {
                c.push(Control::Note { rect: [left, y, right, y + 20.0], text: line, dim: true });
                y += 20.0;
            }
            return;
        }
        if doc.item.loose {
            // Loose objects have no page to set up.
            for line in crate::text_panel::wrap(&tr!("item-loose-hint"), right - left) {
                c.push(Control::Note { rect: [left, y, right, y + 20.0], text: line, dim: true });
                y += 20.0;
            }
            return;
        }
        // Page numbers of the master being edited.
        if doc.editing.is_some() && section(SEC_NUMBERS, tr!("page-numbers"), "page-numbers", &mut y, c) {
            let choice = |id: u32, texts: Vec<String>, selected: Option<usize>, y: f64, c: &mut Vec<Control>| {
                let options = texts.into_iter().map(|t| ChoiceOption { icon: None, text: Some(t), tip: String::new() }).collect();
                c.push(Control::Choice { id, rect: row(y), options, selected });
            };
            let state = editor::page_numbers::read(doc);
            c.push(Control::Toggle { id: AUTO_SHOW, rect: row(y), label: tr!("page-numbers-show"), on: state.is_some() });
            y += ROW;
            if let Some(s) = state {
                choice(AUTO_TEXT, number_words("3", "12").to_vec(), number_texts().iter().position(|t| *t == s.text), y, c);
                y += ROW;
                choice(AUTO_BOTTOM, vec![tr!("side-top"), tr!("side-bottom")], Some(s.bottom as usize), y, c);
                y += ROW;
                let (first, last) = if info.facing { (tr!("side-inside"), tr!("side-outside")) } else { (tr!("side-left"), tr!("side-right")) };
                choice(AUTO_ACROSS, vec![first, tr!("side-center"), last], Across::ALL.iter().position(|x| *x == s.across), y, c);
                y += ROW;
                let r = row(y);
                let label_w = 86.0;
                c.push(Control::Field { id: AUTO_DISTANCE, rect: [r[0] + label_w, r[1], r[2], r[3]], text: unit.format(s.distance), label: Some((tr!("page-numbers-distance"), [r[0], r[1], r[0] + label_w - 2.0, r[3]])), scrub: true });
                y += ROW;
            }
            y += 4.0;
        }
        // Document size.
        if section(SEC_SIZE, tr!("page-document-size"), "size", &mut y, c) {
            c.push(Control::Button { id: DOC_PRESET, rect: row(y), text: preset_text(info.document) });
            y += ROW;
            pair((DOC_W, &tr!("size-w"), unit.format(info.document.width)), (DOC_H, &tr!("size-h"), unit.format(info.document.height)), y, 30.0, 18.0, c);
            link(y, c);
            y += ROW;
            turn(DOC_TURN, info.document, y, c);
            y += ROW;
            // Pixel density: in physical units always shown, with the size in
            // px greyed below; in px a fold-out with the ppi and the size on
            // paper (all three can be typed).
            let density = doc.density();
            let ppi_rows = |y: &mut f64, c: &mut Vec<Control>| {
                let r = row(*y);
                let label_w = 86.0;
                c.push(Control::Field { id: DOC_PPI, rect: [r[0] + label_w, r[1], r[2], r[3]], text: format_ppi(density.ppi()), label: Some((tr!("page-ppi"), [r[0], r[1], r[0] + label_w - 2.0, r[3]])), scrub: true });
                *y += ROW;
                let names: Vec<ChoiceOption> = PPI_PRESETS.iter().map(|v| ChoiceOption { icon: None, text: Some(format!("{v}")), tip: format_ppi(*v) }).collect();
                let selected = PPI_PRESETS.iter().position(|v| (v - density.ppi()).abs() < 1e-9);
                c.push(Control::Choice { id: PPI_PRESET, rect: [r[0] + label_w, *y + (ROW - FIELD_H) / 2.0, r[2], *y + (ROW + FIELD_H) / 2.0], options: names, selected });
                *y = self.detached_rows(c, crate::items::OF_PPI, *y + ROW, left, right);
            };
            if unit.is_px() {
                let open = self.folded(PIXELS_OPEN);
                c.push(Control::Section { id: SEC_PIXELS, rect: [left, y + 2.0, right, y + ROW - 2.0], text: tr!("page-paper-and-ppi"), open });
                y += ROW;
                if open {
                    ppi_rows(&mut y, c);
                    let mm = document::units::Unit::Mm;
                    let paper = |l: Length| format!("{} mm", mm.format(l));
                    pair((PAPER_W, &tr!("size-w"), paper(info.document.width)), (PAPER_H, &tr!("size-h"), paper(info.document.height)), y, 30.0, 18.0, c);
                    link(y, c);
                    y += ROW;
                }
            } else {
                ppi_rows(&mut y, c);
                let px = document::units::Unit::Px(density);
                let r = row(y);
                let text = tr!("page-pixel-size", w = format!("{:.0}", px.of(info.document.width)), h = format!("{:.0}", px.of(info.document.height)));
                c.push(Control::Note { rect: [r[0] + 86.0, y, r[2], y + ROW], text, dim: true });
                y += ROW;
            }
            y += 4.0;
        }
        // This page.
        if section(SEC_PAGE, tr!("page-this-page", page = info.number), "page", &mut y, c) {
            if info.own_size {
                let r = row(y);
                c.push(Control::Note { rect: [r[0], y, r[0] + 120.0, y + ROW], text: tr!("page-own-size"), dim: true });
                c.push(Control::Button { id: PAGE_RESET, rect: [r[2] - 70.0, r[1], r[2], r[3]], text: tr!("page-reset") });
                y += ROW;
            }
            c.push(Control::Button { id: PAGE_PRESET, rect: row(y), text: preset_text(info.page) });
            y += ROW;
            pair((PAGE_W, &tr!("size-w"), unit.format(info.page.width)), (PAGE_H, &tr!("size-h"), unit.format(info.page.height)), y, 30.0, 18.0, c);
            link(y, c);
            y += ROW;
            turn(PAGE_TURN, info.page, y, c);
            y += ROW;
            // Page numbering (not on a master's sides).
            if doc.editing.is_none() {
                let section = doc.pages.get(page).and_then(|p| p.section);
                c.push(Control::Toggle { id: NUMBER_START, rect: row(y), label: tr!("page-start-numbering"), on: section.is_some() });
                y += ROW;
                match section {
                    Some(s) => {
                        let r = row(y);
                        let label_w = 54.0;
                        let field_r = r[0] + label_w + 56.0;
                        c.push(Control::Field { id: NUMBER_AT, rect: [r[0] + label_w, r[1], field_r, r[3]], text: s.start.to_string(), label: Some((tr!("page-start-at"), [r[0], r[1], r[0] + label_w - 2.0, r[3]])), scrub: true });
                        let options = document::model::PageNumberStyle::ALL
                            .iter()
                            .map(|st| ChoiceOption { icon: None, text: Some(st.write(1)), tip: tr!("page-number-style", example = format!("{}, {}, {}", st.write(1), st.write(2), st.write(3))) })
                            .collect();
                        let selected = document::model::PageNumberStyle::ALL.iter().position(|st| *st == s.style);
                        c.push(Control::Choice { id: NUMBER_STYLE, rect: [field_r + 8.0, r[1], r[2], r[3]], options, selected });
                        y += ROW;
                    }
                    None => {
                        let r = row(y);
                        let text = tr!("page-printed-number", number = document::pages::printed_number(&doc.pages, page));
                        c.push(Control::Note { rect: [r[0], y, r[2], y + ROW], text, dim: true });
                        y += ROW;
                    }
                }
            }
            y += 4.0;
        }
        let r = row(y);
        c.push(Control::Toggle { id: FACING, rect: [r[0], r[1], r[2], r[3]], label: tr!("page-facing"), on: info.facing });
        y += ROW + 4.0;

        // Margins.
        let (inside, outside) = if info.facing { (tr!("side-inside"), tr!("side-outside")) } else { (tr!("side-left"), tr!("side-right")) };
        let own = info.page_margins.is_some() || info.page_grid.is_some();
        if section(SEC_MARGINS, tr!("page-margins"), "margins", &mut y, c) {
            // A master being edited has its own margins (no switch).
            if self.session.doc.editing.is_none() {
                let r = row(y);
                c.push(Control::Toggle { id: OWN_AIDS, rect: r, label: tr!("page-own-aids", page = info.number), on: own });
                y += ROW;
            }
            let m = info.page_margins.unwrap_or(info.margins);
            pair((MARGIN, &tr!("side-top"), unit.format(m.top)), (MARGIN + 1, &tr!("side-bottom"), unit.format(m.bottom)), y, 30.0, 54.0, c);
            y += ROW;
            pair((MARGIN + 2, &inside, unit.format(m.inside)), (MARGIN + 3, &outside, unit.format(m.outside)), y, 30.0, 54.0, c);
            let r = row(y - ROW);
            c.push(Control::IconButton {
                id: MARGIN_LINK,
                rect: [right - 26.0, r[1] + ROW / 2.0, right, r[3] + ROW / 2.0],
                icon: icon(if self.right.margins_linked { Icon::Link } else { Icon::Unlink }),
                active: self.right.margins_linked,
                tip: tr!("link-all-four"),
            });
            y += ROW + 4.0;
        }
        // Bleed.
        if section(SEC_BLEED, tr!("page-bleed"), "bleed", &mut y, c) {
            let b = info.bleed;
            pair((BLEED, &tr!("side-top"), unit.format(b.top)), (BLEED + 1, &tr!("side-bottom"), unit.format(b.bottom)), y, 30.0, 54.0, c);
            y += ROW;
            pair((BLEED + 2, &inside, unit.format(b.inside)), (BLEED + 3, &outside, unit.format(b.outside)), y, 30.0, 54.0, c);
            let r = row(y - ROW);
            c.push(Control::IconButton {
                id: BLEED_LINK,
                rect: [right - 26.0, r[1] + ROW / 2.0, right, r[3] + ROW / 2.0],
                icon: icon(if self.right.bleed_linked { Icon::Link } else { Icon::Unlink }),
                active: self.right.bleed_linked,
                tip: tr!("link-all-four"),
            });
            y += ROW + 4.0;
        }
        // Columns and rows (inside the margins).
        if section(SEC_GRID, tr!("page-columns-rows"), "grid", &mut y, c) {
            let g = info.page_grid.unwrap_or(info.grid);
            pair((GRID, &tr!("grid-columns"), g.columns.to_string()), (GRID + 1, &tr!("grid-gap"), unit.format(g.column_gap)), y, 0.0, 58.0, c);
            y += ROW;
            pair((GRID + 2, &tr!("grid-rows"), g.rows.to_string()), (GRID + 3, &tr!("grid-gap"), unit.format(g.row_gap)), y, 0.0, 58.0, c);
            y += ROW + 4.0;
        }
        // Guides.
        if section(SEC_GUIDES, tr!("page-guides", page = info.number), "guides", &mut y, c) {
            let current = doc.pages.get(page).and_then(|p| p.guide_grid);
            let selected = match current.map(|g| g.pattern) {
                Some(GridPattern::Halves) => Some(0),
                Some(GridPattern::Thirds) => Some(1),
                Some(GridPattern::Golden) => Some(2),
                Some(GridPattern::Divide { columns: 6, rows: 1, .. }) => Some(3),
                Some(GridPattern::Divide { columns: 12, rows: 1, .. }) => Some(4),
                _ => None,
            };
            let options = READY_MADE.iter().map(|t| ChoiceOption { icon: None, text: Some(ui::i18n::tr(t)), tip: String::new() }).collect();
            c.push(Control::Choice { id: READY, rect: row(y), options, selected });
            y += ROW;
            let (cols, cgap, rows, rgap, fit) = self.guide_divide();
            pair((GUIDE_GRID, &tr!("grid-columns"), cols.to_string()), (GUIDE_GRID + 1, &tr!("grid-gap"), unit.format(cgap)), y, 0.0, 58.0, c);
            y += ROW;
            pair((GUIDE_GRID + 2, &tr!("grid-rows"), rows.to_string()), (GUIDE_GRID + 3, &tr!("grid-gap"), unit.format(rgap)), y, 0.0, 58.0, c);
            y += ROW;
            let options = [tr!("guides-in-margins"), tr!("guides-on-page")].into_iter().map(|t| ChoiceOption { icon: None, text: Some(t), tip: String::new() }).collect();
            c.push(Control::Choice { id: GUIDE_FIT, rect: row(y), options, selected: Some((fit == GridFit::Page) as usize) });
            y += ROW;
            let r = row(y);
            let half = (r[2] - r[0] - 8.0) / 2.0;
            c.push(Control::Button { id: GUIDE_REMOVE, rect: [r[0], r[1], r[0] + half, r[3]], text: tr!("guides-remove-grid") });
            c.push(Control::Button { id: GUIDE_CLEAR, rect: [r[0] + half + 8.0, r[1], r[2], r[3]], text: tr!("guides-clear") });
        }
    }

    // --- Changes ---------------------------------------------------------------------

    fn current_page_index(&self) -> usize {
        self.viewport.page.min(self.session.doc.pages.len().saturating_sub(1))
    }

    /// The page whose margins and columns change: the current one if it has
    /// its own, otherwise the document's (None).
    fn aids_target(&self) -> Option<usize> {
        let page = self.current_page_index();
        let doc = &self.session.doc;
        let p = doc.pages.get(page)?;
        // A master being edited (Step 21b): always its own side's; a page
        // whose master has its own: the page's (the document's would not show).
        let master_own = doc.master_page(page).is_some_and(|m| m.margins.is_some() || m.grid.is_some());
        (doc.editing.is_some() || master_own || p.margins.is_some() || p.grid.is_some()).then_some(page)
    }

    /// A length field's value now (for dragging its label).
    pub fn page_value(&self, id: u32) -> Option<Length> {
        let doc = &self.session.doc;
        let page = self.current_page_index();
        let info = pagesize::info(doc, page)?;
        let m = info.page_margins.unwrap_or(info.margins);
        let g = info.page_grid.unwrap_or(info.grid);
        let (_, cgap, _, rgap, _) = self.guide_divide();
        Some(match id {
            DOC_W | PAPER_W => info.document.width,
            DOC_H | PAPER_H => info.document.height,
            PAGE_W => info.page.width,
            PAGE_H => info.page.height,
            x if x == MARGIN => m.top,
            x if x == MARGIN + 1 => m.bottom,
            x if x == MARGIN + 2 => m.inside,
            x if x == MARGIN + 3 => m.outside,
            x if x == GRID + 1 => g.column_gap,
            x if x == GRID + 3 => g.row_gap,
            x if x == BLEED => info.bleed.top,
            x if x == BLEED + 1 => info.bleed.bottom,
            x if x == BLEED + 2 => info.bleed.inside,
            x if x == BLEED + 3 => info.bleed.outside,
            AUTO_DISTANCE => editor::page_numbers::read(doc)?.distance,
            x if x == GUIDE_GRID + 1 => cgap,
            x if x == GUIDE_GRID + 3 => rgap,
            _ => return None,
        })
    }

    /// A count field's value now (columns, rows), for dragging its label.
    pub fn page_count(&self, id: u32) -> Option<u32> {
        let doc = &self.session.doc;
        let page = self.current_page_index();
        let g = document::aids::grid_of(doc, page);
        let (cols, _, rows, _, _) = self.guide_divide();
        match id {
            DOC_PPI => Some(doc.density().ppi().round().max(1.0) as u32),
            GRID => Some(g.columns),
            x if x == GRID + 2 => Some(g.rows),
            NUMBER_AT => doc.pages.get(page).and_then(|p| p.section).map(|s| s.start),
            GUIDE_GRID => Some(cols),
            x if x == GUIDE_GRID + 2 => Some(rows),
            _ => None,
        }
    }

    /// The command for a count typed (or dragged) into a page field.
    pub fn page_count_command(&self, id: u32, n: u32) -> Option<Command> {
        match id {
            DOC_PPI => self.ppi_command(n as f64),
            NUMBER_AT => {
                let page = self.session.doc.pages.get(self.current_page_index())?;
                let s = page.section?;
                let start = n.clamp(1, document::model::Section::MAX_START);
                (start != s.start).then_some(Command::SetSection { page: page.id, section: Some(document::model::Section { start, ..s }) })
            }
            x if x == GRID || x == GRID + 2 => pagesize::grid_command(&self.session.doc, self.aids_target(), (x - GRID) as u8, Some(n), None),
            x if x == GUIDE_GRID || x == GUIDE_GRID + 2 => {
                let (mut c, cg, mut r, rg, fit) = self.guide_divide();
                if x == GUIDE_GRID { c = n } else { r = n }
                self.guide_grid_command(c, cg, r, rg, fit)
            }
            _ => None,
        }
    }

    /// The command for a length typed (or dragged) into a page field.
    pub fn page_length_command(&self, id: u32, v: Length) -> Option<Command> {
        let doc = &self.session.doc;
        let page = self.current_page_index();
        let anchor = self.canvas.tool.reference;
        let sized = |size: document::model::Size, width: bool| {
            if self.right.size_linked { SizeChange::Exact(proportional(size, width, v)) } else if width { SizeChange::Width(v) } else { SizeChange::Height(v) }
        };
        let page_size = doc.pages.get(page).map(|p| p.size()).unwrap_or(doc.page_size);
        match id {
            DOC_W | PAPER_W | DOC_H | PAPER_H => self.px_rules().size(id, v).ok().flatten(),
            AUTO_DISTANCE => editor::page_numbers::change(doc, &NumberChange::Distance(Some(v))),
            PAGE_W => pagesize::command(doc, Some(page), sized(page_size, true), anchor),
            PAGE_H => pagesize::command(doc, Some(page), sized(page_size, false), anchor),
            x if (MARGIN..MARGIN + 4).contains(&x) => pagesize::margin_command(doc, self.aids_target(), (x - MARGIN) as u8, v, self.right.margins_linked),
            x if x == GRID + 1 || x == GRID + 3 => pagesize::grid_command(doc, self.aids_target(), (x - GRID) as u8, None, Some(v)),
            x if (BLEED..BLEED + 4).contains(&x) => pagesize::bleed_command(doc, (x - BLEED) as u8, v, self.right.bleed_linked),
            x if x == GUIDE_GRID + 1 || x == GUIDE_GRID + 3 => {
                let (c, mut cg, r, mut rg, fit) = self.guide_divide();
                if x == GUIDE_GRID + 1 { cg = v } else { rg = v }
                self.guide_grid_command(c, cg, r, rg, fit)
            }
            _ => None,
        }
    }

    /// The unit a page field's label drag steps in: the size on paper in
    /// mm, everything else in the document's unit.
    pub fn page_scrub_unit(&self, id: u32) -> document::units::Unit {
        if id == PAPER_W || id == PAPER_H { document::units::Unit::Mm } else { self.session.doc.unit() }
    }

    /// Remember that one of the three numbers was typed (or dragged).
    pub fn page_typed(&mut self, id: u32) {
        if let Some(q) = qty_of(&self.session.doc, id) {
            self.right.px_order.typed(q);
        }
    }

    /// The size rules with this window's state (order typed, link, reference point).
    fn px_rules(&self) -> PxRules<'_> {
        PxRules { doc: &self.session.doc, order: self.right.px_order, linked: self.right.size_linked, anchor: self.canvas.tool.reference }
    }

    fn ppi_command(&self, ppi: f64) -> Option<Command> {
        self.px_rules().ppi(ppi).ok().flatten()
    }

    /// Explain a refused document size or ppi (only for typed numbers and
    /// choices, never while a label is dragged).
    fn explain_refusal(&mut self, refusal: Refusal) {
        let text = match refusal {
            Refusal::Paper(size) => {
                let mm = document::units::Unit::Mm;
                tr!("page-size-refused", w = mm.format(size.width), h = mm.format(size.height))
            }
            Refusal::Ppi(ppi) => tr!("page-ppi-refused", ppi = format_ppi(ppi)),
        };
        self.toast(&text);
    }

    fn guide_grid_command(&self, columns: u32, column_gap: Length, rows: u32, row_gap: Length, fit: GridFit) -> Option<Command> {
        if !(1..=1000).contains(&columns) || !(1..=1000).contains(&rows) || column_gap.units() < 0 || row_gap.units() < 0 {
            return None;
        }
        let grid = GuideGrid { pattern: GridPattern::Divide { columns, column_gap, rows, row_gap }, fit };
        editor::guides::set_grid(&self.session.doc, self.current_page_index(), Some(grid))
    }

    /// Run a page command as one undo step.
    pub fn run_page_command(&mut self, command: Option<Command>) {
        // Guides made while they are hidden: show them (and the rulers).
        if command.as_ref().is_some_and(|c| matches!(c, Command::SetGuideGrid { grid: Some(_), .. })) {
            self.show_guides_and_rulers();
        }
        let session = &mut self.session;
        if command.is_some_and(|c| session.history.execute(&mut session.doc, c).is_ok()) {
            self.changed();
        }
        self.update_overlay();
    }

    /// A page field's typed text.
    pub fn page_commit(&mut self, id: u32, text: &str) {
        self.page_typed(id);
        let unit = self.session.doc.unit();
        let count = |t: &str| t.trim().parse::<u32>().ok();
        // The document size and the ppi: a refused number is explained.
        let rule = match id {
            // The ppi takes decimals and sums ("300", "300 ppi", "150*2").
            DOC_PPI => {
                let t = text.trim().trim_end_matches("ppi").trim_end_matches("dpi").trim();
                editor::input::parse_number(t).map(|v| self.px_rules().ppi(v))
            }
            // The size on paper: plain numbers in mm.
            PAPER_W | PAPER_H => parse_length_at(text, document::units::Unit::Mm, self.session.doc.density()).ok().map(|v| self.px_rules().size(id, v)),
            DOC_W | DOC_H => parse_length_at(text, unit, self.session.doc.density()).ok().map(|v| self.px_rules().size(id, v)),
            _ => None,
        };
        if let Some(rule) = rule {
            match rule {
                Ok(command) => self.run_page_command(command),
                Err(refusal) => {
                    self.explain_refusal(refusal);
                    self.update_overlay();
                }
            }
            return;
        }
        let command = match self.page_count(id) {
            // Emptied: back to the middle of the margin.
            None if id == AUTO_DISTANCE && text.trim().is_empty() => editor::page_numbers::change(&self.session.doc, &NumberChange::Distance(None)),
            Some(_) => count(text).and_then(|n| self.page_count_command(id, n)),
            // The size on paper: plain numbers in mm.
            None if id == PAPER_W || id == PAPER_H => parse_length_at(text, document::units::Unit::Mm, self.session.doc.density()).ok().and_then(|v| self.page_length_command(id, v)),
            None => parse_length_at(text, unit, self.session.doc.density()).ok().and_then(|v| self.page_length_command(id, v)),
        };
        self.run_page_command(command);
    }

    /// A click on a page control (sections fold, buttons act, presets open their list).
    pub fn page_click(&mut self, id: u32) {
        let page = self.current_page_index();
        let anchor = self.canvas.tool.reference;
        match id {
            SEC_NUMBERS | SEC_SIZE | SEC_PAGE | SEC_MARGINS | SEC_GRID | SEC_BLEED | SEC_GUIDES | SEC_PIXELS => {
                let name = match id {
                    SEC_PIXELS => PIXELS_OPEN,
                    SEC_NUMBERS => "page-numbers",
                    SEC_SIZE => "size",
                    SEC_PAGE => "page",
                    SEC_MARGINS => "margins",
                    SEC_GRID => "grid",
                    SEC_BLEED => "bleed",
                    _ => "guides",
                };
                let folded = &mut self.settings.folded_sections;
                match folded.iter().position(|s| s == name) {
                    Some(i) => {
                        folded.remove(i);
                    }
                    None => folded.push(name.to_string()),
                }
                if let Err(e) = self.settings.save() {
                    eprintln!("Could not save the settings: {e}");
                }
                self.redraw();
            }
            DOC_PRESET | PAGE_PRESET => {
                let base = if id == DOC_PRESET { MENU_DOC } else { MENU_PAGE };
                let unit = self.session.doc.unit();
                let items = (0..PRESETS.len())
                    .map(|i| MenuItem { id: base + i as u32, label: pagesize::preset_label(i, unit), shortcut: String::new(), enabled: true, picture: None })
                    .collect();
                let rect = self.right_controls().controls.iter().find(|c| matches!(c, Control::Button { id: b, .. } if *b == id)).map(|c| c.rect());
                let rect = rect.unwrap_or([self.mouse.0, self.mouse.1, self.mouse.0, self.mouse.1]);
                self.pages.menu = Some(Menu::at_button(rect, items, self.window_size()));
                self.redraw();
            }
            PAGE_RESET => {
                let command = pagesize::reset(&self.session.doc, page, anchor);
                self.run_page_command(command);
            }
            FACING => {
                let on = !self.session.doc.facing_pages;
                self.run_page_command(Some(Command::SetFacingPages { on }));
                self.viewport.fit();
            }
            AUTO_SHOW => {
                let on = editor::page_numbers::read(&self.session.doc).is_none();
                let command = editor::page_numbers::show(&mut self.session.doc, on, &number_texts()[0]);
                self.run_page_command(command);
            }
            NUMBER_START => {
                // The page list's menu does the same.
                let on = self.session.doc.pages.get(page).is_some_and(|p| p.section.is_some());
                self.start_numbering(!on);
            }
            OWN_AIDS => {
                let own = self.session.doc.pages.get(page).is_some_and(|p| p.margins.is_some() || p.grid.is_some());
                let command = pagesize::own_aids(&self.session.doc, page, !own);
                self.run_page_command(command);
            }
            MARGIN_LINK => self.right.margins_linked = !self.right.margins_linked,
            SIZE_LINK => self.right.size_linked = !self.right.size_linked,
            BLEED_LINK => self.right.bleed_linked = !self.right.bleed_linked,
            GUIDE_REMOVE => {
                let command = editor::guides::set_grid(&self.session.doc, page, None);
                self.run_page_command(command);
            }
            GUIDE_CLEAR => {
                let command = editor::guides::clear(&self.session.doc, page);
                self.run_page_command(command);
            }
            _ => {}
        }
    }

    /// A choice button of the page settings.
    pub fn page_choose(&mut self, id: u32, i: usize) {
        self.page_typed(id);
        let page = self.current_page_index();
        let anchor = self.canvas.tool.reference;
        let command = match id {
            PPI_PRESET => match PPI_PRESETS.get(i).map(|v| self.px_rules().ppi(*v)) {
                Some(Err(refusal)) => {
                    self.explain_refusal(refusal);
                    None
                }
                rule => rule.and_then(|r| r.ok().flatten()),
            },
            AUTO_BOTTOM => editor::page_numbers::change(&self.session.doc, &NumberChange::Bottom(i == 1)),
            AUTO_ACROSS => Across::ALL.get(i).and_then(|a| editor::page_numbers::change(&self.session.doc, &NumberChange::Across(*a))),
            AUTO_TEXT => number_texts().get(i).and_then(|t| editor::page_numbers::change(&self.session.doc, &NumberChange::Text(t.clone()))),
            NUMBER_STYLE => {
                let p = self.session.doc.pages.get(page);
                match (p.map(|p| p.id), p.and_then(|p| p.section), document::model::PageNumberStyle::ALL.get(i)) {
                    (Some(id), Some(s), Some(&style)) if s.style != style => Some(Command::SetSection { page: id, section: Some(document::model::Section { style, ..s }) }),
                    _ => None,
                }
            }
            DOC_TURN => pagesize::command(&self.session.doc, None, SizeChange::Sideways(i == 1), anchor),
            PAGE_TURN => pagesize::command(&self.session.doc, Some(page), SizeChange::Sideways(i == 1), anchor),
            READY => {
                let aids = document::aids::grid_of(&self.session.doc, page);
                let pattern = match i {
                    0 => GridPattern::Halves,
                    1 => GridPattern::Thirds,
                    2 => GridPattern::Golden,
                    3 => GridPattern::Divide { columns: 6, column_gap: aids.column_gap, rows: 1, row_gap: Length::from_units(0) },
                    _ => GridPattern::Divide { columns: 12, column_gap: aids.column_gap, rows: 1, row_gap: Length::from_units(0) },
                };
                editor::guides::set_grid(&self.session.doc, page, Some(GuideGrid { pattern, fit: GridFit::Margins }))
            }
            GUIDE_FIT => {
                let fit = if i == 1 { GridFit::Page } else { GridFit::Margins };
                let grid = self.session.doc.pages.get(page).and_then(|p| p.guide_grid);
                match grid {
                    Some(g) => editor::guides::set_grid(&self.session.doc, page, Some(GuideGrid { fit, ..g })),
                    None => {
                        let (c, cg, r, rg, _) = self.guide_divide();
                        self.guide_grid_command(c, cg, r, rg, fit)
                    }
                }
            }
            _ => None,
        };
        self.run_page_command(command);
    }

    /// A preset was chosen in the list.
    pub fn page_menu_choose(&mut self, id: u32) {
        let anchor = self.canvas.tool.reference;
        let (page, i) = if id >= MENU_PAGE { (Some(self.current_page_index()), id - MENU_PAGE) } else { (None, id - MENU_DOC) };
        let command = pagesize::command(&self.session.doc, page, SizeChange::Preset(i as usize), anchor);
        self.run_page_command(command);
    }
}

/// Which of a px document's three numbers a field is (None: not one).
fn qty_of(doc: &document::model::Document, id: u32) -> Option<Qty> {
    if !doc.unit().is_px() {
        return None;
    }
    match id {
        DOC_W | DOC_H => Some(Qty::Pixels),
        DOC_PPI | PPI_PRESET => Some(Qty::Ppi),
        PAPER_W | PAPER_H => Some(Qty::Paper),
        _ => None,
    }
}

/// The rules for the document size, the ppi and (in px) the size on paper:
/// what a typed (or dragged) number changes. Kept apart from the window so
/// tests can type long sequences.
pub struct PxRules<'a> {
    pub doc: &'a document::model::Document,
    pub order: PxOrder,
    pub linked: bool,
    pub anchor: editor::snap::RefPoint,
}

/// Why a typed number was refused: the page would leave PDF's limits on
/// paper (1.06 to 5080 mm a side; the size it would have had), or the ppi
/// would leave 1 to 10,000.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Refusal {
    Paper(document::model::Size),
    Ppi(f64),
}

/// Ok(None): nothing changes.
pub type Rule = Result<Option<Command>, Refusal>;

impl PxRules<'_> {
    /// A new pixel density. In physical units the size on paper stays and
    /// the px numbers follow (answer 2); in px the number typed longest ago
    /// follows: the px numbers (the same), or the size on paper (the whole
    /// document scales, pixels kept).
    pub fn ppi(&self, ppi: f64) -> Rule {
        let doc = self.doc;
        if !(1.0..=10_000.0).contains(&ppi) {
            return Err(Refusal::Ppi(ppi));
        }
        let Some(d) = Density::from_ppi(ppi) else { return Ok(None) };
        if doc.density() == d {
            return Ok(None);
        }
        if doc.unit().is_px() && self.order.follower(Qty::Ppi) == Qty::Paper {
            let Some(r) = Ratio::keeping_pixels(doc.density(), d) else { return Ok(None) };
            return self.check(scale_document(doc, r, Some(d)));
        }
        Ok(Some(Command::SetPpi { ppi: Some(d) }))
    }

    /// The document size typed: `DOC_W`/`DOC_H` (in the document unit; in
    /// px a length at the current density) or `PAPER_W`/`PAPER_H` (px
    /// documents only).
    pub fn size(&self, id: u32, v: Length) -> Rule {
        if let Some(rule) = self.size_with_ppi(id, v) {
            return rule;
        }
        let width = id == DOC_W || id == PAPER_W;
        let size = self.doc.page_size;
        let new = if self.linked {
            proportional(size, width, v)
        } else if width {
            document::model::Size { width: v, ..size }
        } else {
            document::model::Size { height: v, ..size }
        };
        if !pagesize::within_limits(new) {
            return Err(Refusal::Paper(new));
        }
        Ok(pagesize::command(self.doc, None, SizeChange::Exact(new), self.anchor))
    }

    /// The command, unless the document it makes has a page outside PDF's
    /// limits or a ppi outside 1 to 10,000 (tried on a copy).
    fn check(&self, command: Command) -> Rule {
        let mut copy = self.doc.clone();
        if command.clone().apply(&mut copy).is_err() {
            return Ok(None);
        }
        let sizes = std::iter::once(copy.page_size).chain(copy.pages.iter().map(|p| p.size()));
        for size in sizes {
            if !pagesize::within_limits(size) {
                return Err(Refusal::Paper(size));
            }
        }
        let ppi = copy.density().ppi();
        if !(1.0..=10_000.0).contains(&ppi) {
            return Err(Refusal::Ppi(ppi));
        }
        Ok(Some(command))
    }

    /// The document size typed in px (`DOC_W`/`DOC_H`, as a length at the
    /// current density) or on paper (`PAPER_W`/`PAPER_H`) in a px document,
    /// when the ppi follows: px typed = the size on paper stays, the ppi
    /// becomes px / size; size on paper typed = the pixels stay, the ppi
    /// changes and the whole document scales. None = an ordinary page size
    /// change (the size on paper or the px follow).
    fn size_with_ppi(&self, id: u32, v: Length) -> Option<Rule> {
        let q = qty_of(self.doc, id)?;
        if q == Qty::Ppi || self.order.follower(q) != Qty::Ppi {
            return None;
        }
        let doc = self.doc;
        let old = doc.density();
        let width = id == DOC_W || id == PAPER_W;
        let along = if width { doc.page_size.width } else { doc.page_size.height };
        if v.units() <= 0 || along.units() <= 0 || v == along {
            return Some(Ok(None));
        }
        let command = match q {
            // New px over the same paper: density = old * v / along.
            // Linked: the other side's px follow the new ppi (the shape on
            // paper stays). Not linked: the other side keeps its px, so its
            // size on paper changes with the ppi.
            Qty::Pixels => density_of(milli_pixels(old, v), 1, 1000, along.units()).and_then(|d| {
                let ppi = Command::SetPpi { ppi: Some(d) };
                if self.linked {
                    return Some(ppi);
                }
                let r = Ratio::keeping_pixels(old, d)?;
                let size = doc.page_size;
                let other = if width { document::model::Size { height: r.of(size.height), ..size } } else { document::model::Size { width: r.of(size.width), ..size } };
                Some(match pagesize::command(doc, None, SizeChange::Exact(other), self.anchor) {
                    Some(resize) => Command::Batch(vec![ppi, resize]),
                    None if other == size => ppi,
                    // Outside the limits: refused by the check below.
                    None => Command::Batch(vec![ppi, Command::SetDocumentPageSize { size: other }]),
                })
            }),
            // The same px over new paper: density = old * along / v, all scaled by v / along.
            _ => {
                let d = density_of(old.pixels, along.units(), old.per.units(), v.units());
                let r = Ratio::reduced(v.units() as i128, along.units() as i128);
                d.zip(r).map(|(d, r)| scale_document(doc, r, Some(d)))
            }
        };
        Some(command.map_or(Ok(None), |c| self.check(c)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The owner's examples (answer 7): what follows depends on what was
    /// typed before.
    #[test]
    fn the_number_typed_longest_ago_follows() {
        // Size on paper, then the ppi: the pixels follow.
        let mut o = PxOrder::default();
        o.typed(Qty::Paper);
        assert_eq!(o.follower(Qty::Ppi), Qty::Pixels);
        // Pixels, then the ppi: the size on paper follows.
        let mut o = PxOrder::default();
        o.typed(Qty::Pixels);
        assert_eq!(o.follower(Qty::Ppi), Qty::Paper);
        // Size on paper, then pixels: the ppi follows.
        let mut o = PxOrder::default();
        o.typed(Qty::Paper);
        assert_eq!(o.follower(Qty::Pixels), Qty::Ppi);
        // Nothing typed yet: px typed moves the size on paper (an ordinary
        // page size change), a size on paper typed moves the ppi.
        let o = PxOrder::default();
        assert_eq!(o.follower(Qty::Pixels), Qty::Paper);
        assert_eq!(o.follower(Qty::Paper), Qty::Ppi);
    }

    #[test]
    fn a_street_screen_keeps_its_pixels_on_any_size_of_paper() {
        // 1920 px wide at 72 ppi, typed as 3000 mm on paper: still 1920 px.
        let old = Density::SCREEN;
        let along = old.length_of(1920.0);
        let v = Length::from_mm(3000.0);
        let d = density_of(old.pixels, along.units(), old.per.units(), v.units()).unwrap();
        assert_eq!(document::units::Unit::Px(d).of(v), 1920.0);
        let r = Ratio::reduced(v.units() as i128, along.units() as i128).unwrap();
        assert_eq!(r.of(along), v);
    }

    #[test]
    fn linked_sizes_keep_their_proportion() {
        let a4 = document::model::Size::a4();
        let double = proportional(a4, true, Length::from_mm(420.0));
        assert_eq!(double, document::model::Size::mm(420.0, 594.0));
        assert_eq!(proportional(double, false, Length::from_mm(297.0)), a4);
    }

    /// Typing pixels and sizes on paper one after another, many times (the
    /// ppi following each time), never gets stuck: the density stays within
    /// its limit and every typed number lands exactly.
    #[test]
    fn pixels_and_paper_typed_in_turns_never_get_stuck() {
        let mut d = Density::SCREEN;
        let mut width = Length::from_mm(210.0);
        let sizes = [123.4567, 3000.0, 17.3, 999.9999, 210.0, 1.5, 4567.8912];
        let pixels = [1920.0, 1234.567, 3.0, 99999.999, 595.0, 7.125, 4000.0];
        for round in 0..50 {
            // Pixels typed: the size on paper stays, the ppi follows.
            let px = pixels[round % pixels.len()];
            let v = d.length_of(px);
            d = density_of(milli_pixels(d, v), 1, 1000, width.units()).expect("pixels");
            assert!((d.pixels_in(width) - px).abs() < 1e-6, "round {round}: {} px, not {px}", d.pixels_in(width));
            // Size on paper typed: the pixels stay, the ppi follows.
            let before = d.pixels_in(width);
            let v = Length::from_mm(sizes[round % sizes.len()]);
            d = density_of(d.pixels, width.units(), d.per.units(), v.units()).expect("paper");
            width = Ratio::reduced(v.units() as i128, width.units() as i128).expect("ratio").of(width);
            assert_eq!(width, v);
            assert!((d.pixels_in(width) - before).abs() < 1e-6, "round {round}: pixels moved");
            assert!(d.pixels as i128 <= Density::LIMIT && d.per.units() as i128 <= Density::LIMIT);
        }
    }

    /// Long random sequences of typing px, sizes on paper and ppi (link on
    /// and off): every typed number must land, and the number typed just
    /// before it must stay. Prints every case that does not.
    #[test]
    fn every_typed_number_lands_and_the_one_before_stays() {
        use document::units::Unit;
        let mut seed: u64 = 0x2545F4914F6CDD1D;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut failures = Vec::new();
        let mut refused = 0;
        for run in 0..40 {
            let mut doc = crate::dialogs::blank_document(Unit::Px(Density::SCREEN));
            doc.ppi = Some(Density::SCREEN);
            let mut order = PxOrder::default();
            for step in 0..60 {
                let linked = next() % 2 == 0;
                let px = |d: &document::model::Document| (d.density().pixels_in(d.page_size.width), d.density().pixels_in(d.page_size.height));
                let mm = |d: &document::model::Document| (d.page_size.width.to_mm(), d.page_size.height.to_mm());
                let before = (px(&doc), mm(&doc), doc.density().ppi());
                let what = next() % 5;
                let (id, q, value) = match what {
                    0 | 1 => (if what == 0 { DOC_W } else { DOC_H }, Qty::Pixels, (next() % 8000 + 50) as f64),
                    2 | 3 => (if what == 2 { PAPER_W } else { PAPER_H }, Qty::Paper, (next() % 2000 + 20) as f64),
                    _ => (DOC_PPI, Qty::Ppi, (next() % 600 + 20) as f64),
                };
                let locked = order.0[0];
                order.typed(q);
                let rules = PxRules { doc: &doc, order, linked, anchor: editor::snap::RefPoint::TopLeft };
                let command = match q {
                    Qty::Ppi => rules.ppi(value),
                    Qty::Pixels => rules.size(id, doc.density().length_of(value)),
                    Qty::Paper => rules.size(id, Length::from_mm(value)),
                };
                let label = format!("run {run} step {step}: {q:?} {} = {value} (linked {linked}, locked {locked:?}) from px {:?} mm {:?} ppi {}", if id == DOC_W || id == PAPER_W { "W" } else if id == DOC_PPI { "" } else { "H" }, before.0, before.1, before.2);
                let command = match command {
                    Err(Refusal::Paper(size)) => {
                        if pagesize::within_limits(size) {
                            failures.push(format!("{label}: refused a page that fits"));
                        }
                        refused += 1;
                        continue;
                    }
                    Err(Refusal::Ppi(p)) => {
                        if (1.0..=10_000.0).contains(&p) {
                            failures.push(format!("{label}: refused a ppi that fits"));
                        }
                        refused += 1;
                        continue;
                    }
                    Ok(None) => {
                        let now = match id {
                            DOC_W => before.0 .0,
                            DOC_H => before.0 .1,
                            PAPER_W => before.1 .0,
                            PAPER_H => before.1 .1,
                            _ => before.2,
                        };
                        if (now - value).abs() > 0.0005 {
                            failures.push(format!("{label}: NOTHING HAPPENED"));
                        }
                        continue;
                    }
                    Ok(Some(command)) => command,
                };
                if command.apply(&mut doc).is_err() {
                    failures.push(format!("{label}: command failed"));
                    continue;
                }
                let after = (px(&doc), mm(&doc), doc.density().ppi());
                if !pagesize::within_limits(doc.page_size) {
                    failures.push(format!("{label}: the page left PDF's limits: mm {:?}", after.1));
                }
                let shown = match id {
                    DOC_W => after.0 .0,
                    DOC_H => after.0 .1,
                    PAPER_W => after.1 .0,
                    PAPER_H => after.1 .1,
                    _ => after.2,
                };
                // Lengths are whole 1/360,000 mm: at very high ppi one of them
                // is a visible part of a pixel.
                let unit_px = doc.density().pixels_in(Length::from_units(1));
                let tolerance = if q == Qty::Ppi { 0.0005 } else { 0.00005_f64.max(unit_px) };
                if (shown - value).abs() > tolerance {
                    failures.push(format!("{label}: shows {shown}"));
                }
                // The one typed before (if another) keeps its numbers.
                let kept = match locked {
                    Qty::Pixels if q != Qty::Pixels => (before.0 .0 - after.0 .0).abs().max((before.0 .1 - after.0 .1).abs()) < 0.001 || !linked && q == Qty::Paper,
                    Qty::Paper if q != Qty::Paper => (before.1 .0 - after.1 .0).abs().max((before.1 .1 - after.1 .1).abs()) < 0.0001 || !linked && q == Qty::Pixels,
                    Qty::Ppi if q != Qty::Ppi => (before.2 - after.2).abs() < 0.0005,
                    _ => true,
                };
                if !kept {
                    failures.push(format!("{label}: the {locked:?} typed before changed: px {:?} mm {:?} ppi {}", after.0, after.1, after.2));
                }
            }
        }
        for f in failures.iter().take(40) {
            println!("{f}");
        }
        println!("{refused} refused (outside PDF's limits)");
        assert!(failures.is_empty(), "{} failures", failures.len());
    }
}
