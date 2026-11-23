//! The text part of the properties panel (Step 12e): font, style, weight,
//! size, line and letter spacing, color, alignment, how the box follows its
//! text, and notes about the font's files. It only shows and reports; the
//! changes are made in `editor::text_style` and `editor::text_fonts`.

use document::model::Color;
use document::text::{LineSpacing, TextAlign, TextSizing, VerticalAlign};
use document::units::{Length, Unit};
use editor::input::hex_of;
use editor::text_fonts::{FamilyChoice, FontNote, StyleChoice};
use editor::text_style::{TextProps, Value};
use gtk::prelude::*;
use gtk::{gdk, glib};
use gtk4 as gtk;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Something the user chose or typed in the text panel.
#[derive(Debug, Clone, PartialEq)]
pub enum TextEvent {
    /// A family, by the name the text stores.
    Family(String),
    /// An entry of the Style list.
    Style(StyleChoice),
    /// The weight slider or number (a variable font).
    Weight(f64),
    Size(String),
    LineSpacing(String),
    Tracking(String),
    Hex(String),
    Color(Color),
    Align(TextAlign),
    VAlign(VerticalAlign),
    Sizing(TextSizing),
    StoreWhole(bool),
}

/// What the text panel shows.
#[derive(Debug, Clone)]
pub struct TextInfo {
    pub props: TextProps,
    /// The family's name as shown in the font list.
    pub family_label: String,
    pub styles: Vec<StyleChoice>,
    pub weight_range: Option<(f32, f32)>,
    pub note: Option<FontNote>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EntryKind {
    Size,
    Line,
    Tracking,
    Hex,
}

pub struct TextPanel {
    pub root: gtk::Box,
    family: gtk::Button,
    family_list: gtk::ListBox,
    recent_list: gtk::ListBox,
    recent_title: gtk::Label,
    search: gtk::SearchEntry,
    /// The families in the list, in order (row index -> family).
    families: Rc<RefCell<Vec<FamilyChoice>>>,
    recent: Rc<RefCell<Vec<FamilyChoice>>>,
    style: gtk::Button,
    style_list: gtk::ListBox,
    styles: Rc<RefCell<Vec<StyleChoice>>>,
    weight_row: gtk::Box,
    weight: gtk::Adjustment,
    weight_number: gtk::Entry,
    entries: Vec<(EntryKind, gtk::Entry)>,
    shown: Rc<RefCell<Vec<(EntryKind, String)>>>,
    color: gtk::ColorDialogButton,
    align: Vec<(gtk::ToggleButton, TextAlign)>,
    valign_row: gtk::Box,
    valign: Vec<(gtk::ToggleButton, VerticalAlign)>,
    sizing: Vec<(gtk::ToggleButton, TextSizing)>,
    note: gtk::Label,
    store_whole: gtk::CheckButton,
    updating: Rc<Cell<bool>>,
}

fn label(text: &str) -> gtk::Label {
    gtk::Label::builder().label(text).xalign(0.0).build()
}

fn section(title: &str) -> gtk::Label {
    let l = gtk::Label::builder().label(title).xalign(0.0).margin_top(10).margin_bottom(4).build();
    l.add_css_class("dim-label");
    l
}

fn rgba(c: Color) -> gdk::RGBA {
    gdk::RGBA::new(c.r as f32 / 255.0, c.g as f32 / 255.0, c.b as f32 / 255.0, 1.0)
}

fn color_of(c: &gdk::RGBA) -> Color {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color { r: byte(c.red()), g: byte(c.green()), b: byte(c.blue()) }
}

/// A row of toggle buttons that act like radio buttons.
fn button_row<T: Copy + 'static>(items: &[(&str, &str, T)], on: Rc<dyn Fn(T)>, updating: &Rc<Cell<bool>>) -> (gtk::Box, Vec<(gtk::ToggleButton, T)>) {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    row.add_css_class("linked");
    let mut buttons: Vec<(gtk::ToggleButton, T)> = Vec::new();
    for (text, tip, value) in items {
        let b = if text.ends_with("-symbolic") {
            let b = gtk::ToggleButton::new();
            b.set_icon_name(text);
            b
        } else {
            gtk::ToggleButton::with_label(text)
        };
        b.set_tooltip_text(Some(tip));
        if let Some((first, _)) = buttons.first() {
            b.set_group(Some(first));
        }
        let (on, updating, value) = (on.clone(), updating.clone(), *value);
        b.connect_toggled(move |b| {
            if b.is_active() && !updating.get() {
                on(value);
            }
        });
        row.append(&b);
        buttons.push((b, value));
    }
    (row, buttons)
}

/// A family row of the font list.
fn family_row(choice: &FamilyChoice) -> gtk::ListBoxRow {
    let row = gtk::ListBoxRow::new();
    let l = label(&choice.label);
    l.set_margin_start(6);
    l.set_margin_top(2);
    l.set_margin_bottom(2);
    l.set_ellipsize(gtk::pango::EllipsizeMode::End);
    row.set_child(Some(&l));
    row
}

impl TextPanel {
    pub fn new(on: Rc<dyn Fn(TextEvent)>) -> TextPanel {
        let updating = Rc::new(Cell::new(false));
        let shown: Rc<RefCell<Vec<(EntryKind, String)>>> = Rc::default();
        let root = gtk::Box::new(gtk::Orientation::Vertical, 4);
        root.append(&section("Text"));

        // The font family: a button that opens a searchable list inside the
        // panel. Not a popup: GTK popups printed "Broken accounting of active
        // state" warnings on every click (KDE Wayland).
        let family = gtk::Button::builder().label("Source Sans 3").hexpand(true).build();
        family.set_tooltip_text(Some("Font family"));
        let pop_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
        pop_box.set_visible(false);
        let search = gtk::SearchEntry::new();
        search.set_placeholder_text(Some("Search fonts"));
        pop_box.append(&search);
        let recent_title = section("Recently used");
        let recent_list = gtk::ListBox::new();
        recent_list.add_css_class("navigation-sidebar");
        pop_box.append(&recent_title);
        pop_box.append(&recent_list);
        pop_box.append(&section("All fonts"));
        let family_list = gtk::ListBox::new();
        family_list.add_css_class("navigation-sidebar");
        let scroller = gtk::ScrolledWindow::builder().min_content_height(280).child(&family_list).build();
        pop_box.append(&scroller);
        {
            let (pop_box, search) = (pop_box.clone(), search.clone());
            family.connect_clicked(move |_| {
                let open = !pop_box.is_visible();
                pop_box.set_visible(open);
                if open {
                    search.set_text("");
                    search.grab_focus();
                }
            });
        }
        let families: Rc<RefCell<Vec<FamilyChoice>>> = Rc::default();
        let recent: Rc<RefCell<Vec<FamilyChoice>>> = Rc::default();
        {
            let search = search.clone();
            let families = families.clone();
            family_list.set_filter_func(move |row| {
                let query = search.text().to_lowercase();
                query.is_empty()
                    || families.borrow().get(row.index() as usize).is_some_and(|c| c.label.to_lowercase().contains(&query))
            });
        }
        {
            let list = family_list.clone();
            search.connect_search_changed(move |_| list.invalidate_filter());
        }
        for (list, source) in [(&family_list, families.clone()), (&recent_list, recent.clone())] {
            let (on, pop_box) = (on.clone(), pop_box.clone());
            list.connect_row_activated(move |_, row| {
                let chosen = source.borrow().get(row.index() as usize).map(|c| c.family.clone());
                pop_box.set_visible(false);
                if let Some(f) = chosen {
                    on(TextEvent::Family(f));
                }
            });
        }
        root.append(&family);
        root.append(&pop_box);

        // The style (Regular, Bold, Italic, ...): a button that opens the
        // family's styles inside the panel (no popup, like the font list).
        let style = gtk::Button::builder().label("Regular").hexpand(true).build();
        style.set_tooltip_text(Some("Style"));
        let style_list = gtk::ListBox::new();
        style_list.add_css_class("navigation-sidebar");
        style_list.set_visible(false);
        {
            let list = style_list.clone();
            style.connect_clicked(move |_| list.set_visible(!list.is_visible()));
        }
        let styles: Rc<RefCell<Vec<StyleChoice>>> = Rc::default();
        {
            let (on, styles) = (on.clone(), styles.clone());
            style_list.connect_row_activated(move |list, row| {
                list.set_visible(false);
                if let Some(s) = styles.borrow().get(row.index() as usize).cloned() {
                    on(TextEvent::Style(s));
                }
            });
        }
        root.append(&style);
        root.append(&style_list);

        // A variable font's weight: a slider and a number.
        let weight = gtk::Adjustment::new(400.0, 100.0, 900.0, 1.0, 50.0, 0.0);
        let weight_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        weight_row.append(&label("Weight"));
        let scale = gtk::Scale::new(gtk::Orientation::Horizontal, Some(&weight));
        scale.set_hexpand(true);
        scale.set_draw_value(false);
        weight_row.append(&scale);
        // The number: typed (Enter or leaving the field), kept in step with the slider.
        let number = gtk::Entry::builder().width_chars(4).max_width_chars(4).build();
        number.set_tooltip_text(Some("Any weight the font allows, for example 450"));
        {
            let weight = weight.clone();
            let apply = move |e: &gtk::Entry| {
                if let Ok(v) = e.text().trim().parse::<f64>() {
                    weight.set_value(v.clamp(weight.lower(), weight.upper()));
                }
                e.set_text(&format!("{}", weight.value().round()));
            };
            let a = apply.clone();
            number.connect_activate(move |e| a(e));
            let focus = gtk::EventControllerFocus::new();
            let entry = number.clone();
            focus.connect_leave(move |_| apply(&entry));
            number.add_controller(focus);
        }
        {
            let number = number.clone();
            weight.connect_value_changed(move |a| {
                if !number.has_focus() {
                    number.set_text(&format!("{}", a.value().round()));
                }
            });
        }
        weight_row.append(&number);
        {
            let (on, updating) = (on.clone(), updating.clone());
            weight.connect_value_changed(move |a| {
                if !updating.get() {
                    on(TextEvent::Weight(a.value()));
                }
            });
        }
        root.append(&weight_row);

        // Typed values: Enter or leaving the field reports; Esc puts back.
        let make_entry = |kind: EntryKind, tip: &str| {
            let entry = gtk::Entry::builder().width_chars(6).max_width_chars(7).build();
            entry.set_tooltip_text(Some(tip));
            let report = {
                let (on, shown) = (on.clone(), shown.clone());
                move |e: &gtk::Entry| {
                    let text = e.text().to_string();
                    let before = shown.borrow().iter().find(|(k, _)| *k == kind).map(|(_, t)| t.clone()).unwrap_or_default();
                    if text != before {
                        on(match kind {
                            EntryKind::Size => TextEvent::Size(text),
                            EntryKind::Line => TextEvent::LineSpacing(text),
                            EntryKind::Tracking => TextEvent::Tracking(text),
                            EntryKind::Hex => TextEvent::Hex(text),
                        });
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
                let (entry, shown) = (entry.clone(), shown.clone());
                keys.connect_key_pressed(move |_, key, _, _| {
                    if key == gdk::Key::Escape {
                        let before = shown.borrow().iter().find(|(k, _)| *k == kind).map(|(_, t)| t.clone()).unwrap_or_default();
                        entry.set_text(&before);
                        return glib::Propagation::Stop;
                    }
                    glib::Propagation::Proceed
                });
            }
            entry.add_controller(keys);
            entry
        };
        let grid = gtk::Grid::builder().row_spacing(4).column_spacing(6).build();
        let size = make_entry(EntryKind::Size, "Type size in points (other units can be typed: 4mm)");
        let line = make_entry(EntryKind::Line, "Line spacing: a percentage of the size (120%), or a distance (14pt, 5mm)");
        let tracking = make_entry(EntryKind::Tracking, "Letter spacing in % of the size (0.1% steps can be typed)");
        grid.attach(&label("Size"), 0, 0, 1, 1);
        grid.attach(&size, 1, 0, 1, 1);
        grid.attach(&label("pt"), 2, 0, 1, 1);
        grid.attach(&label("Line"), 0, 1, 1, 1);
        grid.attach(&line, 1, 1, 1, 1);
        grid.attach(&label("Letters"), 0, 2, 1, 1);
        grid.attach(&tracking, 1, 2, 1, 1);
        grid.attach(&label("%"), 2, 2, 1, 1);
        root.append(&grid);

        // Color.
        let color_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        color_row.append(&label("Color"));
        let color = gtk::ColorDialogButton::new(Some(gtk::ColorDialog::new()));
        {
            let (on, updating) = (on.clone(), updating.clone());
            color.connect_rgba_notify(move |b| {
                if !updating.get() {
                    on(TextEvent::Color(color_of(&b.rgba())));
                }
            });
        }
        color_row.append(&color);
        let hex = make_entry(EntryKind::Hex, "Color as hex (8 = #888888, f80 = #FF8800)");
        color_row.append(&hex);
        root.append(&color_row);

        // Alignment, the box, and where the text sits in a fixed box.
        let (align_row, align) = button_row(
            &[
                ("format-justify-left-symbolic", "Left", TextAlign::Left),
                ("format-justify-center-symbolic", "Center", TextAlign::Center),
                ("format-justify-right-symbolic", "Right", TextAlign::Right),
                ("format-justify-fill-symbolic", "Justify (the last line left)", TextAlign::Justify),
                ("All", "Justify all lines (also the last one)", TextAlign::JustifyAll),
            ],
            {
                let on = on.clone();
                Rc::new(move |a| on(TextEvent::Align(a)))
            },
            &updating,
        );
        root.append(&align_row);
        let (sizing_row, sizing) = button_row(
            &[
                ("Auto W", "Auto width: grows with the text", TextSizing::AutoWidth),
                ("Auto H", "Auto height: a fixed width, grows downward", TextSizing::AutoHeight),
                ("Fixed", "Fixed size: text that does not fit spills out", TextSizing::Fixed),
            ],
            {
                let on = on.clone();
                Rc::new(move |s| on(TextEvent::Sizing(s)))
            },
            &updating,
        );
        root.append(&sizing_row);
        let (valign_row, valign) = button_row(
            &[
                ("Top", "Text at the top of the box", VerticalAlign::Top),
                ("Middle", "Text in the middle of the box", VerticalAlign::Middle),
                ("Bottom", "Text at the bottom of the box", VerticalAlign::Bottom),
            ],
            {
                let on = on.clone();
                Rc::new(move |v| on(TextEvent::VAlign(v)))
            },
            &updating,
        );
        root.append(&valign_row);

        // Notes about the font's files.
        let note = gtk::Label::builder().xalign(0.0).wrap(true).max_width_chars(28).margin_top(6).build();
        root.append(&note);
        let store_whole = gtk::CheckButton::with_label("Store the whole font anyway");
        store_whole.set_tooltip_text(Some("Your responsibility: the font's license was not recognized as allowing it"));
        {
            let (on, updating) = (on.clone(), updating.clone());
            store_whole.connect_toggled(move |b| {
                if !updating.get() {
                    on(TextEvent::StoreWhole(b.is_active()));
                }
            });
        }
        root.append(&store_whole);

        TextPanel {
            root,
            family,
            family_list,
            recent_list,
            recent_title,
            search,
            families,
            recent,
            style,
            style_list,
            styles,
            weight_row,
            weight,
            weight_number: number,
            entries: vec![(EntryKind::Size, size), (EntryKind::Line, line), (EntryKind::Tracking, tracking), (EntryKind::Hex, hex)],
            shown,
            color,
            align,
            valign_row,
            valign,
            sizing,
            note,
            store_whole,
            updating,
        }
    }

    /// Fill the font list (once the computer's fonts are found) and the
    /// recently used ones.
    pub fn set_families(&self, all: &[FamilyChoice], recent: &[FamilyChoice]) {
        if *self.families.borrow() != all {
            while let Some(row) = self.family_list.row_at_index(0) {
                self.family_list.remove(&row);
            }
            for c in all {
                self.family_list.append(&family_row(c));
            }
            *self.families.borrow_mut() = all.to_vec();
        }
        if *self.recent.borrow() != recent {
            while let Some(row) = self.recent_list.row_at_index(0) {
                self.recent_list.remove(&row);
            }
            for c in recent {
                self.recent_list.append(&family_row(c));
            }
            *self.recent.borrow_mut() = recent.to_vec();
        }
        self.recent_title.set_visible(!recent.is_empty());
        self.recent_list.set_visible(!recent.is_empty());
        let _ = &self.search;
    }

    /// Show the text settings (None: hide the text part).
    pub fn show(&self, info: Option<&TextInfo>) {
        let Some(info) = info else {
            self.root.set_visible(false);
            return;
        };
        self.root.set_visible(true);
        self.updating.set(true);
        let p = &info.props;
        let family = match &p.family {
            Value::Same(_) => info.family_label.as_str(),
            Value::Mixed => "Mixed fonts",
        };
        // Setting the same label again rebuilds the button's inside, which
        // GTK warns about while the button is pressed.
        if self.family.label().as_deref() != Some(family) {
            self.family.set_label(family);
        }
        // The Style list.
        if *self.styles.borrow() != info.styles {
            while let Some(row) = self.style_list.row_at_index(0) {
                self.style_list.remove(&row);
            }
            for s in &info.styles {
                let l = label(&s.label);
                l.set_margin_start(6);
                self.style_list.append(&l);
            }
            *self.styles.borrow_mut() = info.styles.clone();
        }
        let current = match (&p.weight, &p.italic) {
            (Value::Same(w), Value::Same(i)) => info.styles.iter().position(|s| s.weight == *w && s.italic == *i),
            _ => None,
        };
        let shown = match current {
            Some(i) => info.styles[i].label.clone(),
            None if p.weight == Value::Mixed || p.italic == Value::Mixed => "Mixed styles".to_string(),
            None => match p.weight {
                Value::Same(w) => format!("Weight {w}"),
                Value::Mixed => String::new(),
            },
        };
        if self.style.label().as_deref() != Some(shown.as_str()) {
            self.style.set_label(&shown);
        }
        // The weight of a variable font.
        self.weight_row.set_visible(info.weight_range.is_some());
        if let Some((low, high)) = info.weight_range {
            self.weight.set_lower(low as f64);
            self.weight.set_upper(high as f64);
            if let Value::Same(w) = p.weight {
                self.weight.set_value(w as f64);
            }
            if !self.weight_number.has_focus() {
                self.weight_number.set_text(&match p.weight {
                    Value::Same(w) => w.to_string(),
                    Value::Mixed => String::new(),
                });
            }
        }
        // Typed values.
        let percent = |v: f64| {
            let s = format!("{v:.1}");
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        };
        let pt = Unit::Pt;
        let texts = [
            (EntryKind::Size, p.size.same().map(|l| pt.format(*l))),
            (
                EntryKind::Line,
                p.spacing.same().map(|s| match s {
                    LineSpacing::Percent(v) => format!("{}%", percent(*v as f64 / 10.0)),
                    LineSpacing::Exact(l) => format!("{}pt", pt.format(*l)),
                }),
            ),
            (EntryKind::Tracking, p.tracking.same().map(|t| percent(*t as f64 / 10.0))),
            (EntryKind::Hex, p.color.same().map(|c| hex_of(*c))),
        ];
        {
            let mut shown = self.shown.borrow_mut();
            shown.clear();
            for (kind, text) in texts {
                let (text, placeholder) = match text {
                    Some(t) => (t, ""),
                    None => (String::new(), "Mixed"),
                };
                shown.push((kind, text.clone()));
                if let Some((_, entry)) = self.entries.iter().find(|(k, _)| *k == kind) {
                    if !(entry.has_focus() || entry.focus_child().is_some()) {
                        entry.set_text(&text);
                    }
                    entry.set_placeholder_text(Some(placeholder));
                }
            }
        }
        if let Value::Same(c) = p.color {
            self.color.set_rgba(&rgba(c));
        }
        for (b, a) in &self.align {
            b.set_active(p.align == Value::Same(*a));
        }
        for (b, s) in &self.sizing {
            b.set_active(p.sizing == Value::Same(*s));
        }
        for (b, v) in &self.valign {
            b.set_active(p.valign == Value::Same(*v));
        }
        self.valign_row.set_visible(p.sizing == Value::Same(TextSizing::Fixed));
        // Notes about the font.
        let (text, switch) = match &info.note {
            None => (String::new(), None),
            Some(FontNote::Missing) => ("\u{26A0} This font is not on this computer: it is shown in Source Sans 3. Install it to see it.".to_string(), None),
            Some(FontNote::PrintedAsShapes) => ("\u{26A0} This font forbids embedding: its letters are printed as shapes.".to_string(), None),
            Some(FontNote::NotShared { license, stored_anyway }) => (
                format!("\u{24D8} Only the letters used go into the pages; the whole font is not stored (license: {license})."),
                Some(*stored_anyway),
            ),
        };
        self.note.set_text(&text);
        self.note.set_visible(!text.is_empty());
        self.store_whole.set_visible(switch.is_some());
        self.store_whole.set_active(switch.unwrap_or(false));
        self.updating.set(false);
    }
}

/// Typed line spacing: a plain number or one with % is a percentage of the
/// size; a distance with a unit is exact.
pub fn parse_line_spacing(text: &str) -> Option<LineSpacing> {
    let t = text.trim();
    let number = |s: &str| editor::input::parse_length(s.trim(), Unit::Pt).ok().map(|l| l.to_pt());
    if let Some(p) = t.strip_suffix('%') {
        let v = number(p)?;
        return (v > 0.0).then(|| LineSpacing::Percent((v * 10.0).round() as u32));
    }
    if t.chars().any(|c| c.is_alphabetic()) {
        let l = editor::input::parse_length(t, Unit::Pt).ok()?;
        return (l > Length::from_units(0)).then_some(LineSpacing::Exact(l));
    }
    let v = number(t)?;
    (v > 0.0).then(|| LineSpacing::Percent((v * 10.0).round() as u32))
}

/// Typed letter spacing in % (with or without the sign), as 1/1000 of the size.
pub fn parse_tracking(text: &str) -> Option<i32> {
    let t = text.trim().trim_end_matches('%');
    let v = editor::input::parse_length(t.trim(), Unit::Pt).ok()?.to_pt();
    Some((v * 10.0).round() as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_spacing() {
        assert_eq!(parse_line_spacing("120"), Some(LineSpacing::Percent(1200)));
        assert_eq!(parse_line_spacing("115.5%"), Some(LineSpacing::Percent(1155)));
        assert_eq!(parse_line_spacing("14pt"), Some(LineSpacing::Exact(Length::from_pt(14.0))));
        assert_eq!(parse_line_spacing("5mm"), Some(LineSpacing::Exact(Length::from_mm(5.0))));
        assert_eq!(parse_line_spacing("x"), None);
        assert_eq!(parse_tracking("2%"), Some(20));
        assert_eq!(parse_tracking("0.1"), Some(1));
        assert_eq!(parse_tracking("-1.5"), Some(-15));
    }
}
