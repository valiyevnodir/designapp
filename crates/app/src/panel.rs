//! The properties panel on the right: shows the selection's values and reports
//! what the user types or picks. It only shows and reports; the changes
//! themselves are made in `editor::props`.

use document::model::{Color, Join};
use document::units::{Length, Unit};
use editor::input::hex_of;
use editor::pagesize::PageInfo;
use editor::props::{Props, Shared};
use gtk::prelude::*;
use gtk::{gdk, glib};
use gtk4 as gtk;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const PANEL_WIDTH: i32 = 240;

/// The text fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    X,
    Y,
    W,
    H,
    WholeX,
    WholeY,
    WholeW,
    WholeH,
    Width,
    CornerSize,
    FillHex,
    OutlineHex,
    /// Auto layout: grid columns, the horizontal and vertical gaps, padding.
    Columns,
    GapH,
    GapV,
    PadTop,
    PadRight,
    PadBottom,
    PadLeft,
    /// Page settings: the document size and this page's size.
    DocW,
    DocH,
    PageW,
    PageH,
    /// A margin side (0 top, 1 bottom, 2 inside/left, 3 outside/right) of the
    /// document (`page` false) or this page.
    Margin { page: bool, side: u8 },
    /// Columns/rows: 0 columns, 1 column gap, 2 rows, 3 row gap.
    Grid { page: bool, which: u8 },
    /// A bleed side (as for margins).
    Bleed(u8),
}

/// Something the user typed or picked.
#[derive(Debug, Clone, PartialEq)]
pub enum Edit {
    Text(Field, String),
    Unit(Unit),
    FillOn(bool),
    FillColor(Color),
    OutlineOn(bool),
    OutlineColor(Color),
    Corner(Join),
    /// Auto layout: 0 row, 1 column, 2 grid.
    Direction(u32),
    Wrap(bool),
    /// Where the contents sit: 0..8, row by row (top-left = 0, center = 4).
    Align(u32),
    AutoGap(bool),
    /// 0 hug, 1 fixed, 2 fill.
    WidthSizing(u32),
    HeightSizing(u32),
    /// A page size preset, for the document size (`document` true) or this page.
    PagePreset { document: bool, index: usize },
    /// Upright (false) or sideways (true).
    PageSideways { document: bool, sideways: bool },
    /// This page follows the document size again.
    PageReset,
    FacingPages(bool),
    /// This page has its own margins, columns and rows (or follows the document).
    OwnAids(bool),
}

/// Margins (4 sides with a 🔗 link) and, optionally, columns and rows.
struct AidBlock {
    /// The labels of sides 2 and 3 (Inside/Outside or Left/Right).
    side_labels: [gtk::Label; 2],
    link: gtk::ToggleButton,
    unit: gtk::Label,
}

/// One row of page size settings: preset list, W, H, upright/sideways.
struct SizeRow {
    preset: gtk::DropDown,
    presets: gtk::StringList,
    turn: gtk::DropDown,
    w_unit: gtk::Label,
}

pub struct Panel {
    pub root: gtk::Box,
    /// Fill, outline and corners (hidden for text frames).
    shape_box: gtk::Box,
    title: gtk::Label,
    content: gtk::Box,
    unit: gtk::DropDown,
    size_title: gtk::Label,
    whole_box: gtk::Box,
    whole_title: gtk::Label,
    entries: Vec<(Field, gtk::Entry)>,
    link: gtk::ToggleButton,
    fill_on: gtk::CheckButton,
    fill_color: gtk::ColorDialogButton,
    outline_on: gtk::CheckButton,
    outline_color: gtk::ColorDialogButton,
    width_unit: gtk::Label,
    corner: gtk::DropDown,
    corner_size_row: gtk::Box,
    corner_unit: gtk::Label,
    layout_box: gtk::Box,
    direction: gtk::DropDown,
    columns_row: gtk::Box,
    wrap: gtk::CheckButton,
    /// The 3 x 3 alignment buttons (drawn as □ / ■).
    align_cells: Vec<gtk::Button>,
    auto_gap: gtk::CheckButton,
    width_sizing: gtk::DropDown,
    height_sizing: gtk::DropDown,
    gap_unit: gtk::Label,
    /// Page settings (shown when nothing is selected).
    page_box: gtk::Box,
    doc_size: SizeRow,
    page_title: gtk::Label,
    page_size: SizeRow,
    own_size: gtk::Label,
    reset: gtk::Button,
    facing: gtk::CheckButton,
    doc_margins: AidBlock,
    page_margins: AidBlock,
    /// This page's own margins and columns: the check box, and its fields.
    own_aids: gtk::CheckButton,
    page_aids_box: gtk::Box,
    bleed: AidBlock,
    /// The unit the preset lists are written in.
    preset_unit: Cell<Option<Unit>>,
    /// True while the panel itself sets values (so that is not reported as an edit).
    updating: Rc<Cell<bool>>,
    /// What each text field showed last: Esc and wrong input go back to it.
    shown: Rc<RefCell<Vec<(Field, String)>>>,
}

fn rgba(c: Color) -> gdk::RGBA {
    gdk::RGBA::new(c.r as f32 / 255.0, c.g as f32 / 255.0, c.b as f32 / 255.0, 1.0)
}

fn color(c: &gdk::RGBA) -> Color {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color {
        r: byte(c.red()),
        g: byte(c.green()),
        b: byte(c.blue()),
    }
}

fn section(title: &str) -> gtk::Label {
    let label = gtk::Label::builder()
        .label(title)
        .xalign(0.0)
        .margin_top(10)
        .margin_bottom(4)
        .build();
    label.add_css_class("dim-label");
    label
}

fn small_label(text: &str) -> gtk::Label {
    gtk::Label::builder().label(text).xalign(0.0).build()
}

fn shown_text(shown: &RefCell<Vec<(Field, String)>>, field: Field) -> String {
    shown
        .borrow()
        .iter()
        .find(|(f, _)| *f == field)
        .map(|(_, t)| t.clone())
        .unwrap_or_default()
}

impl Panel {
    pub fn new(on_edit: Rc<dyn Fn(Edit)>) -> Panel {
        let updating = Rc::new(Cell::new(false));
        let shown: Rc<RefCell<Vec<(Field, String)>>> = Rc::default();

        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.set_size_request(PANEL_WIDTH, -1);
        root.set_hexpand(false);
        root.set_margin_start(10);
        root.set_margin_end(10);
        root.set_margin_top(8);

        let title = gtk::Label::builder().xalign(0.0).build();
        root.append(&title);

        // The document's unit (always shown).
        let unit_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        unit_row.set_margin_top(8);
        unit_row.append(&small_label("Units"));
        let names: Vec<&str> = Unit::ALL.iter().map(|u| u.name()).collect();
        let unit = gtk::DropDown::from_strings(&names);
        unit.set_tooltip_text(Some(
            "The unit for this document. You can also type another unit into a field, \
             for example 12pt, 1in, 2cm or 5mm, and simple sums like 20+5.",
        ));
        unit_row.append(&unit);
        root.append(&unit_row);

        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.append(&content);

        // A text field: Enter or leaving the field reports it (if it changed);
        // Esc puts back what was shown.
        let make_entry = |field: Field| {
            let entry = gtk::Entry::builder().width_chars(7).max_width_chars(7).build();
            let report = {
                let on_edit = on_edit.clone();
                let shown = shown.clone();
                move |e: &gtk::Entry| {
                    let text = e.text().to_string();
                    if text != shown_text(&shown, field) {
                        on_edit(Edit::Text(field, text));
                    }
                }
            };
            {
                let report = report.clone();
                entry.connect_activate(move |e| report(e));
            }
            let focus = gtk::EventControllerFocus::new();
            {
                let entry = entry.clone();
                focus.connect_leave(move |_| report(&entry));
            }
            entry.add_controller(focus);
            let keys = gtk::EventControllerKey::new();
            {
                let entry = entry.clone();
                let shown = shown.clone();
                keys.connect_key_pressed(move |_, key, _, _| {
                    if key == gdk::Key::Escape {
                        entry.set_text(&shown_text(&shown, field));
                        if let Some(window) = entry.root().and_downcast::<gtk::Window>() {
                            gtk::prelude::GtkWindowExt::set_focus(&window, gtk::Widget::NONE);
                        }
                        return glib::Propagation::Stop;
                    }
                    glib::Propagation::Proceed
                });
            }
            entry.add_controller(keys);
            entry
        };

        let mut entries = Vec::new();
        let size_grid = |fields: [(&str, Field); 4], link: Option<&gtk::ToggleButton>, entries: &mut Vec<(Field, gtk::Entry)>| {
            let grid = gtk::Grid::builder().row_spacing(4).column_spacing(6).build();
            for (i, (name, field)) in fields.into_iter().enumerate() {
                let entry = make_entry(field);
                let (col, row) = ((i % 2) as i32 * 3, (i / 2) as i32);
                grid.attach(&small_label(name), col, row, 1, 1);
                grid.attach(&entry, col + 1, row, 1, 1);
                entries.push((field, entry));
            }
            if let Some(link) = link {
                grid.attach(link, 2, 1, 1, 1);
            }
            grid
        };

        // Each object's position and size.
        let size_title = section("Position and size");
        content.append(&size_title);
        let link = gtk::ToggleButton::with_label("\u{1F517}");
        link.add_css_class("flat");
        link.set_tooltip_text(Some("Keep width and height in proportion"));
        content.append(&size_grid(
            [("X", Field::X), ("Y", Field::Y), ("W", Field::W), ("H", Field::H)],
            Some(&link),
            &mut entries,
        ));

        // The selection as one (only with several objects).
        let whole_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let whole_title = section("Selection as a whole");
        whole_box.append(&whole_title);
        whole_box.append(&size_grid(
            [("X", Field::WholeX), ("Y", Field::WholeY), ("W", Field::WholeW), ("H", Field::WholeH)],
            None,
            &mut entries,
        ));
        content.append(&whole_box);

        // Fill, outline and corners: shapes only (not text frames).
        let shape_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.append(&shape_box);
        let content_for_shapes = content.clone();
        let content = shape_box.clone();
        // Fill.
        content.append(&section("Fill"));
        let fill_on = gtk::CheckButton::with_label("Fill");
        let fill_color = gtk::ColorDialogButton::new(Some(gtk::ColorDialog::new()));
        let fill_hex = make_entry(Field::FillHex);
        let fill_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        fill_row.append(&fill_on);
        fill_row.append(&fill_color);
        fill_row.append(&fill_hex);
        content.append(&fill_row);
        entries.push((Field::FillHex, fill_hex));

        // Outline.
        content.append(&section("Outline"));
        let outline_on = gtk::CheckButton::with_label("Line");
        let outline_color = gtk::ColorDialogButton::new(Some(gtk::ColorDialog::new()));
        let outline_hex = make_entry(Field::OutlineHex);
        let outline_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        outline_row.append(&outline_on);
        outline_row.append(&outline_color);
        outline_row.append(&outline_hex);
        content.append(&outline_row);
        entries.push((Field::OutlineHex, outline_hex));
        let width_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        width_row.set_margin_top(4);
        width_row.append(&small_label("Width"));
        let width = make_entry(Field::Width);
        width_row.append(&width);
        let width_unit = small_label("mm");
        width_row.append(&width_unit);
        content.append(&width_row);
        entries.push((Field::Width, width));

        // Corners.
        content.append(&section("Corners"));
        let corner_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let corner = gtk::DropDown::from_strings(&["Sharp", "Round", "Cut"]);
        corner_row.append(&corner);
        let corner_size_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        corner_size_row.append(&small_label("Size"));
        let corner_size = make_entry(Field::CornerSize);
        corner_size_row.append(&corner_size);
        let corner_unit = small_label("mm");
        corner_size_row.append(&corner_unit);
        corner_row.append(&corner_size_row);
        content.append(&corner_row);
        entries.push((Field::CornerSize, corner_size));
        let content = content_for_shapes;

        // Auto layout (only for a selected auto layout frame).
        let layout_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
        layout_box.append(&section("Auto layout"));
        let direction = gtk::DropDown::from_strings(&["Row", "Column", "Grid"]);
        let wrap = gtk::CheckButton::with_label("Wrap");
        wrap.set_tooltip_text(Some("Continue on the next line when the frame is full (needs a fixed or fill size)"));
        let dir_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        dir_row.append(&direction);
        dir_row.append(&wrap);
        layout_box.append(&dir_row);
        let columns_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        columns_row.append(&small_label("Columns"));
        let columns = make_entry(Field::Columns);
        columns_row.append(&columns);
        layout_box.append(&columns_row);
        entries.push((Field::Columns, columns));
        let gap_grid = gtk::Grid::builder().row_spacing(4).column_spacing(6).build();
        let gap_unit = small_label("mm");
        for (i, (name, field)) in [("Gap \u{2194}", Field::GapH), ("Gap \u{2195}", Field::GapV)]
            .into_iter()
            .enumerate()
        {
            let entry = make_entry(field);
            gap_grid.attach(&small_label(name), 0, i as i32, 1, 1);
            gap_grid.attach(&entry, 1, i as i32, 1, 1);
            entries.push((field, entry));
        }
        gap_grid.attach(&gap_unit, 2, 0, 1, 1);
        let auto_gap = gtk::CheckButton::with_label("Auto");
        auto_gap.set_tooltip_text(Some(
            "Spread the items edge to edge with equal gaps (when the frame is bigger than its contents)",
        ));
        gap_grid.attach(&auto_gap, 2, 1, 1, 1);
        layout_box.append(&gap_grid);
        // Padding: the four sides, each on its own.
        layout_box.append(&small_label("Padding"));
        let pad_grid = gtk::Grid::builder().row_spacing(4).column_spacing(6).build();
        for (i, (name, field)) in [
            ("\u{2191}", Field::PadTop),
            ("\u{2192}", Field::PadRight),
            ("\u{2193}", Field::PadBottom),
            ("\u{2190}", Field::PadLeft),
        ]
        .into_iter()
        .enumerate()
        {
            let entry = make_entry(field);
            let (col, row) = ((i % 2) as i32 * 2, (i / 2) as i32);
            pad_grid.attach(&small_label(name), col, row, 1, 1);
            pad_grid.attach(&entry, col + 1, row, 1, 1);
            entries.push((field, entry));
        }
        pad_grid.set_tooltip_text(Some("Top, right, bottom, left"));
        layout_box.append(&pad_grid);
        // Alignment: a 3 x 3 grid of buttons, like the reference point.
        let align_grid = gtk::Grid::new();
        align_grid.set_tooltip_text(Some("Where the contents sit inside the frame"));
        let mut align_cells = Vec::new();
        for k in 0..9u32 {
            let cell = gtk::Button::with_label("\u{25A1}");
            cell.add_css_class("flat");
            cell.set_has_frame(false);
            let on_edit = on_edit.clone();
            cell.connect_clicked(move |_| on_edit(Edit::Align(k)));
            align_grid.attach(&cell, (k % 3) as i32, (k / 3) as i32, 1, 1);
            align_cells.push(cell);
        }
        let align_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        align_row.append(&small_label("Align"));
        align_row.append(&align_grid);
        layout_box.append(&align_row);
        let sizing = || gtk::DropDown::from_strings(&["Hug", "Fixed", "Fill"]);
        let (width_sizing, height_sizing) = (sizing(), sizing());
        let size_grid = gtk::Grid::builder().row_spacing(4).column_spacing(6).build();
        size_grid.attach(&small_label("Width"), 0, 0, 1, 1);
        size_grid.attach(&width_sizing, 1, 0, 1, 1);
        size_grid.attach(&small_label("Height"), 0, 1, 1, 1);
        size_grid.attach(&height_sizing, 1, 1, 1, 1);
        size_grid.set_tooltip_text(Some(
            "Hug: just around the contents. Fixed: stays as it is. Fill: as big as what the frame is in.",
        ));
        layout_box.append(&size_grid);
        content.append(&layout_box);

        // Page settings: the document size first, then this page's.
        let page_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let size_row = |title: &gtk::Label, w: Field, h: Field, entries: &mut Vec<(Field, gtk::Entry)>| {
            page_box.append(title);
            let presets = gtk::StringList::new(&[]);
            let preset = gtk::DropDown::new(Some(presets.clone()), gtk::Expression::NONE);
            page_box.append(&preset);
            let grid = gtk::Grid::builder().row_spacing(4).column_spacing(6).build();
            for (i, (name, field)) in [("W", w), ("H", h)].into_iter().enumerate() {
                let entry = make_entry(field);
                grid.attach(&small_label(name), 0, i as i32, 1, 1);
                grid.attach(&entry, 1, i as i32, 1, 1);
                entries.push((field, entry));
            }
            let w_unit = small_label("mm");
            grid.attach(&w_unit, 2, 0, 1, 1);
            page_box.append(&grid);
            let turn = gtk::DropDown::from_strings(&["Upright", "Sideways"]);
            page_box.append(&turn);
            SizeRow { preset, presets, turn, w_unit }
        };
        let doc_size = size_row(&section("Document size (all pages)"), Field::DocW, Field::DocH, &mut entries);
        let page_title = section("This page");
        let page_size = size_row(&page_title, Field::PageW, Field::PageH, &mut entries);
        let own_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let own_size = small_label("");
        let reset = gtk::Button::with_label("Reset");
        reset.set_tooltip_text(Some("Follow the document size again"));
        own_row.append(&own_size);
        own_row.append(&reset);
        page_box.append(&own_row);

        // Margins with columns and rows (all pages), this page's own, bleed.
        let aid_block = |target: &gtk::Box, margin: &dyn Fn(u8) -> Field, grid: Option<&dyn Fn(u8) -> Field>, entries: &mut Vec<(Field, gtk::Entry)>| {
            let g = gtk::Grid::builder().row_spacing(4).column_spacing(6).build();
            let names = ["Top", "Bottom", "Inside", "Outside"];
            let mut side_labels = Vec::new();
            for (i, name) in names.iter().enumerate() {
                let entry = make_entry(margin(i as u8));
                let label = small_label(name);
                let (col, row) = ((i % 2) as i32 * 2, (i / 2) as i32);
                g.attach(&label, col, row, 1, 1);
                g.attach(&entry, col + 1, row, 1, 1);
                entries.push((margin(i as u8), entry));
                if i >= 2 {
                    side_labels.push(label);
                }
            }
            let link = gtk::ToggleButton::with_label("\u{1F517}");
            link.add_css_class("flat");
            link.set_tooltip_text(Some("All four sides the same"));
            g.attach(&link, 4, 0, 1, 1);
            let unit = small_label("mm");
            g.attach(&unit, 4, 1, 1, 1);
            target.append(&g);
            if let Some(grid) = grid {
                let cg = gtk::Grid::builder().row_spacing(4).column_spacing(6).build();
                for (i, name) in ["Columns", "Gap", "Rows", "Gap"].iter().enumerate() {
                    let entry = make_entry(grid(i as u8));
                    let (col, row) = ((i % 2) as i32 * 2, (i / 2) as i32);
                    cg.attach(&small_label(name), col, row, 1, 1);
                    cg.attach(&entry, col + 1, row, 1, 1);
                    entries.push((grid(i as u8), entry));
                }
                cg.set_tooltip_text(Some("Columns and rows inside the margins, with the gap between them (for text frames later)"));
                target.append(&cg);
            }
            let [a, b]: [gtk::Label; 2] = side_labels.try_into().expect("two side labels");
            AidBlock { side_labels: [a, b], link, unit }
        };
        page_box.append(&section("Margins, columns, rows (all pages)"));
        let doc_margins = aid_block(
            &page_box,
            &|side| Field::Margin { page: false, side },
            Some(&|which| Field::Grid { page: false, which }),
            &mut entries,
        );
        let own_aids = gtk::CheckButton::with_label("This page: own margins, columns, rows");
        own_aids.set_tooltip_text(Some("Off: this page follows the document's margins, columns and rows"));
        own_aids.set_margin_top(6);
        page_box.append(&own_aids);
        let page_aids_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let page_margins = aid_block(
            &page_aids_box,
            &|side| Field::Margin { page: true, side },
            Some(&|which| Field::Grid { page: true, which }),
            &mut entries,
        );
        page_box.append(&page_aids_box);
        page_box.append(&section("Bleed (all pages)"));
        let bleed = aid_block(&page_box, &|side| Field::Bleed(side), None, &mut entries);
        page_box.append(&section("Pages"));
        let facing = gtk::CheckButton::with_label("Facing pages");
        facing.set_tooltip_text(Some("Show and print pages in pairs, like a book: page 1 alone on the right, then 2-3, 4-5, ..."));
        page_box.append(&facing);
        page_box.set_visible(false);
        root.append(&page_box);
        {
            let on_edit = on_edit.clone();
            reset.connect_clicked(move |_| on_edit(Edit::PageReset));
        }

        // Lists, check boxes and color buttons report at once.
        let guarded = |f: Box<dyn Fn()>| {
            let updating = updating.clone();
            move || {
                if !updating.get() {
                    f()
                }
            }
        };
        {
            let (on_edit, d) = (on_edit.clone(), unit.clone());
            let f = guarded(Box::new(move || {
                on_edit(Edit::Unit(Unit::ALL[d.selected() as usize % Unit::ALL.len()]))
            }));
            unit.connect_selected_notify(move |_| f());
        }
        {
            let (on_edit, b) = (on_edit.clone(), fill_on.clone());
            let f = guarded(Box::new(move || on_edit(Edit::FillOn(b.is_active()))));
            fill_on.connect_toggled(move |_| f());
        }
        {
            let (on_edit, b) = (on_edit.clone(), fill_color.clone());
            let f = guarded(Box::new(move || on_edit(Edit::FillColor(color(&b.rgba())))));
            fill_color.connect_rgba_notify(move |_| f());
        }
        {
            let (on_edit, b) = (on_edit.clone(), outline_on.clone());
            let f = guarded(Box::new(move || on_edit(Edit::OutlineOn(b.is_active()))));
            outline_on.connect_toggled(move |_| f());
        }
        {
            let (on_edit, b) = (on_edit.clone(), outline_color.clone());
            let f = guarded(Box::new(move || on_edit(Edit::OutlineColor(color(&b.rgba())))));
            outline_color.connect_rgba_notify(move |_| f());
        }
        {
            let (on_edit, d) = (on_edit.clone(), corner.clone());
            let f = guarded(Box::new(move || {
                let j = match d.selected() {
                    1 => Join::Round,
                    2 => Join::Cut,
                    _ => Join::Sharp,
                };
                on_edit(Edit::Corner(j))
            }));
            corner.connect_selected_notify(move |_| f());
        }
        for (drop, make) in [
            (direction.clone(), Edit::Direction as fn(u32) -> Edit),
            (width_sizing.clone(), Edit::WidthSizing as fn(u32) -> Edit),
            (height_sizing.clone(), Edit::HeightSizing as fn(u32) -> Edit),
        ] {
            let (on_edit, d) = (on_edit.clone(), drop.clone());
            let f = guarded(Box::new(move || on_edit(make(d.selected()))));
            drop.connect_selected_notify(move |_| f());
        }
        {
            let (on_edit, b) = (on_edit.clone(), wrap.clone());
            let f = guarded(Box::new(move || on_edit(Edit::Wrap(b.is_active()))));
            wrap.connect_toggled(move |_| f());
        }
        {
            let (on_edit, b) = (on_edit.clone(), auto_gap.clone());
            let f = guarded(Box::new(move || on_edit(Edit::AutoGap(b.is_active()))));
            auto_gap.connect_toggled(move |_| f());
        }
        for (row, document) in [(&doc_size, true), (&page_size, false)] {
            {
                let (on_edit, d) = (on_edit.clone(), row.preset.clone());
                let f = guarded(Box::new(move || {
                    // The last entry is "Custom": picking it changes nothing.
                    let index = d.selected() as usize;
                    if index < editor::pagesize::PRESETS.len() {
                        on_edit(Edit::PagePreset { document, index })
                    }
                }));
                row.preset.connect_selected_notify(move |_| f());
            }
            {
                let (on_edit, d) = (on_edit.clone(), row.turn.clone());
                let f = guarded(Box::new(move || {
                    on_edit(Edit::PageSideways { document, sideways: d.selected() == 1 })
                }));
                row.turn.connect_selected_notify(move |_| f());
            }
        }
        {
            let (on_edit, b) = (on_edit.clone(), own_aids.clone());
            let f = guarded(Box::new(move || on_edit(Edit::OwnAids(b.is_active()))));
            own_aids.connect_toggled(move |_| f());
        }
        {
            let (on_edit, b) = (on_edit.clone(), facing.clone());
            let f = guarded(Box::new(move || on_edit(Edit::FacingPages(b.is_active()))));
            facing.connect_toggled(move |_| f());
        }

        Panel {
            root,
            title,
            content,
            unit,
            size_title,
            whole_box,
            whole_title,
            shape_box,
            entries,
            link,
            fill_on,
            fill_color,
            outline_on,
            outline_color,
            width_unit,
            corner,
            corner_size_row,
            corner_unit,
            layout_box,
            direction,
            columns_row,
            wrap,
            align_cells,
            auto_gap,
            width_sizing,
            height_sizing,
            gap_unit,
            page_box,
            doc_size,
            page_title,
            page_size,
            own_size,
            reset,
            facing,
            doc_margins,
            page_margins,
            own_aids,
            page_aids_box,
            bleed,
            preset_unit: Cell::new(None),
            updating,
            shown,
        }
    }

    /// Show or hide fill, outline and corners (text frames have none).
    pub fn set_shape_sections(&self, visible: bool) {
        self.shape_box.set_visible(visible);
    }

    /// Put the text settings right after position and size.
    pub fn add_text_section(&self, widget: &impl IsA<gtk::Widget>) {
        self.content.insert_child_after(widget, Some(&self.whole_box));
    }

    /// Are all four sides linked (🔗) for a margin or bleed field?
    pub fn sides_linked(&self, field: Field) -> bool {
        match field {
            Field::Margin { page: false, .. } => self.doc_margins.link.is_active(),
            Field::Margin { page: true, .. } => self.page_margins.link.is_active(),
            Field::Bleed(_) => self.bleed.link.is_active(),
            _ => false,
        }
    }

    /// Keep width and height in proportion?
    pub fn linked(&self) -> bool {
        self.link.is_active()
    }

    /// Does this widget belong to the panel (for example a field being typed in)?
    pub fn contains(&self, widget: &gtk::Widget) -> bool {
        widget.is_ancestor(&self.root)
    }

    /// Put back what a field showed (after wrong input, Esc or Ctrl+Z).
    pub fn revert(&self, field: Field) {
        if let Some((_, entry)) = self.entries.iter().find(|(f, _)| *f == field) {
            entry.set_text(&shown_text(&self.shown, field));
        }
    }

    /// Ctrl+Z in a field: drop what was typed. Returns false if nothing was
    /// typed (then Ctrl+Z goes on to undo the last change).
    pub fn revert_focused(&self) -> bool {
        for (field, entry) in &self.entries {
            let focused = entry.has_focus() || entry.focus_child().is_some();
            if focused && entry.text() != shown_text(&self.shown, *field) {
                self.revert(*field);
                return true;
            }
        }
        false
    }

    /// Put back every field (before leaving a field without applying it).
    pub fn revert_all(&self) {
        for (field, _) in &self.entries {
            self.revert(*field);
        }
    }

    /// Show the selection's values (None = nothing selected). A field the user
    /// is typing in is left alone.
    pub fn show(&self, title: &str, unit: Unit, props: Option<&Props>, page: Option<&PageInfo>) {
        self.updating.set(true);
        self.title.set_text(title);
        let position = Unit::ALL.iter().position(|u| *u == unit).unwrap_or(0) as u32;
        if self.unit.selected() != position {
            self.unit.set_selected(position);
        }
        let Some(p) = props else {
            self.content.set_visible(false);
            match page {
                Some(info) => self.show_page(unit, info),
                None => self.page_box.set_visible(false),
            }
            self.updating.set(false);
            return;
        };
        self.page_box.set_visible(false);
        self.content.set_visible(true);
        let name = unit.name();
        self.size_title.set_text(&format!("Position and size  ({name}){}", if p.whole.is_some() { ", each object" } else { "" }));
        self.whole_title.set_text(&format!("Selection as a whole  ({name})"));
        self.width_unit.set_text(name);
        self.corner_unit.set_text(name);

        let fmt = |l: Length| unit.format(l);
        let length = |s: Shared<Length>| match s {
            Shared::Same(l) => (fmt(l), ""),
            Shared::Mixed => (String::new(), "Mixed"),
        };
        let optional = |s: Shared<Option<String>>| match s {
            Shared::Same(Some(t)) => (t, ""),
            Shared::Same(None) => (String::new(), ""),
            Shared::Mixed => (String::new(), "Mixed"),
        };
        let hex = |s: Shared<Option<Color>>| match s {
            Shared::Same(c) => Shared::Same(c.map(hex_of)),
            Shared::Mixed => Shared::Mixed,
        };
        let width = match p.width {
            Shared::Same(w) => Shared::Same(w.map(fmt)),
            Shared::Mixed => Shared::Mixed,
        };
        let whole = |pick: fn(&editor::props::Whole) -> Length| {
            p.whole.as_ref().map_or((String::new(), ""), |w| (fmt(pick(w)), ""))
        };
        // Auto layout: which gap is horizontal depends on the direction.
        use document::model::{Direction, ItemAlign, Sizing};
        let pad = |pick: fn(&document::model::Padding) -> Length| {
            p.layout.map_or((String::new(), ""), |l| (fmt(pick(&l.padding)), ""))
        };
        let (gap_h, gap_v, columns) = match p.layout {
            Some(l) => {
                let (h, v) = match l.direction {
                    Direction::Column => (l.gap_cross, l.gap),
                    _ => (l.gap, l.gap_cross),
                };
                let cols = match l.direction {
                    Direction::Grid { columns } => columns.to_string(),
                    _ => String::new(),
                };
                // With auto gaps, the spread gap says "Auto" instead of a number.
                let auto = |main: bool, value: Length| {
                    if l.auto_gap && main { (String::new(), "Auto") } else { (fmt(value), "") }
                };
                // Auto only shows where it applies: along the row, on a side
                // that is not hugging.
                let (h_auto, v_auto) = match l.direction {
                    Direction::Row => (true, false),
                    Direction::Column => (false, true),
                    Direction::Grid { .. } => (true, true),
                };
                let (h_auto, v_auto) = (h_auto && l.width != Sizing::Hug, v_auto && l.height != Sizing::Hug);
                (auto(h_auto, h), auto(v_auto, v), (cols, ""))
            }
            None => Default::default(),
        };
        let values = [
            (Field::X, length(p.x)),
            (Field::Y, length(p.y)),
            (Field::W, length(p.w)),
            (Field::H, length(p.h)),
            (Field::WholeX, whole(|w| w.x)),
            (Field::WholeY, whole(|w| w.y)),
            (Field::WholeW, whole(|w| w.w)),
            (Field::WholeH, whole(|w| w.h)),
            (Field::FillHex, optional(hex(p.fill))),
            (Field::OutlineHex, optional(hex(p.outline))),
            (Field::Width, optional(width)),
            (Field::CornerSize, p.corner_size.map_or((String::new(), ""), length)),
            (Field::GapH, gap_h),
            (Field::GapV, gap_v),
            (Field::PadTop, pad(|p| p.top)),
            (Field::PadRight, pad(|p| p.right)),
            (Field::PadBottom, pad(|p| p.bottom)),
            (Field::PadLeft, pad(|p| p.left)),
            (Field::Columns, columns),
        ];
        {
            let mut shown = self.shown.borrow_mut();
            shown.clear();
            for (field, (text, placeholder)) in values {
                shown.push((field, text.clone()));
                if let Some((_, entry)) = self.entries.iter().find(|(f, _)| *f == field) {
                    let typing = entry.has_focus() || entry.focus_child().is_some();
                    if !typing {
                        entry.set_text(&text);
                    }
                    entry.set_placeholder_text(Some(placeholder));
                }
            }
        }
        self.whole_box.set_visible(p.whole.is_some());
        self.corner_size_row.set_visible(p.corner_size.is_some());

        self.fill_on.set_active(matches!(p.fill, Shared::Same(Some(_))));
        self.fill_on.set_inconsistent(p.fill == Shared::Mixed);
        if let Shared::Same(Some(c)) = p.fill {
            self.fill_color.set_rgba(&rgba(c));
        }
        self.outline_on.set_active(matches!(p.outline, Shared::Same(Some(_))));
        self.outline_on.set_inconsistent(p.outline == Shared::Mixed);
        if let Shared::Same(Some(c)) = p.outline {
            self.outline_color.set_rgba(&rgba(c));
        }
        self.layout_box.set_visible(p.layout.is_some());
        self.gap_unit.set_text(name);
        if let Some(l) = p.layout {
            let pick = |d: &gtk::DropDown, k: u32| {
                if d.selected() != k {
                    d.set_selected(k);
                }
            };
            pick(&self.direction, match l.direction {
                Direction::Row => 0,
                Direction::Column => 1,
                Direction::Grid { .. } => 2,
            });
            self.columns_row.set_visible(matches!(l.direction, Direction::Grid { .. }));
            self.wrap.set_visible(!matches!(l.direction, Direction::Grid { .. }));
            self.wrap.set_active(l.wrap);
            let index = |a: ItemAlign| match a {
                ItemAlign::Start => 0,
                ItemAlign::Center => 1,
                ItemAlign::End => 2,
            };
            let chosen = index(l.align_y) * 3 + index(l.align_x);
            for (k, cell) in self.align_cells.iter().enumerate() {
                cell.set_label(if k == chosen { "\u{25A0}" } else { "\u{25A1}" });
            }
            self.auto_gap.set_active(l.auto_gap);
            let sizing = |s: Sizing| match s {
                Sizing::Hug => 0,
                Sizing::Fixed => 1,
                Sizing::Fill => 2,
            };
            pick(&self.width_sizing, sizing(l.width));
            pick(&self.height_sizing, sizing(l.height));
        }
        self.corner.set_selected(match p.corner {
            Shared::Same(Join::Round) => 1,
            Shared::Same(Join::Cut) => 2,
            _ => 0,
        });
        self.updating.set(false);
    }

    /// The page settings: the document size, this page's size, facing pages.
    fn show_page(&self, unit: Unit, info: &PageInfo) {
        use editor::pagesize::{is_sideways, preset_label, preset_of, PRESETS};
        self.page_box.set_visible(true);
        // The preset lists are written in the unit; rewrite them when it changes.
        if self.preset_unit.get() != Some(unit) {
            self.preset_unit.set(Some(unit));
            let mut labels: Vec<String> = (0..PRESETS.len()).map(|i| preset_label(i, unit)).collect();
            labels.push("Custom".to_string());
            let labels: Vec<&str> = labels.iter().map(|s| s.as_str()).collect();
            for row in [&self.doc_size, &self.page_size] {
                row.presets.splice(0, row.presets.n_items(), &labels);
            }
        }
        for (row, size) in [(&self.doc_size, info.document), (&self.page_size, info.page)] {
            let index = preset_of(size).unwrap_or(PRESETS.len()) as u32;
            if row.preset.selected() != index {
                row.preset.set_selected(index);
            }
            let turn = is_sideways(size) as u32;
            if row.turn.selected() != turn {
                row.turn.set_selected(turn);
            }
            row.w_unit.set_text(unit.name());
        }
        self.page_title.set_text(&format!("This page ({})", info.number));
        self.own_size.set_text(if info.own_size { "Own size" } else { "Follows the document size" });
        self.reset.set_visible(info.own_size);
        self.facing.set_active(info.facing);
        // Inside/Outside with facing pages (book style), else Left/Right.
        let (inside, outside) = if info.facing { ("Inside", "Outside") } else { ("Left", "Right") };
        for block in [&self.doc_margins, &self.page_margins, &self.bleed] {
            block.side_labels[0].set_text(inside);
            block.side_labels[1].set_text(outside);
            block.unit.set_text(unit.name());
        }
        let own = info.page_margins.is_some() || info.page_grid.is_some();
        self.own_aids.set_active(own);
        self.page_aids_box.set_visible(own);
        let fmt = |l: Length| unit.format(l);
        let sides = |m: document::model::Margins| [fmt(m.top), fmt(m.bottom), fmt(m.inside), fmt(m.outside)];
        let grid = |g: document::model::LayoutGrid| {
            [g.columns.to_string(), fmt(g.column_gap), g.rows.to_string(), fmt(g.row_gap)]
        };
        let mut values = vec![
            (Field::DocW, fmt(info.document.width)),
            (Field::DocH, fmt(info.document.height)),
            (Field::PageW, fmt(info.page.width)),
            (Field::PageH, fmt(info.page.height)),
        ];
        let page_m = info.page_margins.unwrap_or(info.margins);
        let page_g = info.page_grid.unwrap_or(info.grid);
        for (i, (d, p)) in sides(info.margins).into_iter().zip(sides(page_m)).enumerate() {
            values.push((Field::Margin { page: false, side: i as u8 }, d));
            values.push((Field::Margin { page: true, side: i as u8 }, p));
        }
        for (i, (d, p)) in grid(info.grid).into_iter().zip(grid(page_g)).enumerate() {
            values.push((Field::Grid { page: false, which: i as u8 }, d));
            values.push((Field::Grid { page: true, which: i as u8 }, p));
        }
        for (i, b) in sides(info.bleed).into_iter().enumerate() {
            values.push((Field::Bleed(i as u8), b));
        }
        let mut shown = self.shown.borrow_mut();
        shown.retain(|(f, _)| !values.iter().any(|(v, _)| v == f));
        for (field, text) in values {
            shown.push((field, text.clone()));
            if let Some((_, entry)) = self.entries.iter().find(|(f, _)| *f == field) {
                let typing = entry.has_focus() || entry.focus_child().is_some();
                if !typing {
                    entry.set_text(&text);
                }
            }
        }
    }
}
