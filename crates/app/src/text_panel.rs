//! The text section of the right panel (Step 13d-4), as decided in Step 12e:
//! for selected text frames (all their text) or while typing (the selected
//! text, or what is typed next): the font (a list beside the panel with a
//! search field, Recently used first, each name in its own font), the Style
//! list, a weight slider and field for variable fonts, Size, Line spacing,
//! Letter spacing, color, alignment (left, center, right, justify, justify
//! all), Auto W / Auto H / Fixed, Top / Middle / Bottom for fixed boxes, and
//! notes about the font. Every change is one undo step (a drag too).

use crate::App;
use document::text::{Bullet, TabKind, TabStop, DEFAULT_TAB, LineSpacing, ListStyle, Numbering, VerticalTrim, TextAlign, TextCase, TextPosition, TextSizing, VerticalAlign, BUILTIN_FILE_FAMILY};
use document::units::{Length, Unit};
use editor::font_library::{FaceSource, FontLibrary};
use editor::input::{hex_of, parse_hex_color, parse_length, parse_length_at};
use editor::text_fonts::{self, FamilyChoice, FontNote, StyleChoice};
use document::styles;
use editor::text_styles;
use editor::text_style::{self, CharChange, FrameChange, ParagraphChange, TextProps, Value, PARA_AFTER, PARA_BEFORE, PARA_FIRST, PARA_LEFT, PARA_RIGHT};
use std::collections::HashMap;
use std::sync::Arc;
use ui::{icon, tr, ChoiceOption, Control, Icon, Menu, MenuItem, TextField, Widgets};
use winit::keyboard::{Key, NamedKey};

// Control ids (500 and up).
const SECTION: u32 = 500;
const FONT: u32 = 501;
const STYLE: u32 = 502;
const WEIGHT_SLIDER: u32 = 503;
const WEIGHT: u32 = 504;
const SIZE: u32 = 505;
const LINE: u32 = 506;
const LETTERS: u32 = 507;
pub const TEXT_SWATCH: u32 = 508;
const HEX: u32 = 509;
const ALIGN: u32 = 510;
const SIZING: u32 = 511;
const VALIGN: u32 = 512;
const STORE_WHOLE: u32 = 513;
const TYPOGRAPHY: u32 = 514;
const CASE_A: u32 = 516;
const CASE_B: u32 = 517;
const UNDERLINE: u32 = 518;
const STRIKE: u32 = 519;
const POSITION: u32 = 590;
/// Underline offset, thickness, strike height, thickness: 591 + i.
const LINE_FIELD: u32 = 591;
/// The Typography window's pages (Letters, Paragraph).
const TYPO_TAB: u32 = 600;
const SPACING: u32 = 601;
const SPACE_CUSTOM: u32 = 602;
const INDENTS: u32 = 603;
const LIST: u32 = 604;
const LIST_BULLET: u32 = 605;
const LIST_NUMBER: u32 = 606;
const LIST_START: u32 = 607;
const TRIM: u32 = 608;
const FEATURES_ALL: u32 = 609;
/// Details page: switches for these options (620 + i), numbers' style and
/// spacing, stylistic sets (640 + i), every option of the font (700 + i).
const FEATURE_SWITCHES: [(&str, &str); 7] = [
    ("liga", "feature-liga"),
    ("dlig", "feature-dlig"),
    ("calt", "feature-calt"),
    ("frac", "feature-frac"),
    ("zero", "feature-zero"),
    ("ordn", "feature-ordn"),
    ("kern", "feature-kern"),
];
const FEATURE_SWITCH: u32 = 620;
const NUM_STYLE: u32 = 627;
const NUM_SPACING: u32 = 628;
const STYLISTIC_SET: u32 = 640;
const FEATURE_ANY: u32 = 700;
/// Options the font applies unless told not to.
const ON_BY_DEFAULT: [&str; 4] = ["liga", "calt", "clig", "kern"];
const TRIMS: [VerticalTrim; 2] = [VerticalTrim::Standard, VerticalTrim::CapToBaseline];
const BULLETS: [Bullet; 4] = [Bullet::Disc, Bullet::Circle, Bullet::Square, Bullet::Dash];
const NUMBERINGS: [Numbering; 6] = [Numbering::Decimal, Numbering::DecimalParen, Numbering::LowerAlpha, Numbering::UpperAlpha, Numbering::LowerRoman, Numbering::UpperRoman];
/// Tab stops (Step 19a): the part's title, Add, and per stop (at most
/// `MAX_TABS`) its place 810 + i, kind 830 + i, leader 850 + i, remove 870 + i.
const TABS: u32 = 800;
const TAB_ADD: u32 = 801;
const TAB_RULER_SWITCH: u32 = 802;
const TAB_POS: u32 = 810;
const TAB_KIND: u32 = 830;
const TAB_LEADER: u32 = 850;
const TAB_REMOVE: u32 = 870;
const MAX_TABS: usize = 20;
/// Stays with the next paragraph (Step 22).
const KEEP_NEXT: u32 = 803;
/// The leaders offered: none, dots, a line, dashes, middle dots.
const LEADERS: [&str; 5] = ["", ". ", "_", "- ", "\u{B7} "];
/// Space before, after, indent left, right, first line: 610 + `PARA_*`.
const PARA_FIELD: u32 = 610;
/// A variable font's other axes: sliders 520 + i, fields 540 + i.
const AXIS_SLIDER: u32 = 520;
const AXIS_FIELD: u32 = 540;
/// Style list entries: 2000 + i.
const MENU_STYLE: u32 = 2000;
/// Named paragraph styles (Step 19c): the style button, its "⋯" menu, the
/// name field while renaming; the style list 2300 + i, "Based on" list
/// 2400 + i, and the actions.
const PSTYLE: u32 = 890;
const PSTYLE_MORE: u32 = 891;
pub const PSTYLE_NAME: u32 = 892;
const MENU_PSTYLE: u32 = 2300;
const MENU_PARENT: u32 = 2400;
const MENU_CREATE: u32 = 2490;
const MENU_UPDATE: u32 = 2491;
const MENU_CLEAR: u32 = 2492;
const MENU_RENAME: u32 = 2493;
const MENU_BASED_ON: u32 = 2494;
const MENU_DELETE: u32 = 2495;

pub fn is_text_id(id: u32) -> bool {
    (500..900).contains(&id)
}

pub fn is_text_menu(id: u32) -> bool {
    (MENU_STYLE..MENU_STYLE + 500).contains(&id)
}

const ROW: f64 = 32.0;
const FIELD_H: f64 = 26.0;
const ALIGNS: [TextAlign; 5] = [TextAlign::Left, TextAlign::Center, TextAlign::Right, TextAlign::Justify, TextAlign::JustifyAll];
const SIZINGS: [TextSizing; 3] = [TextSizing::AutoWidth, TextSizing::AutoHeight, TextSizing::Fixed];
const VALIGNS: [VerticalAlign; 3] = [VerticalAlign::Top, VerticalAlign::Middle, VerticalAlign::Bottom];
/// The case buttons, in two rows.
const CASES_A: [TextCase; 3] = [TextCase::AsTyped, TextCase::Upper, TextCase::Lower];
const CASES_B: [TextCase; 2] = [TextCase::Title, TextCase::SmallCaps];
const POSITIONS: [TextPosition; 3] = [TextPosition::Normal, TextPosition::Superscript, TextPosition::Subscript];
const TYPO_W: f64 = 320.0;

/// A family's styles and weight range (variable fonts), worked out once.
type StyleCache = std::cell::RefCell<HashMap<String, (Vec<StyleChoice>, Option<(f32, f32)>)>>;
/// A family's other variable axes, read once.
type AxisCache = std::cell::RefCell<HashMap<String, Vec<(String, f32, f32, f32)>>>;
/// A family's preview font file and face, read once.
type PreviewCache = std::cell::RefCell<HashMap<String, Option<(Arc<Vec<u8>>, u32)>>>;

/// The fonts of this computer (scanned in the background at start) and
/// what the panel needs from them, worked out once.
#[derive(Default)]
pub struct Fonts {
    pub library: Option<Arc<FontLibrary>>,
    pub families: Vec<FamilyChoice>,
    /// Per family: its styles and weight range (variable fonts).
    styles: StyleCache,
    axes: AxisCache,
    /// Per family label: a face's file for previews (None: none found).
    previews: PreviewCache,
}

/// The font list beside the panel.
pub struct FontList {
    pub search: TextField,
    scroll: f64,
    hot: Option<usize>,
}

/// One row of the font list.
enum ListRow {
    Heading(String),
    Family(FamilyChoice),
}

const LIST_W: f64 = 280.0;
const LIST_ROW: f64 = 30.0;

impl Fonts {
    /// A family's styles and weight range.
    fn styles_of(&self, family: &str) -> (Vec<StyleChoice>, Option<(f32, f32)>) {
        let Some(lib) = &self.library else { return (Vec::new(), None) };
        self.styles
            .borrow_mut()
            .entry(family.to_string())
            .or_insert_with(|| (text_fonts::styles(lib, family), text_fonts::weight_range(lib, family)))
            .clone()
    }

    /// A variable family's other axes (tag, lightest, default, heaviest).
    fn axes_of(&self, family: &str) -> Vec<(String, f32, f32, f32)> {
        let Some(lib) = &self.library else { return Vec::new() };
        self.axes.borrow_mut().entry(family.to_string()).or_insert_with(|| text_fonts::axes(lib, family)).clone()
    }

    /// The font file for a family's preview (its regular upright face).
    fn preview(&self, choice: &FamilyChoice) -> Option<(Arc<Vec<u8>>, u32)> {
        let lib = self.library.as_ref()?;
        self.previews
            .borrow_mut()
            .entry(choice.label.clone())
            .or_insert_with(|| {
                let builtin = choice.family == BUILTIN_FILE_FAMILY;
                let face = lib
                    .faces
                    .iter()
                    .filter(|f| if builtin { matches!(f.source, FaceSource::Builtin(..)) } else { f.family == choice.family })
                    .min_by_key(|f| (f.info.italic, (f.info.weight.0 as i32 - 400).abs(), f.info.variable))?;
                let index = match &face.source {
                    FaceSource::File { index, .. } => *index,
                    FaceSource::Builtin(..) => 0,
                };
                FontLibrary::file_of(face).map(|(_, b)| (Arc::new(b), index))
            })
            .clone()
    }

    /// The shown name of a family the text stores.
    fn label_of(&self, family: &str) -> String {
        if family == BUILTIN_FILE_FAMILY {
            return text_fonts::BUILTIN_LABEL.to_string();
        }
        self.families.iter().find(|c| c.family == family).map_or(family.to_string(), |c| c.label.clone())
    }
}

impl App {
    /// The text settings of the selection or the typing.
    fn text_props(&self) -> Option<TextProps> {
        text_style::read(&self.session.doc, &self.canvas.tool.selection.ids, self.typing.edit.as_ref())
    }

    /// The section's controls from `y` down; returns where the next section starts.
    pub fn text_controls(&self, c: &mut Vec<Control>, mut y: f64, left: f64, right: f64) -> f64 {
        let Some(p) = self.text_props() else { return y };
        let row = |y: f64| [left, y + (ROW - FIELD_H) / 2.0, right, y + (ROW + FIELD_H) / 2.0];
        let open = !self.settings.folded_sections.iter().any(|s| s == "text");
        c.push(Control::Section { id: SECTION, rect: [left - 4.0, y + 2.0, right, y + ROW - 2.0], text: tr!("text-section"), open });
        y += ROW;
        if !open {
            return y + 4.0;
        }
        let pt = Unit::Pt;
        let fonts = &self.fonts;
        // The named paragraph style (Step 19c): its name ("+" = own changes)
        // or a field while renaming it, and the "⋯" menu.
        if let Some(st) = text_styles::read(&self.session.doc, &self.canvas.tool.selection.ids, self.typing.edit.as_ref()) {
            let r = row(y);
            let renaming = self.right.style_rename.is_some() && matches!(&self.right.state.editing, Some((PSTYLE_NAME, _)));
            if renaming {
                let name = self.right.style_rename.as_ref().and_then(|id| styles::find(&self.session.doc.text_styles, id)).map_or(String::new(), |s| s.name.clone());
                c.push(Control::Field { id: PSTYLE_NAME, rect: [r[0], r[1], r[2] - FIELD_H - 6.0, r[3]], text: name, label: None, scrub: false });
            } else {
                let name = match &st.style {
                    Value::Same(id) => styles::find(&self.session.doc.text_styles, id).map_or_else(|| tr!("style-normal"), |s| s.name.clone()),
                    Value::Mixed => tr!("style-mixed"),
                };
                let plus = if st.changed { " +" } else { "" };
                c.push(Control::Button { id: PSTYLE, rect: [r[0], r[1], r[2] - FIELD_H - 6.0, r[3]], text: format!("{name}{plus} \u{25BE}") });
            }
            c.push(Control::IconButton { id: PSTYLE_MORE, rect: [r[2] - FIELD_H, r[1], r[2], r[3]], icon: icon(Icon::Ellipsis), active: false, tip: tr!("style-more-tip") });
            y = self.detached_rows(c, crate::items::OF_STYLE, y + ROW, left, right);
        }
        // The font and its style.
        let family = match &p.family {
            Value::Same(f) => format!("{} \u{25BE}", fonts.label_of(f)),
            Value::Mixed => format!("{} \u{25BE}", tr!("text-mixed-fonts")),
        };
        c.push(Control::Button { id: FONT, rect: row(y), text: family });
        y += ROW;
        let (styles, _) = p.family.same().map_or((Vec::new(), None), |f| fonts.styles_of(f));
        let style = match (&p.weight, &p.italic) {
            (Value::Same(w), Value::Same(i)) => styles.iter().find(|s| s.weight == *w && s.italic == *i).map_or(tr!("text-weight", weight = *w), |s| s.label.clone()),
            _ => tr!("text-mixed-styles"),
        };
        c.push(Control::Button { id: STYLE, rect: row(y), text: format!("{style} \u{25BE}") });
        y += ROW;
        // Size, line spacing, letter spacing.
        let percent = |v: f64| {
            let s = format!("{v:.1}");
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        };
        let mixed = || tr!("mixed");
        let size = p.size.same().map_or_else(mixed, |l| format!("{} pt", pt.format(*l)));
        let line = p.spacing.same().map_or_else(mixed, |s| match s {
            LineSpacing::Percent(v) => format!("{}%", percent(*v as f64 / 10.0)),
            LineSpacing::Exact(l) => format!("{}pt", pt.format(*l)),
        });
        let letters = p.tracking.same().map_or_else(mixed, |t| format!("{}%", percent(*t as f64 / 10.0)));
        let r = row(y);
        let third = (r[2] - r[0] - 16.0) / 3.0;
        for (k, (id, label, text)) in [(SIZE, tr!("text-size"), size), (LINE, tr!("text-line"), line), (LETTERS, tr!("text-letters"), letters)].into_iter().enumerate() {
            let x0 = r[0] + k as f64 * (third + 8.0);
            c.push(Control::Field { id, rect: [x0, r[1] + 12.0, x0 + third, r[3] + 12.0], text, label: Some((label, [x0, y, x0 + third, y + 12.0])), scrub: true });
        }
        y += ROW + 14.0;
        // Color.
        let r = row(y);
        let (color, hex) = match p.color {
            Value::Same(k) => (Some([k.r, k.g, k.b]), hex_of(k)),
            Value::Mixed => (None, tr!("mixed")),
        };
        c.push(Control::Note { rect: [r[0], y, r[0] + 60.0, y + ROW], text: tr!("text-color"), dim: true });
        c.push(Control::Swatch { id: TEXT_SWATCH, rect: [r[0] + 64.0, r[1], r[0] + 64.0 + FIELD_H, r[3]], color, mixed: color.is_none() });
        c.push(Control::Field { id: HEX, rect: [r[0] + 64.0 + FIELD_H + 6.0, r[1], r[2], r[3]], text: hex, label: None, scrub: false });
        y += ROW;
        // Alignment, box sizing, vertical alignment.
        let icons = [Icon::AlignLeft, Icon::AlignCenter, Icon::AlignRight, Icon::AlignJustify];
        let mut options: Vec<ChoiceOption> = icons.iter().map(|i| ChoiceOption { icon: Some(icon(*i)), text: None, tip: String::new() }).collect();
        options.push(ChoiceOption { icon: None, text: Some(tr!("text-justify-all")), tip: tr!("text-justify-all-tip") });
        c.push(Control::Choice { id: ALIGN, rect: row(y), options, selected: p.align.same().and_then(|a| ALIGNS.iter().position(|x| x == a)) });
        y += ROW;
        let text_options = |names: &[String]| names.iter().map(|t| ChoiceOption { icon: None, text: Some(t.clone()), tip: String::new() }).collect::<Vec<_>>();
        if !self.own_size_frame() {
        c.push(Control::Choice { id: SIZING, rect: row(y), options: text_options(&[tr!("text-auto-w"), tr!("text-auto-h"), tr!("text-fixed")]), selected: p.sizing.same().and_then(|s| SIZINGS.iter().position(|x| x == s)) });
        y += ROW;
        }
        if p.sizing == Value::Same(TextSizing::Fixed) && !self.own_size_frame() {
            c.push(Control::Choice { id: VALIGN, rect: row(y), options: text_options(&[tr!("text-top"), tr!("text-middle"), tr!("text-bottom")]), selected: p.valign.same().and_then(|v| VALIGNS.iter().position(|x| x == v)) });
            y += ROW;
        }
        c.push(Control::Button { id: TYPOGRAPHY, rect: row(y), text: tr!("text-typography") });
        self.right.typography_y.set(row(y)[1]);
        y += ROW;
        y = self.text_flow_controls(c, y, left, right, &p);
        // Notes about the font.
        let note = p.family.same().and_then(|f| text_fonts::note(&self.session.doc, f));
        let (text, switch) = match &note {
            None => (String::new(), None),
            Some(FontNote::Missing) => (tr!("font-note-missing"), None),
            Some(FontNote::PrintedAsShapes) => (tr!("font-note-shapes"), None),
            Some(FontNote::NotShared { license, stored_anyway }) => {
                (tr!("font-note-not-shared", license = license.to_string()), Some(*stored_anyway))
            }
        };
        for line in wrap(&text, right - left) {
            c.push(Control::Note { rect: [left, y, right, y + 20.0], text: line, dim: true });
            y += 20.0;
        }
        if let Some(on) = switch {
            c.push(Control::Toggle { id: STORE_WHOLE, rect: row(y), label: tr!("font-store-whole"), on });
            y += ROW;
        }
        y + 4.0
    }

    // --- Changes ---------------------------------------------------------------------

    /// One text change as one undo step (`live`: joined onto the previous
    /// change of the same drag).
    pub(crate) fn style_text(&mut self, what: TextWhat, live: bool) {
        let ids = self.canvas.tool.selection.ids.clone();
        let all = matches!(what, TextWhat::Frames(FrameChange::Columns(_) | FrameChange::Gap(_) | FrameChange::IgnoreWrap(_))) && self.all_frames();
        let session = &mut self.session;
        let (doc, history) = (&mut session.doc, &mut session.history);
        // "Ours" = the latest undo step is this drag's own (never a change
        // made before the drag: that once undid a font change; owner, 25 Nov).
        let ours = live && self.right.text_step.is_some() && self.right.text_step == history.latest_step();
        let done = match &what {
            TextWhat::Chars(change) => text_style::change_chars_joined(doc, history, &ids, self.typing.edit.as_mut(), change, ours),
            TextWhat::Paragraphs(change) => {
                if ours {
                    let _ = history.undo(doc);
                    self.right.text_step = None;
                }
                text_style::change_paragraphs(doc, history, &ids, self.typing.edit.as_ref(), change.clone())
            }
            TextWhat::Frames(change) => {
                if ours {
                    let _ = history.undo(doc);
                    self.right.text_step = None;
                }
                text_style::change_frames(doc, history, &ids, self.typing.edit.as_ref(), *change, all)
            }
        };
        self.right.text_step = match (live, done) {
            // A new (or joined) step of this drag.
            (true, true) => history.latest_step(),
            // Nothing changed: the drag's earlier step (if any) stays its own;
            // a paragraph step taken back above is gone.
            (true, false) if matches!(what, TextWhat::Chars(_)) && ours => self.right.text_step,
            _ => None,
        };
        if let Some(e) = self.typing.edit.as_mut() {
            // Typing goes on afterwards as a new undo step.
            e.break_burst();
        }
        if done {
            self.changed();
        }
        self.update_overlay();
    }

    /// The axis behind an axis control (its slider or field): tag and range.
    fn axis_at(&self, id: u32) -> Option<(String, f32, f32)> {
        let i = if (AXIS_SLIDER..AXIS_FIELD).contains(&id) { id - AXIS_SLIDER } else { id.checked_sub(AXIS_FIELD)? };
        let family = self.text_props()?.family.same()?.clone();
        let (tag, min, _, max) = self.fonts.axes_of(&family).into_iter().nth(i as usize)?;
        Some((tag, min, max))
    }

    /// A text field's typed text.
    pub fn text_commit(&mut self, id: u32, text: &str) {
        if id == PSTYLE_NAME {
            self.rename_style(text);
            return;
        }
        if let Some((tag, min, max)) = self.axis_at(id) {
            if let Ok(v) = text.trim().parse::<f32>() {
                self.style_text(TextWhat::Chars(CharChange::Axis(tag, v.clamp(min, max))), false);
            }
            return;
        }
        let what = match id {
            WEIGHT => text.trim().parse::<f64>().ok().map(|w| TextWhat::Chars(CharChange::Weight(w.round().clamp(1.0, 1000.0) as u16))),
            SIZE => match parse_length(text, Unit::Pt) {
                Ok(l) if l > Length::from_units(0) => Some(TextWhat::Chars(CharChange::Size(l))),
                _ => None,
            },
            LINE => text_style::parse_line_spacing(text).map(|s| TextWhat::Paragraphs(ParagraphChange::Spacing(s))),
            LETTERS => text_style::parse_tracking(text).map(|t| TextWhat::Chars(CharChange::Tracking(t))),
            LIST_START => {
                let t = text.trim().to_lowercase();
                if t.is_empty() || t.starts_with('a') {
                    Some(TextWhat::Paragraphs(ParagraphChange::ListStart(None)))
                } else {
                    t.parse::<u32>().ok().map(|n| TextWhat::Paragraphs(ParagraphChange::ListStart(Some(n.max(1)))))
                }
            }
            SPACING | PARA_FIELD..=614 => {
                let i = if id == SPACING { PARA_AFTER } else { (id - PARA_FIELD) as usize };
                match parse_length(text, Unit::Pt) {
                    Ok(l) => Some(TextWhat::Paragraphs(ParagraphChange::Length(i, if i == PARA_FIRST { l } else { l.max(Length::ZERO) }))),
                    Err(_) => None,
                }
            }
            _ if (LINE_FIELD..LINE_FIELD + 4).contains(&id) => {
                let i = (id - LINE_FIELD) as usize;
                let t = text.trim().to_lowercase();
                if t.is_empty() || t.starts_with('a') {
                    Some(TextWhat::Chars(CharChange::Line(i, None)))
                } else {
                    text_style::parse_tracking(&t).map(|v| TextWhat::Chars(CharChange::Line(i, Some(if i % 2 == 1 { v.max(1) } else { v }))))
                }
            }
            HEX => parse_hex_color(text).map(|c| TextWhat::Chars(CharChange::Color(c))),
            _ if (TAB_POS..TAB_POS + MAX_TABS as u32).contains(&id) => {
                let unit = self.session.doc.unit();
                let at = parse_length_at(text, unit, self.session.doc.density()).ok().filter(|l| *l >= Length::ZERO);
                let stops = self.text_props().and_then(|p| p.tabs.same().cloned());
                match (at, stops) {
                    (Some(at), Some(stops)) => Some(TextWhat::Paragraphs(ParagraphChange::Tabs(moved_stop(stops, (id - TAB_POS) as usize, at)))),
                    _ => None,
                }
            }
            _ => None,
        };
        if let Some(what) = what {
            self.style_text(what, false);
        }
    }

    /// A label drag: size in points, line spacing in percent (or points),
    /// letter spacing in tenths of a percent.
    pub fn text_scrub(&mut self, id: u32, dx: f64) {
        let Some(p) = self.text_props() else { return };
        let steps = (dx / 4.0).round();
        let big = if self.canvas.shift { 10.0 } else { 1.0 };
        let axis = self.axis_at(id);
        let start = self.right.text_scrub_start.get_or_insert_with(|| match id {
            _ if axis.is_some() => {
                let (tag, min, _) = axis.clone().unwrap_or_default();
                p.axes.same().and_then(|a| a.iter().find(|(t, _)| *t == tag).map(|a| a.1 as f64)).unwrap_or(min as f64)
            }
            SPACING | PARA_FIELD..=614 => {
                let i = if id == SPACING { PARA_AFTER } else { (id - PARA_FIELD) as usize };
                p.para.same().map_or(0.0, |l| l[i].units() as f64)
            }
            _ if (LINE_FIELD..LINE_FIELD + 4).contains(&id) => {
                let i = (id - LINE_FIELD) as usize;
                let own = p.lines.same().and_then(|l| l[i]);
                own.unwrap_or_else(|| document::text::auto_lines(&self.session.doc, &p.first)[i]) as f64
            }
            _ if (TAB_POS..TAB_POS + MAX_TABS as u32).contains(&id) => {
                p.tabs.same().and_then(|t| t.get((id - TAB_POS) as usize)).map_or(0.0, |s| s.at.units() as f64)
            }
            WEIGHT => p.weight.same().map_or(400.0, |w| *w as f64),
            SIZE => p.size.same().map_or(12.0, |l| l.to_pt()),
            LINE => match p.spacing.same() {
                Some(LineSpacing::Exact(l)) => l.to_pt(),
                Some(LineSpacing::Percent(v)) => *v as f64 / 10.0,
                None => 120.0,
            },
            _ => p.tracking.same().map_or(0.0, |t| *t as f64),
        });
        let start = *start;
        let what = match id {
            _ if axis.is_some() => {
                let (tag, min, max) = axis.unwrap_or_default();
                TextWhat::Chars(CharChange::Axis(tag, ((start + steps * big) as f32).clamp(min, max)))
            }
            SPACING | PARA_FIELD..=614 => {
                let i = if id == SPACING { PARA_AFTER } else { (id - PARA_FIELD) as usize };
                let (fine, normal, large) = Unit::Pt.nudges();
                let step = if self.canvas.shift { large } else if self.canvas.ctrl { fine } else { normal };
                let l = Length::from_units(start as i64 + step.units() * (dx / 4.0).round() as i64);
                TextWhat::Paragraphs(ParagraphChange::Length(i, if i == PARA_FIRST { l } else { l.max(Length::ZERO) }))
            }
            _ if (LINE_FIELD..LINE_FIELD + 4).contains(&id) => {
                let i = (id - LINE_FIELD) as usize;
                let v = (start + steps * big) as i32;
                TextWhat::Chars(CharChange::Line(i, Some(if i % 2 == 1 { v.max(1) } else { v })))
            }
            _ if (TAB_POS..TAB_POS + MAX_TABS as u32).contains(&id) => {
                let Some(stops) = p.tabs.same().cloned() else { return };
                let (fine, normal, large) = self.session.doc.unit().nudges();
                let step = if self.canvas.shift { large } else if self.canvas.ctrl { fine } else { normal };
                let at = Length::from_units((start as i64 + step.units() * (dx / 4.0).round() as i64).max(0));
                // The stop keeps its row while dragged (sorted when the list is read next).
                let mut stops = stops;
                if let Some(s) = stops.get_mut((id - TAB_POS) as usize) {
                    s.at = at;
                }
                TextWhat::Paragraphs(ParagraphChange::Tabs(stops))
            }
            WEIGHT => TextWhat::Chars(CharChange::Weight((start + steps * big).clamp(1.0, 1000.0) as u16)),
            SIZE => TextWhat::Chars(CharChange::Size(Length::from_pt((start + steps * big).max(1.0)))),
            LINE => match p.spacing.same() {
                Some(LineSpacing::Exact(_)) => TextWhat::Paragraphs(ParagraphChange::Spacing(LineSpacing::Exact(Length::from_pt((start + steps * big).max(1.0))))),
                _ => TextWhat::Paragraphs(ParagraphChange::Spacing(LineSpacing::Percent(((start + steps * big).max(1.0) * 10.0).round() as u32))),
            },
            _ => TextWhat::Chars(CharChange::Tracking((start + steps * big) as i32)),
        };
        self.style_text(what, true);
    }

    pub fn text_scrub_end(&mut self) {
        self.right.text_scrub_start = None;
        self.right.text_step = None;
    }

    /// A slider moved: the weight, or another axis.
    pub fn text_slide(&mut self, id: u32, value: f64) {
        if let Some((tag, min, max)) = self.axis_at(id) {
            let v = ((value * 10.0).round() / 10.0) as f32;
            self.style_text(TextWhat::Chars(CharChange::Axis(tag, v.clamp(min, max))), true);
            return;
        }
        self.style_text(TextWhat::Chars(CharChange::Weight(value.round() as u16)), true);
    }

    pub fn text_panel_click(&mut self, id: u32) {
        match id {
            SECTION => {
                let folded = &mut self.settings.folded_sections;
                match folded.iter().position(|s| s == "text") {
                    Some(i) => {
                        folded.remove(i);
                    }
                    None => folded.push("text".into()),
                }
                if let Err(e) = self.settings.save() {
                    eprintln!("Could not save the settings: {e}");
                }
                self.redraw();
            }
            TYPOGRAPHY => {
                self.right.typography = !self.right.typography;
                self.right.font_list = None;
                self.redraw();
            }
            FEATURES_ALL => {
                self.right.features_open = !self.right.features_open;
                self.redraw();
            }
            _ if self.feature_of(id).is_some() => {
                let (Some(tag), Some(p)) = (self.feature_of(id), self.text_props()) else { return };
                let on = !Self::feature_on(&p, &tag);
                // Back to the font's default when that is what is asked for.
                let default = ON_BY_DEFAULT.contains(&tag.as_str());
                let value = if on == default { None } else { Some(u16::from(on)) };
                self.style_text(TextWhat::Chars(CharChange::Features(vec![(tag, value)])), false);
            }
            SPACE_CUSTOM => {
                // Back to one value: Before goes away (After stays).
                let custom = self.right.space_custom || self.text_props().is_some_and(|p| p.para.same().is_none_or(|l| !l[PARA_BEFORE].is_zero()));
                self.right.space_custom = !custom;
                if custom {
                    self.style_text(TextWhat::Paragraphs(ParagraphChange::Length(PARA_BEFORE, Length::ZERO)), false);
                }
                self.redraw();
            }
            INDENTS => {
                self.right.indents_open = !self.right.indents_open;
                self.redraw();
            }
            TABS => {
                self.right.tabs_open = !self.right.tabs_open;
                self.redraw();
            }
            TAB_RULER_SWITCH => {
                self.right.tabs_open = true;
                self.toggle_tab_ruler();
            }
            TAB_ADD => {
                let mut stops = self.text_props().and_then(|p| p.tabs.same().cloned()).unwrap_or_default();
                let last = stops.iter().map(|s| s.at).max().unwrap_or(Length::ZERO);
                let kind = self.typing.tab_ruler.kind;
                stops.push(TabStop { at: Length::from_units(last.units() + DEFAULT_TAB.units()), kind, leader: String::new() });
                self.right.tabs_open = true;
                self.style_text(TextWhat::Paragraphs(ParagraphChange::Tabs(stops)), false);
            }
            _ if (TAB_REMOVE..TAB_REMOVE + MAX_TABS as u32).contains(&id) => {
                let i = (id - TAB_REMOVE) as usize;
                if let Some(mut stops) = self.text_props().and_then(|p| p.tabs.same().cloned()) {
                    if i < stops.len() {
                        stops.remove(i);
                        self.right.tabs_open = true;
                        self.typing.tab_ruler.selected = None;
                        self.style_text(TextWhat::Paragraphs(ParagraphChange::Tabs(stops)), false);
                    }
                }
            }
            KEEP_NEXT => {
                let Some(p) = self.text_props() else { return };
                self.style_text(TextWhat::Paragraphs(ParagraphChange::KeepNext(p.keep_next != Value::Same(true))), false);
            }
            UNDERLINE | STRIKE => {
                let Some(p) = self.text_props() else { return };
                let change = if id == UNDERLINE {
                    CharChange::Underline(p.underline != Value::Same(true))
                } else {
                    CharChange::Strike(p.strike != Value::Same(true))
                };
                self.style_text(TextWhat::Chars(change), false);
            }
            FONT => {
                self.right.typography = false;
                self.right.font_list = Some(FontList { search: TextField::new(""), scroll: 0.0, hot: None });
                self.redraw();
            }
            PSTYLE => self.open_style_list(),
            PSTYLE_MORE => self.open_style_actions(),
            STYLE => {
                let Some(family) = self.text_props().and_then(|p| p.family.same().cloned()) else { return };
                let (styles, _) = self.fonts.styles_of(&family);
                let items = styles.iter().enumerate().map(|(i, s)| MenuItem { id: MENU_STYLE + i as u32, label: s.label.clone(), shortcut: String::new(), enabled: true, picture: None }).collect();
                let rect = self.right_controls().controls.iter().find(|c| matches!(c, Control::Button { id: b, .. } if *b == STYLE)).map(|c| c.rect());
                let rect = rect.unwrap_or([self.mouse.0, self.mouse.1, self.mouse.0, self.mouse.1]);
                self.pages.menu = Some(Menu::at_button(rect, items, self.window_size()));
                self.redraw();
            }
            STORE_WHOLE => {
                let Some(p) = self.text_props() else { return };
                if let Some(family) = p.family.same() {
                    let on = matches!(text_fonts::note(&self.session.doc, family), Some(FontNote::NotShared { stored_anyway: false, .. }));
                    text_fonts::set_store_whole(&mut self.session.doc, family, on);
                    self.changed();
                }
                self.update_overlay();
            }
            _ => {}
        }
    }

    pub fn text_choose(&mut self, id: u32, i: usize) {
        if id == TYPO_TAB {
            let variable = self.text_props().is_some_and(|p| {
                p.family.same().is_some_and(|f| self.fonts.styles_of(f).1.is_some() || !self.fonts.axes_of(f).is_empty())
            });
            self.right.typo_page = typo_order(variable).get(i).copied().unwrap_or(0);
            self.right.typo_scroll = 0.0;
            self.redraw();
            return;
        }
        if (TAB_KIND..TAB_KIND + MAX_TABS as u32).contains(&id) || (TAB_LEADER..TAB_LEADER + MAX_TABS as u32).contains(&id) {
            let Some(mut stops) = self.text_props().and_then(|p| p.tabs.same().cloned()) else { return };
            let leader = id >= TAB_LEADER;
            let n = (id - if leader { TAB_LEADER } else { TAB_KIND }) as usize;
            let Some(stop) = stops.get_mut(n) else { return };
            if leader {
                stop.leader = LEADERS.get(i).copied().unwrap_or("").to_string();
            } else {
                stop.kind = crate::tab_ruler::KINDS.get(i).copied().unwrap_or(TabKind::Left);
                self.typing.tab_ruler.kind = stop.kind;
            }
            self.style_text(TextWhat::Paragraphs(ParagraphChange::Tabs(stops)), false);
            return;
        }
        let what = match id {
            ALIGN => ALIGNS.get(i).map(|a| TextWhat::Paragraphs(ParagraphChange::Align(*a))),
            SIZING => SIZINGS.get(i).map(|s| TextWhat::Frames(FrameChange::Sizing(*s))),
            VALIGN => VALIGNS.get(i).map(|v| TextWhat::Frames(FrameChange::VAlign(*v))),
            LIST => {
                let now = self.text_props().and_then(|p| p.list.same().copied());
                let list = match (i, now) {
                    (1, Some(l @ ListStyle::Bullet(_))) | (2, Some(l @ ListStyle::Number(_))) => l,
                    (1, _) => ListStyle::Bullet(Bullet::Disc),
                    (2, _) => ListStyle::Number(Numbering::Decimal),
                    _ => ListStyle::None,
                };
                Some(TextWhat::Paragraphs(ParagraphChange::List(list)))
            }
            TRIM => TRIMS.get(i).map(|t| TextWhat::Frames(FrameChange::Trim(*t))),
            NUM_STYLE | NUM_SPACING => {
                let (a, b) = if id == NUM_STYLE { ("lnum", "onum") } else { ("pnum", "tnum") };
                let set = |v: bool| v.then_some(1);
                Some(TextWhat::Chars(CharChange::Features(vec![(a.into(), set(i == 1)), (b.into(), set(i == 2))])))
            }
            LIST_BULLET => BULLETS.get(i).map(|b| TextWhat::Paragraphs(ParagraphChange::List(ListStyle::Bullet(*b)))),
            LIST_NUMBER => NUMBERINGS.get(i).map(|n| TextWhat::Paragraphs(ParagraphChange::List(ListStyle::Number(*n)))),
            CASE_A => CASES_A.get(i).map(|c| TextWhat::Chars(CharChange::Case(*c))),
            CASE_B => CASES_B.get(i).map(|c| TextWhat::Chars(CharChange::Case(*c))),
            POSITION => POSITIONS.get(i).map(|p| TextWhat::Chars(CharChange::Position(*p))),
            _ => None,
        };
        if let Some(what) = what {
            self.style_text(what, false);
        }
    }

    /// A style was chosen in the Style list.
    pub fn text_menu_choose(&mut self, id: u32) {
        if id >= MENU_PSTYLE {
            self.style_menu_choose(id);
            return;
        }
        let Some(p) = self.text_props() else { return };
        let Some(family) = p.family.same().cloned() else { return };
        let (styles, _) = self.fonts.styles_of(&family);
        let Some(s) = styles.get((id - MENU_STYLE) as usize).cloned() else { return };
        if let Some(lib) = self.fonts.library.clone() {
            text_fonts::add_to_document(&mut self.session.doc, &lib, &family, s.weight, s.italic);
        }
        self.style_text(TextWhat::Chars(CharChange::Face { weight: s.weight, italic: s.italic }), false);
    }

    /// The text color picked (the picker beside the panel).
    pub fn text_color(&mut self, rgb: [u8; 3], live: bool) {
        let color = document::model::Color { r: rgb[0], g: rgb[1], b: rgb[2] };
        self.style_text(TextWhat::Chars(CharChange::Color(color)), live);
    }

    /// A family was chosen in the font list: its files go into the document,
    /// it becomes the most recently used.
    fn choose_family(&mut self, family: String) {
        let (weight, italic) = self.text_props().map_or((400, false), |p| (p.weight.same().copied().unwrap_or(400), p.italic.same().copied().unwrap_or(false)));
        if let Some(lib) = self.fonts.library.clone() {
            text_fonts::add_to_document(&mut self.session.doc, &lib, &family, weight, italic);
        }
        let recent = &mut self.settings.recent_fonts;
        recent.retain(|r| r != &family);
        recent.insert(0, family.clone());
        recent.truncate(8);
        if let Err(e) = self.settings.save() {
            eprintln!("Could not save the settings: {e}");
        }
        self.right.font_list = None;
        self.style_text(TextWhat::Chars(CharChange::Family(family)), false);
    }

    // --- Named paragraph styles (Step 19c) ------------------------------------------------

    fn style_state(&self) -> Option<text_styles::StyleState> {
        text_styles::read(&self.session.doc, &self.canvas.tool.selection.ids, self.typing.edit.as_ref())
    }

    /// Where a control of the panel is (for opening a list under it).
    fn control_rect(&self, id: u32) -> [f64; 4] {
        let rect = self.right_controls().controls.iter().find(|c| c.id() == Some(id)).map(|c| c.rect());
        rect.unwrap_or([self.mouse.0, self.mouse.1, self.mouse.0, self.mouse.1])
    }

    /// A short description of a style: "24 pt · Bold".
    fn style_summary(&self, id: &str) -> String {
        let look = styles::look(&self.session.doc, id);
        let (faces, _) = self.fonts.styles_of(&look.chars.family);
        let face = faces.iter().find(|f| f.weight == look.chars.weight && f.italic == look.chars.italic).map_or_else(|| tr!("text-weight", weight = look.chars.weight), |f| f.label.clone());
        format!("{} pt \u{B7} {face}", Unit::Pt.format(look.chars.size))
    }

    /// The style button: every style (with its size and face), then
    /// "Create a style from this text".
    fn open_style_list(&mut self) {
        let Some(st) = self.style_state() else { return };
        let current = st.style.same().cloned();
        let mut items: Vec<MenuItem> = self
            .session
            .doc
            .text_styles
            .iter()
            .enumerate()
            .take(90)
            .map(|(i, s)| MenuItem {
                id: MENU_PSTYLE + i as u32,
                label: if current.as_deref() == Some(s.id.as_str()) { format!("\u{2713} {}", s.name) } else { s.name.clone() },
                shortcut: self.style_summary(&s.id),
                enabled: true,
                picture: None,
            })
            .collect();
        items.push(MenuItem { id: MENU_CREATE, label: tr!("style-create"), shortcut: String::new(), enabled: true, picture: None });
        let rect = self.control_rect(PSTYLE);
        self.pages.menu = Some(Menu::at_button(rect, items, self.window_size()));
        self.redraw();
    }

    /// The "⋯" menu: update the style, clear own changes, rename, based on, delete.
    fn open_style_actions(&mut self) {
        let Some(st) = self.style_state() else { return };
        let one = st.style.same().cloned();
        let normal = one.as_deref() == Some(styles::NORMAL);
        let name = one.as_ref().and_then(|id| styles::find(&self.session.doc.text_styles, id)).map(|s| s.name.clone()).unwrap_or_default();
        let parent = one
            .as_ref()
            .and_then(|id| styles::find(&self.session.doc.text_styles, id))
            .and_then(|s| s.based_on.as_ref())
            .and_then(|p| styles::find(&self.session.doc.text_styles, p))
            .map(|s| s.name.clone())
            .unwrap_or_default();
        let item = |id, label: String, enabled| MenuItem { id, label, shortcut: String::new(), enabled, picture: None };
        let items = vec![
            item(MENU_UPDATE, tr!("style-update", name = name.clone()), one.is_some() && st.changed),
            item(MENU_CLEAR, tr!("style-clear"), st.any),
            item(MENU_CREATE, tr!("style-create"), true),
            item(MENU_RENAME, tr!("style-rename"), one.is_some()),
            item(MENU_BASED_ON, if normal || one.is_none() { tr!("style-based-on-none") } else { tr!("style-based-on", name = parent) }, one.is_some() && !normal),
            item(MENU_DELETE, tr!("style-delete", name = name), one.is_some() && !normal),
        ];
        let rect = self.control_rect(PSTYLE_MORE);
        self.pages.menu = Some(Menu::at_button(rect, items, self.window_size()));
        self.redraw();
    }

    /// The style's font is in the document (a style may name a family the
    /// text has not used yet).
    fn style_fonts(&mut self, id: &str) {
        let look = styles::look(&self.session.doc, id);
        if let Some(lib) = self.fonts.library.clone() {
            if !self.session.doc.fonts.iter().any(|f| f.family == look.chars.family) {
                text_fonts::add_to_document(&mut self.session.doc, &lib, &look.chars.family, look.chars.weight, look.chars.italic);
            }
        }
    }

    fn style_done(&mut self, done: bool) {
        if done {
            self.changed();
        }
        self.update_overlay();
        self.redraw();
    }

    fn style_menu_choose(&mut self, id: u32) {
        let ids = self.canvas.tool.selection.ids.clone();
        let current = self.style_state().and_then(|s| s.style.same().cloned());
        match id {
            _ if (MENU_PSTYLE..MENU_PARENT).contains(&id) => {
                let Some(style) = self.session.doc.text_styles.get((id - MENU_PSTYLE) as usize).map(|s| s.id.clone()) else { return };
                self.style_fonts(&style);
                let session = &mut self.session;
                let done = text_styles::apply(&mut session.doc, &mut session.history, &ids, self.typing.edit.as_mut(), &style, false);
                self.style_done(done);
            }
            _ if (MENU_PARENT..MENU_CREATE).contains(&id) => {
                let Some(style) = current else { return };
                let parents = text_styles::possible_parents(&self.session.doc, &style);
                let Some(parent) = parents.get((id - MENU_PARENT) as usize).cloned() else { return };
                let session = &mut self.session;
                let done = text_styles::set_based_on(&mut session.doc, &mut session.history, &style, &parent);
                self.style_done(done);
            }
            MENU_CREATE => {
                let session = &mut self.session;
                let made = text_styles::create_from_text(&mut session.doc, &mut session.history, &ids, self.typing.edit.as_mut(), &tr!("style-new-name"));
                if let Some(style) = made {
                    self.style_done(true);
                    self.start_style_rename(style);
                }
            }
            MENU_UPDATE => {
                let session = &mut self.session;
                let done = text_styles::update_from_text(&mut session.doc, &mut session.history, &ids, self.typing.edit.as_mut());
                self.style_done(done);
            }
            MENU_CLEAR => {
                let session = &mut self.session;
                let done = text_styles::clear_changes(&mut session.doc, &mut session.history, &ids, self.typing.edit.as_mut());
                self.style_done(done);
            }
            MENU_RENAME => {
                if let Some(style) = current {
                    self.start_style_rename(style);
                }
            }
            MENU_BASED_ON => {
                let Some(style) = current else { return };
                let doc = &self.session.doc;
                let now = styles::find(&doc.text_styles, &style).and_then(|s| s.based_on.clone());
                let items = text_styles::possible_parents(doc, &style)
                    .iter()
                    .enumerate()
                    .take(80)
                    .filter_map(|(i, p)| {
                        let s = styles::find(&doc.text_styles, p)?;
                        let label = if now.as_deref() == Some(p.as_str()) { format!("\u{2713} {}", s.name) } else { s.name.clone() };
                        Some(MenuItem { id: MENU_PARENT + i as u32, label, shortcut: String::new(), enabled: true, picture: None })
                    })
                    .collect();
                let rect = self.control_rect(PSTYLE_MORE);
                self.pages.menu = Some(Menu::at_button(rect, items, self.window_size()));
                self.redraw();
            }
            MENU_DELETE => {
                let Some(style) = current else { return };
                let session = &mut self.session;
                let done = text_styles::delete(&mut session.doc, &mut session.history, &style);
                self.style_done(done);
            }
            _ => {}
        }
    }

    /// Typing the style's name in place of its button.
    fn start_style_rename(&mut self, style: String) {
        let name = styles::find(&self.session.doc.text_styles, &style).map(|s| s.name.clone()).unwrap_or_default();
        self.right.style_rename = Some(style);
        self.right.state.editing = Some((PSTYLE_NAME, TextField::small(&name)));
        self.redraw();
    }

    fn rename_style(&mut self, name: &str) {
        let Some(style) = self.right.style_rename.take() else { return };
        let session = &mut self.session;
        match text_styles::rename(&mut session.doc, &mut session.history, &style, name) {
            Ok(done) => self.style_done(done),
            Err(text_styles::NameProblem::Taken) => self.toast(&tr!("style-name-taken", name = name.trim().to_string())),
            Err(text_styles::NameProblem::Empty) => {}
        }
        self.redraw();
    }

    // --- The Typography list -------------------------------------------------------------

    /// Where the Typography list is (window pixels), when it is open: left
    /// of the panel, level with its button (always inside the window).
    pub fn typography_rect(&self) -> Option<[f64; 4]> {
        if !self.right.typography || self.right_width() <= 0.0 {
            return None;
        }
        let p = self.text_props()?;
        let x1 = self.window_size().0 - self.right_width() - self.story_width() - 8.0;
        let (_, h) = self.window_size();
        let height = self.typography_full_height(&p).min(h - 16.0 - crate::bars::TOOLBAR_H).max(ROW * 2.0);
        let lowest = (h - 8.0 - height).max(crate::bars::TOOLBAR_H + 8.0);
        let top = (self.right.typography_y.get() - 6.0).clamp(crate::bars::TOOLBAR_H + 8.0, lowest);
        Some([x1 - TYPO_W, top, x1, top + height])
    }

    pub fn on_typography(&self, p: (f64, f64)) -> bool {
        self.typography_rect().is_some_and(|r| p.0 >= r[0] && p.0 < r[2] && p.1 >= r[1] && p.1 < r[3])
    }

    /// Closes the list (Esc); true if it was open.
    pub fn close_typography(&mut self) -> bool {
        std::mem::take(&mut self.right.typography)
    }

    /// A press while the list is open (like the color picker): on the list
    /// it works; anywhere else the list closes. Returns true when the press
    /// is used up (outside the panel, or on the Typography button, which
    /// would open it again).
    pub fn typography_press(&mut self, p: (f64, f64)) -> bool {
        if self.typography_rect().is_none() || self.on_typography(p) {
            return false;
        }
        self.right.typography = false;
        self.redraw();
        let on_button = self.right_controls().controls.iter().any(|c| matches!(c, Control::Button { id, .. } if *id == TYPOGRAPHY) && {
            let r = c.rect();
            p.0 >= r[0] && p.0 < r[2] && p.1 >= r[1] && p.1 < r[3]
        });
        on_button || !self.on_right_panel(p)
    }

    /// With no text selected the list is closed for good (it never comes
    /// back by itself when text is selected again).
    pub fn forget_typography(&mut self) {
        if self.right.typography && self.text_props().is_none() {
            self.right.typography = false;
        }
    }

    /// The height all of the window's rows need.
    fn typography_full_height(&self, p: &TextProps) -> f64 {
        let mut scratch = Vec::new();
        self.typography_rows(p, &mut scratch, 0.0, 0.0, TYPO_W - 24.0) + 10.0
    }

    /// The list's controls (not scrolled with the panel; scrolled on their
    /// own when taller than the window: only those fully inside show).
    pub fn typography_controls(&self, c: &mut Vec<Control>) {
        let (Some(r), Some(p)) = (self.typography_rect(), self.text_props()) else { return };
        let scroll = self.right.typo_scroll.clamp(0.0, (self.typography_full_height(&p) - (r[3] - r[1])).max(0.0));
        let mut rows = Vec::new();
        self.typography_rows(&p, &mut rows, r[0] + 12.0, r[1] + 6.0 - scroll, r[2] - 12.0);
        c.extend(rows.into_iter().filter(|k| {
            let b = k.rect();
            b[1] >= r[1] && b[3] <= r[3]
        }));
    }

    /// The wheel or two fingers over the window.
    pub fn typography_scroll(&mut self, dy: f64) {
        let (Some(r), Some(p)) = (self.typography_rect(), self.text_props()) else { return };
        let most = (self.typography_full_height(&p) - (r[3] - r[1])).max(0.0);
        self.right.typo_scroll = (self.right.typo_scroll - dy).clamp(0.0, most);
        self.redraw();
    }

    /// The list's rows from `y` down; returns the bottom. Two pages like
    /// Figma's type details: Letters (case, underline, strikethrough,
    /// superscript / subscript) and Paragraph (spacing, indents).
    fn typography_rows(&self, p: &TextProps, c: &mut Vec<Control>, left: f64, mut y: f64, right: f64) -> f64 {
        let row = |y: f64| [left, y + (ROW - FIELD_H) / 2.0, right, y + (ROW + FIELD_H) / 2.0];
        let texts = |names: &[String]| names.iter().map(|t| ChoiceOption { icon: None, text: Some(t.clone()), tip: String::new() }).collect::<Vec<_>>();
        let half = (right - left - 8.0) / 2.0;
        // A variable font gets a third page with its axes.
        let fonts = &self.fonts;
        let (_, range) = p.family.same().map_or((Vec::new(), None), |f| fonts.styles_of(f));
        let variable = range.is_some() || p.family.same().is_some_and(|f| !fonts.axes_of(f).is_empty());
        let page = if self.right.typo_page == 3 && !variable { 0 } else { self.right.typo_page };
        // Pages: 0 Letters, 1 Paragraph, 2 Advanced, 3 Variable; shown with
        // Advanced last.
        let tabs: Vec<String> = if variable { vec![tr!("tab-letters"), tr!("tab-paragraph"), tr!("tab-variable"), tr!("tab-advanced")] } else { vec![tr!("tab-letters"), tr!("tab-paragraph"), tr!("tab-advanced")] };
        let order = typo_order(variable);
        c.push(Control::Choice { id: TYPO_TAB, rect: row(y), options: texts(&tabs), selected: order.iter().position(|x| *x == page) });
        y += ROW + 6.0;
        if page == 2 {
            return self.details_rows(p, c, left, y, right);
        }
        if page == 3 {
        // A variable font: each axis with its 4-letter name, a slider and
            // its number (the weight first).
            let number = |v: f64| {
                let s = format!("{v:.1}");
                s.trim_end_matches('0').trim_end_matches('.').to_string()
            };
            let axis_row = |slider: u32, field: u32, tag: &str, min: f64, max: f64, value: Option<f64>, y: f64, c: &mut Vec<Control>| {
                let r = row(y);
                c.push(Control::Slider { id: slider, rect: [r[0] + 44.0, r[1], r[2] - 70.0, r[3]], min, max, value });
                c.push(Control::Field {
                    id: field,
                    rect: [r[2] - 60.0, r[1], r[2], r[3]],
                    text: value.map_or(tr!("mixed"), number),
                    label: Some((tag.to_string(), [r[0], r[1], r[0] + 40.0, r[3]])),
                    scrub: true,
                });
            };
            if let Some((low, high)) = range {
                let weight = p.weight.same().map(|w| *w as f64);
                axis_row(WEIGHT_SLIDER, WEIGHT, "wght", low as f64, high as f64, weight, y, c);
                y += ROW;
            }
            if let Some(family) = p.family.same() {
                for (i, (tag, min, default, max)) in fonts.axes_of(family).iter().enumerate().take(20) {
                    let value = match &p.axes {
                        Value::Same(axes) => Some(axes.iter().find(|(t, _)| t == tag).map_or(*default, |a| a.1) as f64),
                        Value::Mixed => None,
                    };
                    axis_row(AXIS_SLIDER + i as u32, AXIS_FIELD + i as u32, tag, *min as f64, *max as f64, value, y, c);
                    y += ROW;
                }
            }
            return y;
        }
        if page == 1 {
            // Paragraph: one spacing between paragraphs (Figma's way), or
            // Before / After; indents folded away until asked for.
            // In points (the typographers' unit, like size and line
            // spacing); other units can be typed.
            let unit = Unit::Pt;
            let para = p.para.same().copied();
            let text = |i: usize| para.map_or(tr!("mixed"), |l| format!("{} pt", unit.format(l[i])));
            let field = |id: u32, label: &str, x0: f64, x1: f64, y: f64, text: String, c: &mut Vec<Control>| {
                let r = row(y);
                c.push(Control::Field { id, rect: [x0 + 50.0, r[1], x1, r[3]], text, label: Some((label.into(), [x0, r[1], x0 + 48.0, r[3]])), scrub: true });
            };
            let custom = self.right.space_custom || para.is_none_or(|l| !l[PARA_BEFORE].is_zero());
            if custom {
                field(PARA_FIELD + PARA_BEFORE as u32, &tr!("para-before"), left, left + half, y, text(PARA_BEFORE), c);
                field(PARA_FIELD + PARA_AFTER as u32, &tr!("para-after"), left + half + 8.0, right - FIELD_H - 6.0, y, text(PARA_AFTER), c);
            } else {
                field(SPACING, &tr!("para-spacing"), left, right - FIELD_H - 6.0, y, text(PARA_AFTER), c);
            }
            let r = row(y);
            c.push(Control::IconButton { id: SPACE_CUSTOM, rect: [right - FIELD_H, r[1], right, r[3]], icon: icon(Icon::SlidersHorizontal), active: custom, tip: tr!("para-spacing-split") });
            y += ROW + 4.0;
            // A list: bullets or numbers (made by the app), and their style.
            let list = p.list.same().copied();
            let kind = list.map(|l| match l {
                ListStyle::None => 0,
                ListStyle::Bullet(_) => 1,
                ListStyle::Number(_) => 2,
            });
            c.push(Control::Choice { id: LIST, rect: row(y), options: texts(&[tr!("text-no-list"), tr!("text-bullets"), tr!("text-numbers")]), selected: kind });
            y += ROW;
            match list {
                Some(ListStyle::Bullet(b)) => {
                    let options = texts(&["\u{2022}", "\u{25E6}", "\u{25AA}", "\u{2013}"].map(String::from));
                    c.push(Control::Choice { id: LIST_BULLET, rect: row(y), options, selected: BULLETS.iter().position(|x| *x == b) });
                    y += ROW;
                }
                Some(ListStyle::Number(n)) => {
                    let options = texts(&["1.", "1)", "a.", "A.", "i.", "I."].map(String::from));
                    c.push(Control::Choice { id: LIST_NUMBER, rect: row(y), options, selected: NUMBERINGS.iter().position(|x| *x == n) });
                    y += ROW;
                    let r = row(y);
                    let start = p.list_start.same().map_or(tr!("mixed"), |s| s.map_or(tr!("auto"), |n| n.to_string()));
                    c.push(Control::Field { id: LIST_START, rect: [left + 70.0, r[1], left + half, r[3]], text: start, label: Some((tr!("para-start-at"), [left, r[1], left + 68.0, r[3]])), scrub: false });
                    y += ROW;
                }
                _ => {}
            }
            c.push(Control::Toggle { id: KEEP_NEXT, rect: row(y), label: tr!("para-keep-next"), on: p.keep_next == Value::Same(true) });
            y += ROW + 4.0;
            let open = self.right.indents_open || para.is_none_or(|l| [PARA_LEFT, PARA_RIGHT, PARA_FIRST].iter().any(|i| !l[*i].is_zero()));
            c.push(Control::Section { id: INDENTS, rect: [left - 4.0, y + 2.0, right, y + ROW - 2.0], text: tr!("para-indents"), open });
            y += ROW;
            if open {
                field(PARA_FIELD + PARA_LEFT as u32, &tr!("para-left"), left, left + half, y, text(PARA_LEFT), c);
                field(PARA_FIELD + PARA_RIGHT as u32, &tr!("para-right"), left + half + 8.0, right, y, text(PARA_RIGHT), c);
                y += ROW;
                let r = row(y);
                c.push(Control::Field {
                    id: PARA_FIELD + PARA_FIRST as u32,
                    rect: [left + 70.0, r[1], left + half, r[3]],
                    text: text(PARA_FIRST),
                    label: Some((tr!("para-first-line"), [left, r[1], left + 68.0, r[3]])),
                    scrub: true,
                });
                y += ROW;
            }
            // Tab stops: place, kind, leader; also set on the ruler over
            // the frame while typing.
            let stops = p.tabs.same().cloned();
            let open = self.right.tabs_open || stops.as_ref().is_none_or(|t| !t.is_empty());
            c.push(Control::Section { id: TABS, rect: [left - 4.0, y + 2.0, right, y + ROW - 2.0], text: tr!("para-tabs"), open });
            y += ROW;
            if open {
                c.push(Control::Toggle { id: TAB_RULER_SWITCH, rect: row(y), label: tr!("tab-show-ruler"), on: self.settings.show_tab_ruler });
                y += ROW;
                match &stops {
                    None => {
                        c.push(Control::Note { rect: [left, y, right, y + ROW], text: tr!("para-tabs-mixed"), dim: true });
                        y += ROW;
                    }
                    Some(stops) => {
                        let unit = self.session.doc.unit();
                        let kinds = vec![
                            ChoiceOption { icon: Some(icon(Icon::AlignLeft)), text: None, tip: tr!("tab-left") },
                            ChoiceOption { icon: Some(icon(Icon::AlignCenter)), text: None, tip: tr!("tab-center") },
                            ChoiceOption { icon: Some(icon(Icon::AlignRight)), text: None, tip: tr!("tab-right") },
                            ChoiceOption { icon: None, text: Some("1.0".into()), tip: tr!("tab-decimal") },
                        ];
                        let leaders = vec![
                            ChoiceOption { icon: None, text: Some(tr!("tab-no-leader")), tip: String::new() },
                            ChoiceOption { icon: None, text: Some(". . .".into()), tip: tr!("tab-dots") },
                            ChoiceOption { icon: None, text: Some("___".into()), tip: tr!("tab-line") },
                            ChoiceOption { icon: None, text: Some("- - -".into()), tip: tr!("tab-dashes") },
                            ChoiceOption { icon: None, text: Some("\u{B7} \u{B7} \u{B7}".into()), tip: tr!("tab-middle-dots") },
                        ];
                        for (i, stop) in stops.iter().enumerate().take(MAX_TABS) {
                            let i32 = i as u32;
                            let r = row(y);
                            c.push(Control::Field {
                                id: TAB_POS + i32,
                                rect: [left + 22.0, r[1], left + 100.0, r[3]],
                                text: format!("{} {}", unit.format(stop.at), unit.name()),
                                label: Some((format!("{}", i + 1), [left, r[1], left + 20.0, r[3]])),
                                scrub: true,
                            });
                            let kind = crate::tab_ruler::KINDS.iter().position(|k| std::mem::discriminant(k) == std::mem::discriminant(&stop.kind));
                            c.push(Control::Choice { id: TAB_KIND + i32, rect: [left + 106.0, r[1], right - FIELD_H - 6.0, r[3]], options: kinds.clone(), selected: kind });
                            c.push(Control::IconButton { id: TAB_REMOVE + i32, rect: [right - FIELD_H, r[1], right, r[3]], icon: icon(Icon::X), active: false, tip: tr!("tab-remove") });
                            y += ROW;
                            let r = row(y);
                            c.push(Control::Note { rect: [left + 22.0, y, left + 80.0, y + ROW], text: tr!("tab-leader"), dim: true });
                            let leader = LEADERS.iter().position(|l| *l == stop.leader);
                            c.push(Control::Choice { id: TAB_LEADER + i32, rect: [left + 80.0, r[1], right, r[3]], options: leaders.clone(), selected: leader });
                            y += ROW + 2.0;
                        }
                    }
                }
                if stops.as_ref().is_none_or(|s| s.len() < MAX_TABS) {
                    let r = row(y);
                    c.push(Control::Button { id: TAB_ADD, rect: [left, r[1], left + half, r[3]], text: tr!("tab-add") });
                    y += ROW;
                }
            }
            // Vertical trim (the box from the capitals to the last baseline).
            y += 4.0;
            let r = row(y);
            c.push(Control::Note { rect: [left, y, left + 44.0, y + ROW], text: tr!("para-trim"), dim: true });
            c.push(Control::Choice {
                id: TRIM,
                rect: [left + 46.0, r[1], right, r[3]],
                options: texts(&[tr!("text-standard"), tr!("text-cap-to-baseline")]),
                selected: p.trim.same().and_then(|t| TRIMS.iter().position(|x| x == t)),
            });
            y += ROW;
            return y;
        }
        // Case: how the typed letters are shown (they stay as typed).
        c.push(Control::Note { rect: [left, y, right, y + ROW], text: tr!("letters-case"), dim: true });
        y += ROW;
        let case = p.case.same().copied();
        c.push(Control::Choice { id: CASE_A, rect: row(y), options: texts(&[tr!("text-as-typed"), tr!("text-upper"), tr!("text-lower")]), selected: case.and_then(|k| CASES_A.iter().position(|x| *x == k)) });
        y += ROW;
        c.push(Control::Choice { id: CASE_B, rect: row(y), options: texts(&[tr!("text-title-case"), tr!("text-small-caps")]), selected: case.and_then(|k| CASES_B.iter().position(|x| *x == k)) });
        y += ROW + 4.0;
        // Underline and strikethrough, each with its place and thickness
        // (Auto = the font's own) when it is on.
        let percent = |v: Option<i32>| {
            v.map_or(tr!("auto"), |v| {
                let t = format!("{:.1}", v as f64 / 10.0);
                format!("{}%", t.trim_end_matches('0').trim_end_matches('.'))
            })
        };
        let lines = p.lines.same().copied();
        for (k, (id, label, on, place)) in [(UNDERLINE, tr!("letters-underline"), p.underline == Value::Same(true), tr!("letters-offset")), (STRIKE, tr!("letters-strike"), p.strike == Value::Same(true), tr!("letters-height"))].into_iter().enumerate() {
            c.push(Control::Toggle { id, rect: row(y), label, on });
            y += ROW;
            if on {
                let r = row(y);
                for (j, name) in [place.clone(), tr!("letters-thick")].into_iter().enumerate() {
                    let i = k * 2 + j;
                    let x0 = left + j as f64 * (half + 8.0);
                    c.push(Control::Field {
                        id: LINE_FIELD + i as u32,
                        rect: [x0 + 50.0, r[1], x0 + half, r[3]],
                        text: lines.map_or(tr!("mixed"), |l| percent(l[i])),
                        label: Some((name, [x0, r[1], x0 + 48.0, r[3]])),
                        scrub: true,
                    });
                }
                y += ROW;
            }
        }
        y += 4.0;
        c.push(Control::Choice {
            id: POSITION,
            rect: row(y),
            options: texts(&[tr!("text-normal"), tr!("text-superscript"), tr!("text-subscript")]),
            selected: p.position.same().and_then(|k| POSITIONS.iter().position(|x| x == k)),
        });
        y + ROW
    }

    /// The font's options for the Details page: (tag, its own name).
    fn font_features(&self, p: &TextProps) -> Vec<(String, Option<String>)> {
        document::text::style_features(&self.session.doc, &p.first)
    }

    /// An option's current value (None = the font's default), Mixed as None.
    fn feature_value(p: &TextProps, tag: &str) -> Option<u16> {
        p.features.same().and_then(|f| f.iter().find(|(t, _)| t == tag).map(|f| f.1))
    }

    fn feature_on(p: &TextProps, tag: &str) -> bool {
        Self::feature_value(p, tag).map_or(ON_BY_DEFAULT.contains(&tag), |v| v > 0)
    }

    /// The Advanced page: the font's own options, only those it has;
    /// everything else in a folded list at the bottom.
    fn details_rows(&self, p: &TextProps, c: &mut Vec<Control>, left: f64, mut y: f64, right: f64) -> f64 {
        let row = |y: f64| [left, y + (ROW - FIELD_H) / 2.0, right, y + (ROW + FIELD_H) / 2.0];
        let texts = |names: &[String]| names.iter().map(|t| ChoiceOption { icon: None, text: Some(t.clone()), tip: String::new() }).collect::<Vec<_>>();
        let list = self.font_features(p);
        let has = |tag: &str| list.iter().any(|(t, _)| t == tag);
        let note = |text: &str, y: f64, c: &mut Vec<Control>| c.push(Control::Note { rect: [left, y, right, y + ROW], text: text.into(), dim: true });
        if list.is_empty() {
            note(&tr!("advanced-none"), y, c);
            return y + ROW;
        }
        // Ligatures, then numbers, then kerning.
        let switch = |i: usize, y: &mut f64, c: &mut Vec<Control>| {
            let (tag, label) = FEATURE_SWITCHES[i];
            c.push(Control::Toggle { id: FEATURE_SWITCH + i as u32, rect: row(*y), label: ui::i18n::tr(label), on: Self::feature_on(p, tag) });
            *y += ROW;
        };
        if ["liga", "dlig", "calt"].iter().any(|t| has(t)) {
            note(&tr!("advanced-ligatures"), y, c);
            y += ROW;
            for (i, (tag, _)) in FEATURE_SWITCHES.iter().enumerate().take(3) {
                if has(tag) {
                    switch(i, &mut y, c);
                }
            }
        }
        if ["lnum", "onum", "pnum", "tnum", "frac", "zero", "ordn"].iter().any(|t| has(t)) {
            note(&tr!("advanced-numbers"), y, c);
            y += ROW;
            if has("lnum") || has("onum") {
                let selected = if Self::feature_on(p, "onum") { 2 } else if Self::feature_on(p, "lnum") { 1 } else { 0 };
                c.push(Control::Choice { id: NUM_STYLE, rect: row(y), options: texts(&[tr!("text-default"), tr!("text-lining"), tr!("text-old-style")]), selected: Some(selected) });
                y += ROW;
            }
            if has("pnum") || has("tnum") {
                let selected = if Self::feature_on(p, "tnum") { 2 } else if Self::feature_on(p, "pnum") { 1 } else { 0 };
                c.push(Control::Choice { id: NUM_SPACING, rect: row(y), options: texts(&[tr!("text-default"), tr!("text-proportional"), tr!("text-tabular")]), selected: Some(selected) });
                y += ROW;
            }
            for (i, (tag, _)) in FEATURE_SWITCHES.iter().enumerate().skip(3).take(3) {
                if has(tag) {
                    switch(i, &mut y, c);
                }
            }
        }
        if has("kern") {
            switch(6, &mut y, c);
        }
        // Stylistic sets, with the font's names for them.
        let sets: Vec<&(String, Option<String>)> = list.iter().filter(|(t, _)| t.starts_with("ss") && t[2..].parse::<u8>().is_ok()).collect();
        if !sets.is_empty() {
            note(&tr!("advanced-sets"), y, c);
            y += ROW;
            for (i, (tag, name)) in sets.iter().enumerate() {
                let label = name.clone().unwrap_or_else(|| tr!("advanced-set", number = tag[2..].trim_start_matches('0')));
                c.push(Control::Toggle { id: STYLISTIC_SET + i as u32, rect: row(y), label, on: Self::feature_on(p, tag) });
                y += ROW;
            }
        }
        // Every option of the font, by its 4-letter tag (for experts; folded).
        y += 4.0;
        let open = self.right.features_open;
        c.push(Control::Section { id: FEATURES_ALL, rect: [left - 4.0, y + 2.0, right, y + ROW - 2.0], text: tr!("advanced-all", count = list.len()), open });
        y += ROW;
        if open {
            for (i, (tag, name)) in list.iter().enumerate().take(99) {
                let label = match name.clone().or_else(|| feature_description(tag)) {
                    Some(n) => format!("{tag} · {n}"),
                    None => tag.clone(),
                };
                c.push(Control::Toggle { id: FEATURE_ANY + i as u32, rect: row(y), label, on: Self::feature_on(p, tag) });
                y += ROW;
            }
        }
        y
    }

    /// The option a Details switch stands for.
    fn feature_of(&self, id: u32) -> Option<String> {
        if (FEATURE_SWITCH..FEATURE_SWITCH + FEATURE_SWITCHES.len() as u32).contains(&id) {
            return Some(FEATURE_SWITCHES[(id - FEATURE_SWITCH) as usize].0.to_string());
        }
        let p = self.text_props()?;
        let list = self.font_features(&p);
        if (STYLISTIC_SET..STYLISTIC_SET + 20).contains(&id) {
            let sets: Vec<String> = list.iter().filter(|(t, _)| t.starts_with("ss") && t[2..].parse::<u8>().is_ok()).map(|f| f.0.clone()).collect();
            return sets.get((id - STYLISTIC_SET) as usize).cloned();
        }
        if (FEATURE_ANY..FEATURE_ANY + 99).contains(&id) {
            return list.get((id - FEATURE_ANY) as usize).map(|f| f.0.clone());
        }
        None
    }

    // --- The font list ------------------------------------------------------------------

    pub fn font_list_open(&self) -> bool {
        self.right.font_list.is_some()
    }

    /// Where the list is (window pixels): left of the panel, full height.
    fn font_list_rect(&self) -> [f64; 4] {
        let (_, h) = self.window_size();
        let x1 = self.window_size().0 - self.right_width() - self.story_width() - 8.0;
        [x1 - LIST_W, crate::bars::TOOLBAR_H + 8.0, x1, h - 8.0]
    }

    /// The list's rows: Recently used (without a search), then all fonts
    /// (filtered by the search, case ignored).
    fn font_rows(&self) -> Vec<ListRow> {
        let Some(list) = &self.right.font_list else { return Vec::new() };
        let search = list.search.text.trim().to_lowercase();
        let mut out = Vec::new();
        if search.is_empty() {
            let recent: Vec<FamilyChoice> = self
                .settings
                .recent_fonts
                .iter()
                .filter_map(|f| self.fonts.families.iter().find(|c| &c.family == f).cloned())
                .collect();
            if !recent.is_empty() {
                out.push(ListRow::Heading(tr!("fonts-recent")));
                out.extend(recent.into_iter().map(ListRow::Family));
                out.push(ListRow::Heading(tr!("fonts-all")));
            }
        }
        out.extend(self.fonts.families.iter().filter(|c| search.is_empty() || c.label.to_lowercase().contains(&search)).cloned().map(ListRow::Family));
        out
    }

    /// The row at a window point.
    fn font_row_at(&self, p: (f64, f64)) -> Option<usize> {
        let r = self.font_list_rect();
        let top = r[1] + 8.0 + FIELD_H + 8.0;
        let list = self.right.font_list.as_ref()?;
        if p.0 < r[0] || p.0 >= r[2] || p.1 < top || p.1 >= r[3] {
            return None;
        }
        let i = ((p.1 - top + list.scroll) / LIST_ROW).floor() as usize;
        (i < self.font_rows().len()).then_some(i)
    }

    pub fn on_font_list(&self, p: (f64, f64)) -> bool {
        let r = self.font_list_rect();
        self.font_list_open() && p.0 >= r[0] && p.0 < r[2] && p.1 >= r[1] && p.1 < r[3]
    }

    /// A press: a family row chooses it; outside the list it closes.
    pub fn font_list_press(&mut self, p: (f64, f64)) {
        if !self.on_font_list(p) {
            self.right.font_list = None;
            self.redraw();
            return;
        }
        if let Some(i) = self.font_row_at(p) {
            if let Some(ListRow::Family(choice)) = self.font_rows().into_iter().nth(i) {
                self.choose_family(choice.family);
            }
        }
    }

    pub fn font_list_hover(&mut self, p: (f64, f64)) {
        let hot = self.font_row_at(p);
        if let Some(list) = self.right.font_list.as_mut() {
            if list.hot != hot {
                list.hot = hot;
                self.redraw();
            }
        }
    }

    pub fn font_list_scroll(&mut self, dy: f64) {
        let rows = self.font_rows().len() as f64;
        let r = self.font_list_rect();
        let room = r[3] - (r[1] + 8.0 + FIELD_H + 8.0);
        if let Some(list) = self.right.font_list.as_mut() {
            list.scroll = (list.scroll - dy).clamp(0.0, (rows * LIST_ROW - room).max(0.0));
        }
        self.redraw();
    }

    /// Keys while the list is open: typing searches, Enter takes the first
    /// match, Esc closes.
    pub fn font_list_key(&mut self, key: &Key<&str>, letter: Option<char>, text: Option<&str>) {
        let (shift, ctrl) = (self.canvas.shift, self.canvas.ctrl);
        match key {
            Key::Named(NamedKey::Escape) => self.right.font_list = None,
            Key::Named(NamedKey::Enter) => {
                let first = self.font_rows().into_iter().find_map(|r| match r {
                    ListRow::Family(c) => Some(c.family),
                    ListRow::Heading(_) => None,
                });
                if let Some(f) = first {
                    self.choose_family(f);
                }
                return;
            }
            _ => {
                let Some(list) = self.right.font_list.as_mut() else { return };
                let field_key = match key {
                    Key::Named(NamedKey::ArrowLeft) => Some(ui::FieldKey::Left),
                    Key::Named(NamedKey::ArrowRight) => Some(ui::FieldKey::Right),
                    Key::Named(NamedKey::Backspace) => Some(ui::FieldKey::Backspace),
                    Key::Named(NamedKey::Delete) => Some(ui::FieldKey::Delete),
                    _ if ctrl && letter == Some('a') => Some(ui::FieldKey::SelectAll),
                    _ => None,
                };
                match field_key {
                    Some(k) => list.search.key(k, shift, ctrl),
                    None => {
                        if let Some(t) = text.filter(|_| !ctrl) {
                            list.search.insert(t);
                        }
                    }
                }
                list.scroll = 0.0;
            }
        }
        self.redraw();
    }

    /// The list, added to the widgets (over everything but menus).
    pub fn font_list_widgets(&self, out: &mut Widgets) {
        let Some(list) = &self.right.font_list else { return };
        let theme = &self.theme;
        let r = self.font_list_rect();
        out.popups.push(r);
        let field = [r[0] + 8.0, r[1] + 8.0, r[2] - 8.0, r[1] + 8.0 + FIELD_H];
        out.fields.push((field, list.search.clone(), true));
        if list.search.text.is_empty() {
            out.labels.push(ui::Label { x: field[0] + 8.0, y: field[1] + 5.0, text: tr!("fonts-search"), dim: true });
        }
        let top = field[3] + 8.0;
        if self.fonts.library.is_none() {
            out.labels.push(ui::Label { x: r[0] + 12.0, y: top + 6.0, text: tr!("fonts-looking"), dim: true });
            return;
        }
        let mut items = Vec::new();
        for (i, row) in self.font_rows().iter().enumerate() {
            let y = top + i as f64 * LIST_ROW - list.scroll;
            if y < top - 1.0 || y + LIST_ROW > r[3] {
                continue;
            }
            match row {
                ListRow::Heading(t) => out.labels.push(ui::Label { x: r[0] + 12.0, y: y + 8.0, text: t.to_string(), dim: true }),
                ListRow::Family(c) => {
                    if list.hot == Some(i) {
                        items.push(render::ui::UiItem::Rect { rect: [r[0] + 4.0, y, r[2] - 4.0, y + LIST_ROW], color: theme.hover, radius: 4.0 });
                    }
                    // The name in its own font (only rows that are visible;
                    // in Light memory use, plain text: no font files read).
                    let light = self.memory == editor::memory::MemoryMode::Light;
                    match (!light).then(|| self.fonts.preview(c)).flatten() {
                        Some((bytes, index)) => items.push(render::ui::UiItem::FontText {
                            x: r[0] + 14.0,
                            y: y + 5.0,
                            size: 16.0,
                            max_width: LIST_W - 28.0,
                            color: theme.text,
                            text: c.label.clone(),
                            font: bytes,
                            index,
                        }),
                        None => out.labels.push(ui::Label { x: r[0] + 14.0, y: y + 7.0, text: c.label.clone(), dim: false }),
                    }
                }
            }
        }
        // Cut to the list: rows scrolled under the search field are left out above.
        out.panel.extend(items);
    }
}

/// What a text change works on.
pub(crate) enum TextWhat {
    Chars(CharChange),
    Paragraphs(ParagraphChange),
    Frames(FrameChange),
}

/// A text cut into lines of at most `width` pixels (by words).
pub(crate) fn wrap(text: &str, width: f64) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        let candidate = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
        if ui::small_label_width(&candidate) > width && !line.is_empty() {
            lines.push(std::mem::take(&mut line));
            line = word.to_string();
        } else {
            line = candidate;
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// A short plain description of common font options.
fn feature_description(tag: &str) -> Option<String> {
    let id = match tag {
        "aalt" => "feature-aalt",
        "c2sc" => "feature-c2sc",
        "calt" => "feature-calt",
        "case" => "feature-case",
        "ccmp" => "feature-ccmp",
        "clig" => "feature-clig",
        "cpsp" => "feature-cpsp",
        "dlig" => "feature-dlig",
        "dnom" => "feature-dnom",
        "frac" => "feature-frac",
        "hist" => "feature-hist",
        "hlig" => "feature-hlig",
        "kern" => "feature-kern",
        "liga" => "feature-liga",
        "lnum" => "feature-lnum",
        "locl" => "feature-locl",
        "mark" | "mkmk" => "feature-mark",
        "numr" => "feature-numr",
        "onum" => "feature-onum",
        "ordn" => "feature-ordn",
        "pnum" => "feature-pnum",
        "salt" => "feature-salt",
        "sinf" => "feature-sinf",
        "smcp" => "feature-smcp",
        "subs" => "feature-subs",
        "sups" => "feature-sups",
        "swsh" => "feature-swsh",
        "titl" => "feature-titl",
        "tnum" => "feature-tnum",
        "zero" => "feature-zero",
        _ if tag.starts_with("ss") => "feature-ss",
        _ if tag.starts_with("cv") => "feature-cv",
        _ => return None,
    };
    Some(ui::i18n::tr(id))
}

/// The Typography window's pages in the order the tabs show them.
fn typo_order(variable: bool) -> &'static [usize] {
    if variable {
        &[0, 1, 3, 2]
    } else {
        &[0, 1, 2]
    }
}

/// The stops with stop `i` moved to `at` (kept in order; a stop already
/// there is replaced).
fn moved_stop(mut stops: Vec<TabStop>, i: usize, at: Length) -> Vec<TabStop> {
    if i >= stops.len() {
        return stops;
    }
    let mut stop = stops.remove(i);
    stop.at = at;
    stops.retain(|s| s.at != at);
    stops.push(stop);
    stops.sort_by_key(|s| s.at.units());
    stops
}
