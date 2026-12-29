//! The document model: a document has pages, a page holds a tree of objects.
//! Origin is the top-left corner of the page, y increases downward (like most design apps).
//! Every page and every object has a permanent ID that is never reused.
//! All positions are page positions (also inside groups): groups have no position of their own.

use crate::units::{Length, LENGTH_UNIT};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Version of the saved data layout. Stays 1 until the first public release.
pub const FORMAT_VERSION: u32 = 1;

/// A permanent ID, unique within one document (pages and objects share the same counter).
/// Shown to the user nowhere; page numbers come from the page's place in the document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Id(u64);

impl Id {
    pub const fn get(self) -> u64 {
        self.0
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Document {
    pub format_version: u32,
    /// What one length number means; always `LENGTH_UNIT` ("1/360000 mm").
    pub length_unit: String,
    /// The unit the user sees and types in (display only; values are always
    /// stored in `length_unit`). Older data without it uses mm.
    /// Read it through `Document::unit` (which fills in the px density).
    #[serde(default)]
    pub display_unit: crate::units::Unit,
    /// Pixels per length for the px unit, exports and placing pictures in px
    /// documents (Step 20). None = not decided yet: an untouched document;
    /// then px documents use 72 per inch and others 300 (`density`). It is
    /// decided when the unit changes in a document holding objects (the old
    /// unit's density is kept) or when the user sets it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ppi: Option<crate::units::Density>,
    /// The next free ID. Only ever grows, so a deleted object's ID is never handed out again.
    pub next_id: u64,
    /// The document page size: every page without its own size has exactly
    /// this size (like a component: changing it changes all of those pages).
    pub page_size: Size,
    /// Show and print pages as spreads (two pages side by side, like a book).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub facing_pages: bool,
    /// The document's margins; a page can have its own (`Page::margins`).
    #[serde(default = "Margins::standard")]
    pub margins: Margins,
    /// Columns and rows inside the margins (for text frames later).
    #[serde(default)]
    pub grid: LayoutGrid,
    /// The extra area outside the page edge that is cut off after printing.
    #[serde(default = "Margins::standard_bleed")]
    pub bleed: Margins,
    pub pages: Vec<Page>,
    /// Fonts stored in the document (so it shows and edits the same on any
    /// computer). Their bytes are in `font_data`, saved as separate embedded
    /// files of the PDF, not in this JSON.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fonts: Vec<DocFont>,
    /// The stored fonts' bytes, by key (`fonts::font_key`).
    #[serde(skip)]
    pub font_data: std::collections::BTreeMap<String, crate::fonts::FontBytes>,
    /// The pictures the shapes' image fills show, by key (`ImageData::key`).
    /// Saved as the PDF pages' pictures, not in this JSON. Pictures no shape
    /// uses any more stay here while the document is open (undo may bring
    /// the shape back) and are left out when saving.
    #[serde(skip)]
    pub image_data: std::collections::BTreeMap<String, crate::image::ImageBytes>,
    /// The original files of pictures the PDF cannot hold completely (Step
    /// 15e-2: layered or several-page TIFFs, WebP, GIF ...), by picture key.
    /// Saved as embedded files of the PDF beside the picture, not in this JSON;
    /// copying the picture out gives them back as they came in.
    #[serde(skip)]
    pub originals: std::collections::BTreeMap<String, std::sync::Arc<crate::image::Original>>,
    /// The kind of file each picture came from ("jpg", "png", "tif" ...), by
    /// picture key, so copying it out gives the same kind (Step 15e-2).
    /// Saved on the picture in the PDF (`/DesignAppKind`), not in this JSON.
    #[serde(skip)]
    pub picture_kinds: std::collections::BTreeMap<String, String>,
    /// The named text styles (Step 19c), Normal first. Older documents
    /// without them get the ready-made set.
    #[serde(default = "crate::styles::ready_set")]
    pub text_styles: Vec<crate::styles::TextStyle>,
    /// Master pages (Step 21).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub masters: Vec<Master>,
    /// A master being edited (Step 21b; never saved).
    #[serde(skip)]
    pub editing: Option<Editing>,
    /// The item being worked in (see `crate::items`): its pages, sizes and
    /// margins are the fields above.
    #[serde(default, skip_serializing_if = "crate::items::ItemInfo::is_plain")]
    pub item: crate::items::ItemInfo,
    /// Settings this item does not share (while it is active: the shared
    /// versions of them).
    #[serde(default, skip_serializing_if = "crate::items::Own::is_empty")]
    pub own: crate::items::Own,
    /// The other items, in order.
    #[serde(default, rename = "items", skip_serializing_if = "Vec::is_empty")]
    pub waiting: Vec<crate::items::Item>,
    /// Guides across the whole canvas (positions on the canvas; straight
    /// ones only), the same for every item.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub canvas_guides: Vec<Guide>,
    /// What the active item's text uses, as last worked out.
    #[serde(skip)]
    pub text_use: crate::items::TextUse,
    /// The active item's place among all items (0 in saved files).
    #[serde(skip)]
    pub place: usize,
}

/// A font used in a document. Its details are always kept (so the document
/// can find it again on a computer that has it installed); the whole font
/// file is stored in the document only when its license allows sharing (or
/// the user asks for it). See `DocFont::stored`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocFont {
    /// Names the exact font file (`fonts::font_key`).
    pub key: String,
    pub family: String,
    pub style: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub postscript_name: Option<String>,
    /// The file's original name (for exporting it again).
    pub file_name: String,
    /// What the font's license allows (read from the font).
    #[serde(default = "unknown_sharing")]
    pub sharing: crate::fonts::Sharing,
    /// The user's choice to store the whole font although its license was
    /// not recognized as open (the user's responsibility). Never for fonts
    /// that forbid embedding.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub store_whole: bool,
}

fn unknown_sharing() -> crate::fonts::Sharing {
    crate::fonts::Sharing::Unknown
}

impl DocFont {
    /// The record of a font file (None if it is not a font file).
    pub fn of(file_name: &str, data: &[u8]) -> Option<DocFont> {
        let info = crate::fonts::face_info(data, 0)?;
        // A variable font's own style name is that of its default setting
        // ("ExtraLight"); it holds all weights.
        let style = match (info.variable, info.italic) {
            (true, false) => "Variable".to_string(),
            (true, true) => "Variable Italic".to_string(),
            _ => info.style,
        };
        Some(DocFont {
            key: crate::fonts::font_key(data),
            family: info.family,
            style,
            postscript_name: info.postscript_name,
            file_name: file_name.to_string(),
            sharing: crate::fonts::sharing(data, 0),
            store_whole: false,
        })
    }

    /// Is the whole font file stored in the document?
    pub fn stored(&self) -> bool {
        use crate::fonts::Sharing;
        match &self.sharing {
            Sharing::Open(_) => true,
            Sharing::NotAllowed(why) if why == crate::fonts::FORBIDS_EMBEDDING => false,
            _ => self.store_whole,
        }
    }
}

/// Four distances from the page edges. With facing pages, `inside` is the
/// side at the spine and `outside` the other one; otherwise inside = left
/// and outside = right.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Margins {
    pub top: Length,
    pub bottom: Length,
    pub inside: Length,
    pub outside: Length,
}

impl Margins {
    pub fn all(l: Length) -> Self {
        Margins { top: l, bottom: l, inside: l, outside: l }
    }

    /// New documents: 10 mm margins.
    pub fn standard() -> Self {
        Margins::all(Length::from_mm(10.0))
    }

    /// New documents: 3 mm bleed (the usual European print standard).
    pub fn standard_bleed() -> Self {
        Margins::all(Length::from_mm(3.0))
    }

    pub fn is_valid(&self) -> bool {
        [self.top, self.bottom, self.inside, self.outside].iter().all(|l| l.units() >= 0)
    }
}

/// Columns and rows inside the margins, with the gaps between them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayoutGrid {
    pub columns: u32,
    pub column_gap: Length,
    pub rows: u32,
    pub row_gap: Length,
}

impl Default for LayoutGrid {
    /// One column and one row (no divisions), 5 mm gaps ready for more.
    fn default() -> Self {
        LayoutGrid {
            columns: 1,
            column_gap: Length::from_mm(5.0),
            rows: 1,
            row_gap: Length::from_mm(5.0),
        }
    }
}

impl LayoutGrid {
    pub fn is_valid(&self) -> bool {
        (1..=1000).contains(&self.columns)
            && (1..=1000).contains(&self.rows)
            && self.column_gap.units() >= 0
            && self.row_gap.units() >= 0
    }
}

/// A guide grid on a page: a pattern, fitted to the margins or the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuideGrid {
    pub pattern: GridPattern,
    pub fit: GridFit,
}

/// What a guide grid divides its area into.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum GridPattern {
    /// Columns and rows with gaps (their sizes follow the area).
    Divide { columns: u32, column_gap: Length, rows: u32, row_gap: Length },
    /// The middle, both ways.
    Halves,
    /// Thirds, both ways.
    Thirds,
    /// The golden section (about 0.382 and 0.618 of the way), both ways.
    Golden,
}

/// The area a guide grid fills.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GridFit {
    Margins,
    Page,
}

/// A guide line on a page: vertical at x = `at`, or horizontal at y = `at`
/// (page positions). A spread guide runs across all pages of the spread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Guide {
    pub vertical: bool,
    pub at: Length,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub spread: bool,
    /// A diagonal guide: through this point at this angle (then `vertical`
    /// and `at` are not used). None: a straight guide.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slant: Option<Slant>,
}

/// A diagonal guide's line: through (x, y) (page position) at `angle`
/// thousandths of a degree, 0 = horizontal, counter-clockwise (0 to 179,999:
/// a line looks the same turned half way round).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Slant {
    pub x: Length,
    pub y: Length,
    pub angle: i64,
}

impl Slant {
    /// One whole degree in `angle` units.
    pub const DEGREE: i64 = 1000;

    /// The angle in degrees.
    pub fn degrees(&self) -> f64 {
        self.angle as f64 / Self::DEGREE as f64
    }

    /// The line's direction on the page (y downward), length 1.
    pub fn direction(&self) -> (f64, f64) {
        let r = self.degrees().to_radians();
        (r.cos(), -r.sin())
    }
}

impl Guide {
    /// A straight guide.
    pub fn straight(vertical: bool, at: Length) -> Guide {
        Guide { vertical, at, spread: false, slant: None }
    }

    /// A guide through (x, y) at `degrees` (counter-clockwise from
    /// horizontal, rounded to 1/1000 degree). Straight angles (0, 90, ...)
    /// give a straight guide through that point.
    pub fn at_angle(x: Length, y: Length, degrees: f64, spread: bool) -> Guide {
        let full = 180 * Slant::DEGREE;
        let angle = ((degrees * Slant::DEGREE as f64).round() as i64).rem_euclid(full);
        match angle {
            0 => Guide { vertical: false, at: y, spread, slant: None },
            a if a == 90 * Slant::DEGREE => Guide { vertical: true, at: x, spread, slant: None },
            _ => Guide { vertical: false, at: y, spread, slant: Some(Slant { x, y, angle }) },
        }
    }
}

/// A width and a height.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Size {
    pub width: Length,
    pub height: Length,
}

impl Size {
    pub fn mm(width: f64, height: f64) -> Self {
        Size {
            width: Length::from_mm(width),
            height: Length::from_mm(height),
        }
    }

    /// The size of a new document's pages: A4 upright.
    pub fn a4() -> Self {
        Size::mm(210.0, 297.0)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Page {
    pub id: Id,
    pub width: Length,
    pub height: Length,
    /// This page has a size of its own; otherwise it follows `Document::page_size`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub own_size: bool,
    /// This page's own margins (None: the document's).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margins: Option<Margins>,
    /// This page's own columns and rows (None: the document's).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid: Option<LayoutGrid>,
    /// Guide lines placed on this page.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guides: Vec<Guide>,
    /// A guide grid (Create guides, ready-made sets): its lines are worked
    /// out from these settings, so they adapt to the page size and margins.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guide_grid: Option<GuideGrid>,
    /// How the pages were last exported from this page (Step 18b).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub export: Option<ExportSettings>,
    /// The master page this page uses (Step 21; None: no master). With
    /// facing pages the page shows the master's side it sits on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub master: Option<Id>,
    /// Master objects (top level of its master side) this page no longer
    /// shows, because it got its own copy of them (Step 21b-2: "Detach from
    /// master" on one object). Emptied when the page is linked again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub detached: Vec<Id>,
    /// Page numbering starts again here (Step 21c-2: "Start numbering
    /// here"); None: the number goes on from the page before (the first
    /// page: 1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<Section>,
    /// The app added this page for text that did not fit (Step 22): the
    /// text frame it made here. Such a page goes away again when the text no
    /// longer reaches it and nothing else was put on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added_for: Option<Id>,
    /// Back to front: the first object is drawn first, the last one is on top.
    pub objects: Vec<Object>,
}

/// Where page numbering starts again (Step 21c-2): this page gets `start`
/// and the pages after it count on from there, shown in `style`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Section {
    pub start: u32,
    #[serde(default, skip_serializing_if = "PageNumberStyle::is_decimal")]
    pub style: PageNumberStyle,
}

impl Section {
    /// The highest start number that can be typed.
    pub const MAX_START: u32 = 9999;
}

/// How page numbers are written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PageNumberStyle {
    /// 1, 2, 3
    #[default]
    Decimal,
    /// i, ii, iii
    LowerRoman,
    /// I, II, III
    UpperRoman,
    /// a, b, c
    LowerAlpha,
    /// A, B, C
    UpperAlpha,
}

impl PageNumberStyle {
    pub const ALL: [PageNumberStyle; 5] =
        [PageNumberStyle::Decimal, PageNumberStyle::LowerRoman, PageNumberStyle::UpperRoman, PageNumberStyle::LowerAlpha, PageNumberStyle::UpperAlpha];

    fn is_decimal(&self) -> bool {
        *self == PageNumberStyle::Decimal
    }

    /// Number `n` (from 1) written in this style.
    pub fn write(self, n: u32) -> String {
        use crate::text::{alpha_number, roman_number};
        match self {
            PageNumberStyle::Decimal => n.to_string(),
            PageNumberStyle::LowerRoman => roman_number(n),
            PageNumberStyle::UpperRoman => roman_number(n).to_uppercase(),
            PageNumberStyle::LowerAlpha => alpha_number(n),
            PageNumberStyle::UpperAlpha => alpha_number(n).to_uppercase(),
        }
    }
}

/// A master page (Step 21): objects shown behind the own objects of every
/// page that uses it. It has a left and a right side, each a page of the
/// document page size with its own objects, margins, columns and guides; a
/// page shows the side it sits on in its spread (pages standing alone show
/// the right side), so a page that moves to the other side takes the other
/// side by itself. Pages without their own margins, columns or guide grid
/// take the side's (Step 21b).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Master {
    pub id: Id,
    pub name: String,
    #[serde(deserialize_with = "side_page")]
    pub left: Page,
    #[serde(deserialize_with = "side_page")]
    pub right: Page,
    /// One page only (Step 21b-3): every page using it, left or right,
    /// shows `right` (`left` stays empty and unused).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub one_page: bool,
    /// A one-page master shows its LEFT side (kept when it was made one
    /// page); otherwise its right side. The other side stays in the file,
    /// unused, and comes back when the second side is added again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shows_left: bool,
}

/// A master side as saved: a page, or (Step 21a files) only its objects;
/// those get their page's ID and size after loading (`fix_master_sides`).
fn side_page<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Page, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Side {
        Page(Box<Page>),
        Objects(Vec<Object>),
    }
    Ok(match Side::deserialize(d)? {
        Side::Page(p) => *p,
        Side::Objects(objects) => Page::blank(Id(0), Size { width: Length::from_units(1), height: Length::from_units(1) }, objects),
    })
}

impl Master {
    /// The page of the side a page on `side` shows.
    pub fn side_page(&self, side: crate::pages::Side) -> &Page {
        match side {
            _ if self.one_page => self.single(),
            crate::pages::Side::Left => &self.left,
            _ => &self.right,
        }
    }

    /// The sides shown (and edited): left and right with facing pages,
    /// else (or for a one-page master) the right one alone.
    pub fn shown_sides(&self, facing: bool) -> Vec<&Page> {
        if self.one_page {
            vec![self.single()]
        } else if facing {
            vec![&self.left, &self.right]
        } else {
            vec![&self.right]
        }
    }

    /// The side a one-page master shows.
    pub fn single(&self) -> &Page {
        if self.shows_left { &self.left } else { &self.right }
    }

    /// The objects of the side a page on `side` shows.
    pub fn side(&self, side: crate::pages::Side) -> &[Object] {
        &self.side_page(side).objects
    }

    /// The name a new master gets: "A-Master", "B-Master" ... (the first
    /// letter not taken), then "Master 27" ...
    pub fn next_name(masters: &[Master]) -> String {
        let taken = |n: &str| masters.iter().any(|m| m.name == n);
        for c in 'A'..='Z' {
            let name = format!("{c}-Master");
            if !taken(&name) {
                return name;
            }
        }
        (masters.len() + 1..).map(|n| format!("Master {n}")).find(|n| !taken(n)).unwrap_or_default()
    }
}

/// Editing a master (Step 21b): its sides are shown and edited as the
/// document's pages (left and right side as one spread with facing pages,
/// else the right side alone), and the real pages wait here. Commands always
/// work on the saved form (`Document::saved_form`), so undo and saving are
/// the same in both views.
#[derive(Debug, Clone, PartialEq)]
pub struct Editing {
    pub master: Id,
    pub pages: Vec<Page>,
}

impl Page {
    /// An empty page with nothing of its own.
    pub fn blank(id: Id, size: Size, objects: Vec<Object>) -> Page {
        Page {
            id,
            width: size.width,
            height: size.height,
            own_size: false,
            margins: None,
            grid: None,
            guides: Vec::new(),
            guide_grid: None,
            export: None,
            master: None,
            detached: Vec::new(),
            section: None,
            added_for: None,
            objects,
        }
    }

    pub fn size(&self) -> Size {
        Size {
            width: self.width,
            height: self.height,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Object {
    pub id: Id,
    /// Optional name for a future layers panel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Hidden (Step 15f-2, a hidden Photoshop layer): not drawn, not
    /// printed, not clicked, not measured; kept and listed in the layers.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// The blend mode it came with (Photoshop's four-letter key, e.g.
    /// "mul " = Multiply). Only remembered for now: drawn as Normal (owner,
    /// 6 Dec: blending comes with the raster tools).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend: Option<String>,
    /// Opacity in 1/1000 (1000 = solid, 500 = half see-through; Step 17a,
    /// Figma's layer opacity): the whole object fades as one piece (a
    /// group's contents do not show through each other).
    #[serde(default = "full_opacity", skip_serializing_if = "is_full_opacity")]
    pub opacity: u16,
    /// Locked (Step 17a): cannot be clicked, box-selected or moved on the
    /// page; still selectable in the layers list and changeable in the panel.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
    /// How this object was last exported (Step 18b; Figma keeps export
    /// settings on the layer): None = never, the last-used settings apply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub export: Option<ExportSettings>,
    /// A page's own copy of a master object (Step 21, "Detach from
    /// master"): the master object it came from, so linking the page to the
    /// master again can take the copy away.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_master: Option<Id>,
    /// On a master: a page number the app places by itself (Step 21c-3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_number: Option<crate::numbers::AutoNumber>,
    /// Text moves out of this object's way (Step 22; None: it does not).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wrap: Option<crate::wrap::Wrap>,
    #[serde(flatten)]
    pub kind: ObjectKind,
}

/// Export settings (Step 18b), kept with the page or object exported.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportSettings {
    pub format: crate::picture_file::ExportFormat,
    /// Pictures: pixels per inch.
    #[serde(default = "ExportSettings::standard_ppi")]
    pub ppi: f64,
    /// JPEG quality, 1-100.
    #[serde(default = "ExportSettings::standard_quality")]
    pub quality: u8,
    /// PNG, WebP, TIFF: no paper behind the page (see-through).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub see_through: bool,
    /// All pages as TIFF: one file with a page each.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub one_file: bool,
    /// Which pages (pages only, not a selection).
    #[serde(default)]
    pub pages: ExportPages,
    /// The typed page list for `ExportPages::Range`, e.g. "1-3, 5".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub range: String,
    /// PDF for print: crop marks outside the bleed (off by default: a
    /// clean sheet; print shops add their own).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub crop_marks: bool,
    /// PDF for print: a line with the file name, page number and date.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub page_info: bool,
    /// PDF for print (Step 20d): pictures sharper than this many pixels per
    /// inch are brought down to exactly it (lossless); None = Original (every
    /// picture keeps its pixels). Cropped pictures keep only the part shown
    /// either way. File > Print uses the same choice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture_ppi: Option<f64>,
    /// PDF for print: how pictures are compressed (owner, 18-20 Dec 2026):
    /// None (as stored), Lossless zip, Lossy JPEG. JPEG files that are not
    /// cut or shrunk always stay byte for byte.
    #[serde(default, skip_serializing_if = "PicturePacking::is_fast")]
    pub picture_packing: PicturePacking,
    /// PDF for print: cropped JPEGs (not made smaller) are cut without loss
    /// on their own 8/16-pixel grid instead of kept whole with the rest
    /// hidden (owner, 18 and 20 Dec: off by default; apps that ignore the
    /// hiding, like LibreOffice Draw, then show at most 15 pixels more).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cut_pictures: bool,
}

/// How a PDF for print packs pictures held as pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PicturePacking {
    /// Lossless, quick (Flate at its fast level, as the working file).
    #[default]
    Fast,
    /// Lossless, about a quarter smaller, several times slower (Flate at
    /// its normal level after PNG row predictors).
    Smaller,
    /// Lossy JPEG at the export's quality (gray and colour pictures; CMYK
    /// and black-and-white fax pictures stay lossless; see-through stays
    /// lossless beside it).
    Jpeg,
}

impl PicturePacking {
    pub fn is_fast(&self) -> bool {
        *self == PicturePacking::Fast
    }
}

impl Default for ExportSettings {
    fn default() -> Self {
        ExportSettings {
            format: Default::default(),
            ppi: Self::standard_ppi(),
            quality: Self::standard_quality(),
            see_through: false,
            one_file: false,
            pages: ExportPages::default(),
            range: String::new(),
            crop_marks: false,
            page_info: false,
            picture_ppi: None,
            picture_packing: PicturePacking::Fast,
            cut_pictures: false,
        }
    }
}

impl ExportSettings {
    pub fn standard_ppi() -> f64 {
        300.0
    }
    pub fn standard_quality() -> u8 {
        90
    }
}

/// Which pages an export takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ExportPages {
    /// The current page.
    #[default]
    This,
    All,
    /// The pages typed in `ExportSettings::range`.
    Range,
}

/// The page numbers (from 1) in a typed list like "1-3, 5" or "7-" (to the
/// end), as page indexes in the order typed, each once; nothing typed or
/// "all" = every page. None when something is not understood or a page does
/// not exist.
pub fn parse_page_range(text: &str, count: usize) -> Option<Vec<usize>> {
    if text.trim().is_empty() || text.trim().eq_ignore_ascii_case("all") {
        return (count > 0).then(|| (0..count).collect());
    }
    let mut out: Vec<usize> = Vec::new();
    let mut any = false;
    for part in text.split([',', ';']) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        any = true;
        let number = |t: &str| -> Option<usize> {
            let n: usize = t.trim().parse().ok()?;
            (1..=count).contains(&n).then_some(n)
        };
        let (from, to) = match part.split_once(['-', '–']) {
            Some((a, b)) => {
                let from = if a.trim().is_empty() { 1 } else { number(a)? };
                let to = if b.trim().is_empty() { count } else { number(b)? };
                (from, to)
            }
            None => {
                let n = number(part)?;
                (n, n)
            }
        };
        let pages: Vec<usize> = if from <= to { (from..=to).collect() } else { (to..=from).rev().collect() };
        for n in pages {
            if !out.contains(&(n - 1)) {
                out.push(n - 1);
            }
        }
    }
    (any && !out.is_empty()).then_some(out)
}

/// Opacity of a solid object, in 1/1000.
pub const FULL_OPACITY: u16 = 1000;

fn full_opacity() -> u16 {
    FULL_OPACITY
}

fn is_full_opacity(v: &u16) -> bool {
    *v >= FULL_OPACITY
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum ObjectKind {
    Group(Group),
    /// A box that holds objects, with its own fill and outline; with a layout
    /// it places its contents by itself (auto layout).
    Frame(Frame),
    Rect(BoxShape),
    Ellipse(BoxShape),
    Path(PathShape),
    /// A text frame with its story.
    Text(crate::text::TextFrame),
}

/// A frame: a box (like a rectangle, with corners, fill and outline) that
/// holds objects. Its contents are drawn on top of its box.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    pub x: Length,
    pub y: Length,
    pub width: Length,
    pub height: Length,
    #[serde(default, skip_serializing_if = "Corner::is_plain")]
    pub corner: Corner,
    #[serde(flatten)]
    pub style: Style,
    /// Auto layout: places the contents by itself. None = they stay where they are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<Layout>,
    /// Back to front.
    pub children: Vec<Object>,
    /// The frame's own box turned and/or mirrored round its middle (Step
    /// 16c-2). The contents carry their own turns (like a group's), and an
    /// auto layout arranges them along the frame's own directions.
    #[serde(default, skip_serializing_if = "crate::turn::Turn::is_none")]
    pub turn: crate::turn::Turn,
}

impl Frame {
    /// The frame's own box as a rectangle shape (for drawing and measuring).
    pub fn as_box(&self) -> BoxShape {
        BoxShape {
            x: self.x,
            y: self.y,
            width: self.width,
            height: self.height,
            corner: self.corner,
            style: self.style.clone(),
            turn: self.turn,
        }
    }
}

/// How an auto layout frame places its contents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layout {
    pub direction: Direction,
    /// Rows (or columns) continue on the next line when the frame is full.
    #[serde(default)]
    pub wrap: bool,
    /// The space between items along a row (between columns in a grid).
    pub gap: Length,
    /// The space between lines (between rows in a grid).
    pub gap_cross: Length,
    pub padding: Padding,
    /// Auto gaps: when the frame is bigger than its contents (fixed or fill
    /// along the row), the first item sits at the start, the last at the end,
    /// and the gaps between them are equal (`gap` is then not used). In a
    /// grid: columns across the width and rows down the height.
    #[serde(default)]
    pub auto_gap: bool,
    /// Where the contents sit inside the frame, and each item within its line
    /// or cell: left / center / right ...
    #[serde(default)]
    pub align_x: ItemAlign,
    /// ... and top / middle / bottom.
    #[serde(default)]
    pub align_y: ItemAlign,
    pub width: Sizing,
    pub height: Sizing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Direction {
    Row,
    Column,
    Grid { columns: u32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Padding {
    pub top: Length,
    pub right: Length,
    pub bottom: Length,
    pub left: Length,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ItemAlign {
    #[default]
    Start,
    Center,
    End,
}

/// How big a frame is along one side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Sizing {
    /// Just big enough for its contents and padding.
    #[default]
    Hug,
    /// Stays as it is.
    Fixed,
    /// As big as what it is in: the frame or group around it, or the page.
    Fill,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Group {
    /// Back to front, like the objects of a page.
    pub children: Vec<Object>,
    /// The angle the group was turned to (1/1000 degree, counter-clockwise,
    /// Step 16c). Only REMEMBERED, so its blue box and handles stay turned:
    /// the shapes inside carry the real turn (and their places).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub angle: i64,
    /// Mirrored left to right / top to bottom: also only REMEMBERED (for
    /// the lit Flip buttons); the shapes inside carry the real mirroring.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip_x: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip_y: bool,
}

fn is_zero(v: &i64) -> bool {
    *v == 0
}

/// A shape defined by its bounding box: a rectangle, or the ellipse that fits inside it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoxShape {
    pub x: Length,
    pub y: Length,
    pub width: Length,
    pub height: Length,
    /// Rounded or cut corners (rectangles only; ellipses ignore it).
    /// Older data without it has sharp corners.
    #[serde(default, skip_serializing_if = "Corner::is_plain")]
    pub corner: Corner,
    #[serde(flatten)]
    pub style: Style,
    /// Turned and/or mirrored around the box's middle (Step 16).
    #[serde(default, skip_serializing_if = "crate::turn::Turn::is_none")]
    pub turn: crate::turn::Turn,
}

/// A rectangle's corners: sharp, rounded with a radius, or cut off (the cut
/// starts `size` from the corner along both edges).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Corner {
    pub kind: Join,
    pub size: Length,
}

impl Corner {
    /// Nothing to save: sharp with no size (a sharp corner that remembers a
    /// size from before, or a round corner of size 0, is saved as it is, so
    /// reading the file back gives exactly the same).
    pub fn is_plain(&self) -> bool {
        *self == Corner::default()
    }

    pub fn is_sharp(&self) -> bool {
        self.kind == Join::Sharp || self.size.units() <= 0
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PathShape {
    /// The path's own (upright) points.
    pub segments: Vec<Segment>,
    #[serde(flatten)]
    pub style: Style,
    /// Turned and/or mirrored around the middle of its points' box (Step 16).
    #[serde(default, skip_serializing_if = "crate::turn::Turn::is_none")]
    pub turn: crate::turn::Turn,
}

/// One step of a path. Curves are cubic Bézier curves (the kind PDF uses).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op")]
pub enum Segment {
    Move { to: Point },
    Line { to: Point },
    Curve { c1: Point, c2: Point, to: Point },
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Point {
    pub x: Length,
    pub y: Length,
}

/// Fill and outline. Either can be missing; with neither, the shape is invisible.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Style {
    pub fill: Option<Color>,
    pub stroke: Option<Stroke>,
    /// A picture filling the shape (drawn over the color fill, under the
    /// outline), like Figma's image fill.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<ImageFill>,
}

/// A picture as a shape's fill (Step 15).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageFill {
    /// The picture's key in `Document::image_data`.
    pub image: String,
    #[serde(default)]
    pub mode: ImageMode,
    /// Crop: where the whole picture lies, in millionths of the shape's box
    /// (left, top, width, height), so it follows when the shape is resized.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop: Option<[i64; 4]>,
    /// Tile: one tile's width (None = the picture at 300 per inch).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tile_width: Option<Length>,
    /// Its background, see-through (the photo itself stays as it is).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clear: Option<crate::clear::ClearColor>,
}

/// How a picture sits in its shape (Figma's four modes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ImageMode {
    /// Covers the whole shape; the picture's edges are cut off.
    #[default]
    Fill,
    /// The whole picture shows; the shape may have empty space.
    Fit,
    /// Placed by hand (moved and scaled inside the shape).
    Crop,
    /// Repeated like wallpaper.
    Tile,
}

/// The fill and outline of a shape (None for groups and text frames).
pub fn style_of(kind: &ObjectKind) -> Option<&Style> {
    match kind {
        ObjectKind::Frame(f) => Some(&f.style),
        ObjectKind::Rect(b) | ObjectKind::Ellipse(b) => Some(&b.style),
        ObjectKind::Path(p) => Some(&p.style),
        ObjectKind::Group(_) | ObjectKind::Text(_) => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Stroke {
    pub color: Color,
    pub width: Length,
    /// How corners are drawn. Older files without it get sharp corners.
    #[serde(default)]
    pub join: Join,
    /// Solid or dashed (Step 17b).
    #[serde(default, skip_serializing_if = "Dash::is_solid")]
    pub dash: Dash,
    /// Dashes at their exact lengths, running on round the shape like a
    /// tape (PDF's own way). Off (the default): each side between corners
    /// holds whole dashes, stretched or squeezed a little, with a dash
    /// centred on every corner and full dashes at a line's ends.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dash_exact: bool,
    /// How the line (and each dash) ends.
    #[serde(default, skip_serializing_if = "Cap::is_flat")]
    pub cap: Cap,
    /// Where the outline lies on a closed shape's edge (open lines: always
    /// centred).
    #[serde(default, skip_serializing_if = "StrokePlace::is_centre")]
    pub place: StrokePlace,
    /// Outlines on chosen sides only, each with its own width (rectangles
    /// and frames; None = all four sides at `width`). `width` is then the
    /// widest side's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sides: Option<Sides>,
    /// Arrowheads at the start and end of an open line (Step 17c).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_arrow: Option<Arrowhead>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_arrow: Option<Arrowhead>,
}

/// An arrowhead at one end of an open line (Step 17c): its tip lands
/// exactly on the line's end point; the line stops under it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Arrowhead {
    pub head: Head,
    /// Size in percent: at 100% the head is 4 line widths long.
    #[serde(default = "Arrowhead::full")]
    pub size: u16,
}

impl Arrowhead {
    pub const MIN_SIZE: u16 = 10;
    pub const MAX_SIZE: u16 = 1000;

    fn full() -> u16 {
        100
    }

    pub fn new(head: Head) -> Self {
        Arrowhead { head, size: 100 }
    }
}

/// The arrowhead shapes. All are filled in the line's color except the open
/// arrow, which is two strokes of the line's width.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Head {
    /// A filled arrow with a notch at its back.
    Arrow,
    /// Two strokes meeting at the tip.
    OpenArrow,
    Triangle,
    Circle,
    Square,
    /// A short bar across the end.
    Bar,
}

impl Head {
    pub const ALL: [Head; 6] = [Head::Arrow, Head::OpenArrow, Head::Triangle, Head::Circle, Head::Square, Head::Bar];
}

/// The sides of a rectangle or frame that have an outline, each with its
/// own width (None = no outline on that side).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Sides {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top: Option<Length>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right: Option<Length>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottom: Option<Length>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left: Option<Length>,
}

impl Sides {
    /// Top, right, bottom, left.
    pub fn all(&self) -> [Option<Length>; 4] {
        [self.top, self.right, self.bottom, self.left]
    }

    pub fn from_all(a: [Option<Length>; 4]) -> Self {
        Sides { top: a[0], right: a[1], bottom: a[2], left: a[3] }
    }
}

/// Where a rectangle's or frame's corners are (outlines on chosen sides).
pub fn box_corner(kind: &ObjectKind) -> Option<Corner> {
    match kind {
        ObjectKind::Rect(b) => Some(b.corner),
        ObjectKind::Frame(f) => Some(f.corner),
        _ => None,
    }
}

impl Corner {
    /// A plain square corner (no rounding or cut to draw).
    pub fn is_square(&self) -> bool {
        self.kind == Join::Sharp || self.size.units() <= 0
    }
}

/// Dashes of an outline. The ready-made patterns follow the line width (a
/// thick dotted line stays dotted); your own lengths are fixed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Dash {
    #[default]
    Solid,
    /// Dashes 3 widths long, 3 widths apart.
    Dashed,
    /// Dots (round unless the ends are square) 2 widths apart.
    Dotted,
    /// A dash 4 widths long, a gap of 2, a dot, a gap of 2.
    DashDot,
    /// Own lengths.
    Own { dash: Length, gap: Length },
}

impl Dash {
    pub fn is_solid(&self) -> bool {
        *self == Dash::Solid
    }
}

/// The ends of a line and of each dash (PDF line cap: 0, 1, 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Cap {
    /// Cut off exactly at the end.
    #[default]
    Flat,
    /// A half circle beyond the end.
    Round,
    /// A half square beyond the end.
    Square,
}

impl Cap {
    pub fn is_flat(&self) -> bool {
        *self == Cap::Flat
    }
}

/// Where an outline lies on the edge of a closed shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum StrokePlace {
    /// Half inside, half outside (PDF's own kind).
    #[default]
    Centre,
    /// All inside the shape: drawn twice as wide and cut to the shape.
    Inside,
    /// All outside: drawn twice as wide and cut to the area around it.
    Outside,
}

impl StrokePlace {
    pub fn is_centre(&self) -> bool {
        *self == StrokePlace::Centre
    }
}

/// Does the outline close on itself (a rectangle, an ellipse, a closed path)?
pub fn is_closed(segments: &[Segment]) -> bool {
    segments.iter().any(|s| matches!(s, Segment::Close))
}

impl Stroke {
    /// Where it lies on these segments (open lines: always centred).
    pub fn place_on(&self, segments: &[Segment]) -> StrokePlace {
        if is_closed(segments) {
            self.place
        } else {
            StrokePlace::Centre
        }
    }

    /// The width of the line as drawn: twice the width when it lies inside
    /// or outside (half of it is then cut away by the shape's edge).
    pub fn drawn_width(&self, segments: &[Segment]) -> Length {
        match self.place_on(segments) {
            StrokePlace::Centre => self.width,
            _ => Length::from_units(self.width.units() * 2),
        }
    }

    /// The ends as drawn: a dotted line with flat ends gets round dots
    /// (a dot of no length with flat ends would not show).
    pub fn drawn_cap(&self) -> Cap {
        let dots = matches!(self.dash, Dash::Dotted) || matches!(self.dash, Dash::Own { dash, .. } if dash.units() == 0);
        if dots && self.cap == Cap::Flat {
            Cap::Round
        } else {
            self.cap
        }
    }

    /// Dashes fitted to the corners (drawn as separate pieces)?
    /// Each side's width (top, right, bottom, left; None = no outline).
    pub fn side_widths(&self) -> [Option<Length>; 4] {
        match self.sides {
            Some(s) => s.all(),
            None => [Some(self.width); 4],
        }
    }

    /// Sets the sides, keeping the data simple: four equal sides are the
    /// plain outline again; `width` follows the widest side.
    pub fn set_sides(&mut self, sides: [Option<Length>; 4]) {
        if let Some(widest) = sides.iter().flatten().max() {
            self.width = *widest;
        }
        self.sides = if sides.iter().all(|s| *s == Some(self.width)) { None } else { Some(Sides::from_all(sides)) };
    }

    /// Has arrowheads (they show only on open lines)?
    pub fn has_arrows(&self) -> bool {
        self.start_arrow.is_some() || self.end_arrow.is_some()
    }

    /// Ready-made patterns are always fitted; own lengths unless exact.
    pub fn fits_dashes(&self) -> bool {
        !self.dash_pattern().is_empty() && !(self.dash_exact && matches!(self.dash, Dash::Own { .. }))
    }

    /// The dash pattern in points (on, off, on, off ...); empty = solid.
    pub fn dash_pattern(&self) -> Vec<f64> {
        let w = self.width.to_pt();
        match self.dash {
            Dash::Solid => Vec::new(),
            Dash::Dashed => vec![3.0 * w, 3.0 * w],
            Dash::Dotted => vec![0.0, 2.0 * w],
            Dash::DashDot => vec![4.0 * w, 2.0 * w, 0.0, 2.0 * w],
            Dash::Own { dash, gap } if gap.units() > 0 => vec![dash.to_pt(), gap.to_pt()],
            Dash::Own { .. } => Vec::new(),
        }
    }
}

/// The corner style of an outline (PDF line join: 0, 1, 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Join {
    /// Pointed corners (they reach beyond half the line width).
    #[default]
    Sharp,
    Round,
    /// Cut off flat.
    Cut,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Point {
    pub fn mm(x: f64, y: f64) -> Self {
        Point {
            x: Length::from_mm(x),
            y: Length::from_mm(y),
        }
    }
}

impl Style {
    pub fn fill(color: Color) -> Self {
        Style {
            fill: Some(color),
            stroke: None,
            image: None,
        }
    }
}

impl Object {
    pub fn new(id: Id, kind: ObjectKind) -> Self {
        Object {
            id,
            name: None,
            hidden: false,
            blend: None,
            opacity: FULL_OPACITY,
            locked: false,
            export: None,
            from_master: None,
            auto_number: None,
            wrap: None,
            kind,
        }
    }

    /// Partly see-through (opacity below 100%)?
    pub fn faded(&self) -> bool {
        self.opacity < FULL_OPACITY
    }

    /// The opacity as a fraction (0.0 to 1.0).
    pub fn alpha(&self) -> f32 {
        self.opacity.min(FULL_OPACITY) as f32 / FULL_OPACITY as f32
    }

    /// The objects inside this one (empty unless it is a group or a frame).
    pub fn children(&self) -> &[Object] {
        match &self.kind {
            ObjectKind::Group(g) => &g.children,
            ObjectKind::Frame(f) => &f.children,
            _ => &[],
        }
    }

    /// The objects inside this one, to change them.
    pub fn children_mut(&mut self) -> Option<&mut Vec<Object>> {
        match &mut self.kind {
            ObjectKind::Group(g) => Some(&mut g.children),
            ObjectKind::Frame(f) => Some(&mut f.children),
            _ => None,
        }
    }
}

/// Depth-first search for an object in a list of objects and their groups.
fn find_in(objects: &[Object], id: Id) -> Option<&Object> {
    for object in objects {
        if object.id == id {
            return Some(object);
        }
        if let Some(found) = find_in(object.children(), id) {
            return Some(found);
        }
    }
    None
}

fn find_in_mut(objects: &mut [Object], id: Id) -> Option<&mut Object> {
    for object in objects {
        if object.id == id {
            return Some(object);
        }
        if let Some(children) = object.children_mut() {
            if let Some(found) = find_in_mut(children, id) {
                return Some(found);
            }
        }
    }
    None
}

/// Call `f` for every object in the list, including those inside groups (parents first).
pub fn for_each_object(objects: &[Object], f: &mut impl FnMut(&Object)) {
    for object in objects {
        f(object);
        for_each_object(object.children(), f);
    }
}

impl Document {
    /// The pixel density: the document's own, or (not decided yet) 72 per
    /// inch for px documents and 300 for others.
    pub fn density(&self) -> crate::units::Density {
        use crate::units::Density;
        self.ppi.unwrap_or(if self.display_unit.is_px() { Density::SCREEN } else { Density::PRINT })
    }

    /// The unit lengths are shown and typed in (px at the document's density).
    pub fn unit(&self) -> crate::units::Unit {
        match self.display_unit {
            crate::units::Unit::Px(_) => crate::units::Unit::Px(self.density()),
            u => u,
        }
    }

    /// Does any page hold an object?
    pub fn has_objects(&self) -> bool {
        self.pages.iter().any(|p| !p.objects.is_empty())
    }

    /// An empty document with no pages.
    pub fn new() -> Self {
        Document {
            format_version: FORMAT_VERSION,
            length_unit: LENGTH_UNIT.to_string(),
            display_unit: crate::units::Unit::default(),
            ppi: None,
            next_id: 1,
            page_size: Size::a4(),
            facing_pages: false,
            margins: Margins::standard(),
            grid: LayoutGrid::default(),
            bleed: Margins::standard_bleed(),
            pages: Vec::new(),
            fonts: Vec::new(),
            font_data: Default::default(),
            image_data: Default::default(),
            originals: Default::default(),
            picture_kinds: Default::default(),
            text_styles: crate::styles::ready_set(),
            masters: Vec::new(),
            editing: None,
            item: Default::default(),
            own: Default::default(),
            waiting: Vec::new(),
            canvas_guides: Vec::new(),
            text_use: Default::default(),
            place: 0,
        }
    }

    /// The master page with this ID.
    pub fn master(&self, id: Id) -> Option<&Master> {
        self.masters.iter().find(|m| m.id == id)
    }

    /// The master objects the page at `index` shows behind its own (its
    /// master's side for the page's place in its spread).
    pub fn master_objects(&self, index: usize) -> std::borrow::Cow<'_, [Object]> {
        use std::borrow::Cow;
        let Some(page) = self.pages.get(index) else { return Cow::Borrowed(&[]) };
        match page.master.and_then(|id| self.master(id)) {
            Some(m) => {
                let side = crate::pages::side(self, index);
                self.shown_from(m, m.side_page(side), side, &page.detached)
            }
            None => Cow::Borrowed(&[]),
        }
    }

    /// What a page on `side` shows of a master's side page: without the
    /// objects it detached, and with a one-page master's automatic page
    /// numbers on a left page's own edge.
    fn shown_from<'a>(&self, m: &Master, from: &'a Page, side: crate::pages::Side, detached: &[Id]) -> std::borrow::Cow<'a, [Object]> {
        use std::borrow::Cow;
        let all = &from.objects;
        let mirror = m.one_page && side == crate::pages::Side::Left && crate::numbers::any_mirrored(all);
        if !mirror && !all.iter().any(|o| detached.contains(&o.id)) {
            return Cow::Borrowed(all);
        }
        let kept = all.iter().filter(|o| !detached.contains(&o.id));
        Cow::Owned(kept.map(|o| if mirror { crate::numbers::mirrored(self, from, o) } else { o.clone() }).collect())
    }

    /// Every object list of the document: each page's, then each master
    /// side's (for walks that must see master objects too: fonts, pictures,
    /// layout, scaling).
    pub fn object_lists(&self) -> impl Iterator<Item = &Vec<Object>> {
        self.pages.iter().map(|p| &p.objects).chain(self.masters.iter().flat_map(|m| [&m.left.objects, &m.right.objects]))
    }

    /// An object on a master page (with everything inside the masters'
    /// groups and frames), to change it.
    pub fn find_master_object_mut(&mut self, id: Id) -> Option<&mut Object> {
        fn find(list: &mut [Object], id: Id) -> Option<&mut Object> {
            for o in list {
                if o.id == id {
                    return Some(o);
                }
                if let Some(found) = o.children_mut().and_then(|c| find(c, id)) {
                    return Some(found);
                }
            }
            None
        }
        self.masters.iter_mut().find_map(|m| find(&mut m.left.objects, id).or_else(|| find(&mut m.right.objects, id)))
    }

    /// `object_lists`, to change them.
    pub fn object_lists_mut(&mut self) -> impl Iterator<Item = &mut Vec<Object>> {
        self.pages.iter_mut().map(|p| &mut p.objects).chain(self.masters.iter_mut().flat_map(|m| [&mut m.left.objects, &mut m.right.objects]))
    }

    /// Hand out a new ID. IDs start at 1 and are never reused.
    pub fn new_id(&mut self) -> Id {
        let id = Id(self.next_id);
        self.next_id += 1;
        id
    }

    /// Record a font file in the document (once: the same bytes count once),
    /// keep its bytes, and return its key. None if it is not a font file.
    pub fn add_font(&mut self, file_name: &str, data: Vec<u8>) -> Option<String> {
        let record = DocFont::of(file_name, &data)?;
        let key = record.key.clone();
        if !self.fonts.iter().any(|f| f.key == key) {
            self.fonts.push(record);
        }
        self.font_data.entry(key.clone()).or_insert_with(|| std::sync::Arc::new(data));
        Some(key)
    }

    /// Give an object (and everything inside it) new IDs.
    pub fn renumber(&mut self, object: &mut Object) {
        object.id = self.new_id();
        if let Some(children) = object.children_mut() {
            for child in children {
                self.renumber(child);
            }
        }
    }

    /// Add an empty page at the end and return it. A size other than the
    /// document page size becomes the page's own size.
    pub fn add_page(&mut self, width: Length, height: Length) -> &mut Page {
        let id = self.new_id();
        let own_size = Size { width, height } != self.page_size;
        self.pages.push(Page {
            id,
            width,
            height,
            own_size,
            margins: None,
            grid: None,
            guides: Vec::new(),
            guide_grid: None,
            export: None,
            master: None,
            detached: Vec::new(),
            section: None,
            added_for: None,
            objects: Vec::new(),
        });
        self.pages.last_mut().expect("a page was just added")
    }

    /// Pages that follow the document size but have another size get their
    /// own size (for files from before page sizes were shared, or edited by hand).
    pub fn fix_page_sizes(&mut self) {
        for item in &mut self.waiting {
            for page in &mut item.pages {
                page.own_size |= page.size() != item.page_size;
            }
        }
        let size = self.page_size;
        for page in &mut self.pages {
            if !page.own_size && page.size() != size {
                page.own_size = true;
            }
        }
    }

    /// The document's pages, also while a master is edited (then
    /// `pages` holds the master's sides and these wait).
    pub fn real_pages(&self) -> &[Page] {
        match &self.editing {
            Some(e) => &e.pages,
            None => &self.pages,
        }
    }

    /// Where the page with this ID is (0 = first page), if it exists.
    pub fn page_index(&self, id: Id) -> Option<usize> {
        self.pages.iter().position(|p| p.id == id)
    }

    /// The object with this ID, on any page (also a master's side), at any
    /// depth.
    pub fn find_object(&self, id: Id) -> Option<&Object> {
        self.all_pages().find_map(|p| find_in(&p.objects, id))
    }

    pub fn find_object_mut(&mut self, id: Id) -> Option<&mut Object> {
        self.all_pages_mut().find_map(|p| find_in_mut(&mut p.objects, id))
    }

    /// The pages, then the masters' sides (Step 21b), then the pages waiting
    /// while a master is edited.
    pub fn all_pages(&self) -> impl Iterator<Item = &Page> {
        let waiting = self.editing.iter().flat_map(|e| e.pages.iter());
        self.pages.iter().chain(self.masters.iter().flat_map(|m| [&m.left, &m.right])).chain(waiting)
    }

    pub fn all_pages_mut(&mut self) -> impl Iterator<Item = &mut Page> {
        let waiting = self.editing.iter_mut().flat_map(|e| e.pages.iter_mut());
        self.pages.iter_mut().chain(self.masters.iter_mut().flat_map(|m| [&mut m.left, &mut m.right])).chain(waiting)
    }

    /// A page or master side by its ID.
    pub fn page_by_id_mut(&mut self, id: Id) -> Option<&mut Page> {
        self.all_pages_mut().find(|p| p.id == id)
    }

    /// Any page by its id (a page, a page waiting while a master is edited,
    /// or a master side) with the master objects it shows under its own:
    /// for the small pictures in the page list.
    pub fn shown_page(&self, id: Id) -> Option<(&Page, std::borrow::Cow<'_, [Object]>)> {
        use std::borrow::Cow;
        if let Some(i) = self.pages.iter().position(|p| p.id == id) {
            return Some((&self.pages[i], self.master_objects(i)));
        }
        if let Some(e) = &self.editing {
            if let Some(j) = e.pages.iter().position(|p| p.id == id) {
                let page = &e.pages[j];
                let side = crate::pages::side_among(self.facing_pages, j);
                let objects = page.master.and_then(|m| self.master(m)).map_or(Cow::Borrowed(&[][..]), |m| {
                    let from = m.side_page(side);
                    // The master being edited lies in the pages for now.
                    let live = self.pages.iter().find(|p| e.master == m.id && p.id == from.id);
                    self.shown_from(m, live.unwrap_or(from), side, &page.detached)
                });
                return Some((page, objects));
            }
        }
        for item in &self.waiting {
            let Some(j) = item.pages.iter().position(|p| p.id == id) else { continue };
            let page = &item.pages[j];
            let side = crate::pages::side_among(item.facing_pages, j);
            // Its own version of the master, else the shared one (which the
            // active item may have put aside).
            let version = |m: Id| {
                let own = item.own.masters.iter().chain(&self.own.masters).find(|v| v.id == m);
                own.or_else(|| self.master(m))
            };
            let objects = page.master.and_then(version).map_or(Cow::Borrowed(&[][..]), |m| self.shown_from(m, m.side_page(side), side, &page.detached));
            return Some((page, objects));
        }
        self.masters.iter().flat_map(|m| [&m.left, &m.right]).find(|p| p.id == id).map(|p| (p, std::borrow::Cow::Borrowed(&[][..])))
    }

    /// The master side the page at `index` shows (None: no master).
    pub fn master_page(&self, index: usize) -> Option<&Page> {
        let master = self.master(self.pages.get(index)?.master?)?;
        Some(master.side_page(crate::pages::side(self, index)))
    }

    /// Show a master's sides as the pages, to edit them (Step 21b). False
    /// when another master is being edited or there is no such master.
    pub fn start_editing(&mut self, id: Id) -> bool {
        if self.editing.is_some() {
            return false;
        }
        let Some(m) = self.masters.iter_mut().find(|m| m.id == id) else { return false };
        let facing = self.facing_pages;
        let take = |side: &mut Page| {
            let placeholder = Page::blank(side.id, side.size(), Vec::new());
            std::mem::replace(side, placeholder)
        };
        let shown = if m.one_page {
            vec![if m.shows_left { take(&mut m.left) } else { take(&mut m.right) }]
        } else if facing {
            vec![take(&mut m.left), take(&mut m.right)]
        } else {
            vec![take(&mut m.right)]
        };
        let waiting = std::mem::replace(&mut self.pages, shown);
        self.editing = Some(Editing { master: id, pages: waiting });
        true
    }

    /// Back to the pages: the master's sides go back into it. Returns the
    /// master that was being edited.
    pub fn leave_editing(&mut self) -> Option<Id> {
        let e = self.editing.take()?;
        let sides = std::mem::replace(&mut self.pages, e.pages);
        if let Some(m) = self.masters.iter_mut().find(|m| m.id == e.master) {
            for side in sides {
                if side.id == m.left.id {
                    m.left = side;
                } else if side.id == m.right.id {
                    m.right = side;
                }
            }
        }
        Some(e.master)
    }

    /// Master sides read from a Step 21a file (objects only) get their own
    /// page ID and the document page size.
    pub fn fix_master_sides(&mut self) {
        let size = self.page_size;
        for i in 0..self.masters.len() {
            for left in [true, false] {
                let needs = { let m = &self.masters[i]; if left { m.left.id.0 == 0 } else { m.right.id.0 == 0 } };
                if needs {
                    let id = self.new_id();
                    let m = &mut self.masters[i];
                    let side = if left { &mut m.left } else { &mut m.right };
                    side.id = id;
                    side.width = size.width;
                    side.height = size.height;
                }
            }
        }
    }

    /// Check the IDs: none is 0, none appears twice, and all are below `next_id`
    /// (otherwise a new object could get an ID that is already taken).
    pub fn check_ids(&self) -> Result<(), String> {
        let mut seen = HashSet::new();
        let mut problem = None;
        let mut check = |id: Id| {
            if problem.is_some() {
                return;
            }
            if id.0 == 0 {
                problem = Some("an object has ID 0".to_string());
            } else if id.0 >= self.next_id {
                problem = Some(format!(
                    "ID {} is not below next_id {}",
                    id.0, self.next_id
                ));
            } else if !seen.insert(id) {
                problem = Some(format!("ID {} is used twice", id.0));
            }
        };
        for m in &self.masters {
            check(m.id);
        }
        for page in self.all_pages().chain(self.waiting.iter().flat_map(|i| &i.pages)) {
            check(page.id);
            for_each_object(&page.objects, &mut |o| check(o.id));
        }
        // (The first item has no ID of its own; an item's own version of a
        // master keeps the shared one's IDs.)
        for (info, ..) in self.items().filter(|(i, ..)| i.id.0 != 0) {
            check(info.id);
        }
        match problem {
            Some(p) => Err(p),
            None => Ok(()),
        }
    }

    /// A small example: one A4 page with a blue rectangle, a group (an orange
    /// ellipse and a green triangle with a dark outline) and a dark line.
    pub fn sample() -> Self {
        let blue = Color { r: 40, g: 90, b: 200 };
        let orange = Color { r: 240, g: 140, b: 30 };
        let green = Color { r: 60, g: 170, b: 90 };
        let dark = Color { r: 30, g: 30, b: 30 };
        let outline = Stroke {
            color: dark,
            width: Length::from_mm(0.35),
            join: Join::Sharp, ..Default::default()
        };

        let mut doc = Document::new();
        let page_id = doc.add_page(Length::from_mm(210.0), Length::from_mm(297.0)).id;
        let rect = Object::new(
            doc.new_id(),
            ObjectKind::Rect(BoxShape { turn: Default::default(),
                x: Length::from_mm(20.0),
                y: Length::from_mm(217.0),
                width: Length::from_mm(100.0),
                height: Length::from_mm(50.0),
                corner: crate::model::Corner::default(),
                style: Style::fill(blue),
            }),
        );
        let ellipse = Object::new(
            doc.new_id(),
            ObjectKind::Ellipse(BoxShape { turn: Default::default(),
                x: Length::from_mm(30.0),
                y: Length::from_mm(30.0),
                width: Length::from_mm(80.0),
                height: Length::from_mm(50.0),
                corner: crate::model::Corner::default(),
                style: Style::fill(orange),
            }),
        );
        let triangle = Object::new(
            doc.new_id(),
            ObjectKind::Path(PathShape { turn: Default::default(),
                segments: vec![
                    Segment::Move { to: Point::mm(130.0, 80.0) },
                    Segment::Line { to: Point::mm(160.0, 30.0) },
                    Segment::Line { to: Point::mm(190.0, 80.0) },
                    Segment::Close,
                ],
                style: Style {
                    fill: Some(green),
                    stroke: Some(outline),
                    image: None,
                },
            }),
        );
        let mut group = Object::new(
            doc.new_id(),
            ObjectKind::Group(Group {
                children: vec![ellipse, triangle],
                angle: 0,
                flip_x: false,
                flip_y: false,
            }),
        );
        group.name = Some("Shapes".to_string());
        let line = Object::new(
            doc.new_id(),
            ObjectKind::Path(PathShape { turn: Default::default(),
                segments: vec![
                    Segment::Move { to: Point::mm(20.0, 120.0) },
                    Segment::Curve {
                        c1: Point::mm(70.0, 90.0),
                        c2: Point::mm(140.0, 150.0),
                        to: Point::mm(190.0, 120.0),
                    },
                ],
                style: Style {
                    fill: None,
                    stroke: Some(outline),
                    image: None,
                },
            }),
        );
        let page_index = doc.page_index(page_id).expect("page exists");
        doc.pages[page_index].objects = vec![rect, group, line];
        doc
    }

    /// A test document with `count` A4 pages (at least 1). On each page the blue
    /// rectangle sits lower than on the page before, so the pages can be told apart.
    pub fn sample_pages(count: usize) -> Self {
        let mut doc = Document::new();
        for k in 0..count.max(1) {
            let rect = Object::new(
                doc.new_id(),
                ObjectKind::Rect(BoxShape { turn: Default::default(),
                    x: Length::from_mm(20.0),
                    y: Length::from_mm(20.0 + (k as f64 * 30.0) % 220.0),
                    width: Length::from_mm(100.0),
                    height: Length::from_mm(50.0),
                    corner: crate::model::Corner::default(),
                    style: Style::fill(Color { r: 40, g: 90, b: 200 }),
                }),
            );
            doc.add_page(Length::from_mm(210.0), Length::from_mm(297.0))
                .objects
                .push(rect);
        }
        doc
    }
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count_all(doc: &Document) -> usize {
        let mut n = 0;
        for page in &doc.pages {
            for_each_object(&page.objects, &mut |_| n += 1);
        }
        n
    }

    #[test]
    fn sample_has_one_page_and_a_tree() {
        let doc = Document::sample();
        assert_eq!(doc.pages.len(), 1);
        assert_eq!(doc.pages[0].objects.len(), 3);
        assert_eq!(count_all(&doc), 5);
        assert_eq!(doc.format_version, FORMAT_VERSION);
    }

    #[test]
    fn json_round_trip_is_identical() {
        let doc = Document::sample();
        let json = serde_json::to_string_pretty(&doc).unwrap();
        let back: Document = serde_json::from_str(&json).unwrap();
        assert_eq!(doc, back);
    }

    #[test]
    fn turned_and_mirrored_shapes_survive_saving() {
        let mut doc = Document::sample();
        if let ObjectKind::Rect(b) = &mut doc.pages[0].objects[0].kind {
            b.turn = crate::turn::Turn { angle: -12_345, flip_x: true, flip_y: false };
        }
        let json = serde_json::to_string(&doc).unwrap();
        assert!(json.contains("\"turn\":{\"angle\":-12345,\"flip_x\":true}"), "got: {json}");
        let back: Document = serde_json::from_str(&json).unwrap();
        assert_eq!(doc, back);
    }

    #[test]
    fn corners_that_remember_a_size_survive_saving() {
        // Round, then Sharp again keeps the size; a round corner of size 0.
        for corner in [Corner { kind: Join::Sharp, size: Length::from_mm(5.0) }, Corner { kind: Join::Round, size: Length::from_units(0) }] {
            let mut doc = Document::sample();
            let mut found = false;
            for o in &mut doc.pages[0].objects {
                if let ObjectKind::Rect(b) = &mut o.kind {
                    b.corner = corner;
                    found = true;
                }
            }
            assert!(found, "the sample has a rectangle on the page");
            let json = serde_json::to_string(&doc).unwrap();
            let back: Document = serde_json::from_str(&json).unwrap();
            assert_eq!(doc, back, "{corner:?}");
        }
    }

    #[test]
    fn lengths_are_saved_as_plain_whole_numbers() {
        let json = serde_json::to_string(&Document::sample()).unwrap();
        assert!(json.contains("\"width\":75600000"), "got: {json}");
        assert!(json.contains("\"length_unit\":\"1/360000 mm\""), "got: {json}");
    }

    #[test]
    fn objects_are_saved_readably() {
        let json = serde_json::to_string(&Document::sample()).unwrap();
        assert!(json.contains("\"type\":\"Rect\""), "got: {json}");
        assert!(json.contains("\"type\":\"Group\""), "got: {json}");
        assert!(json.contains("\"name\":\"Shapes\""), "got: {json}");
        assert!(json.contains("\"op\":\"Close\""), "got: {json}");
        assert!(json.contains("\"stroke\":null"), "got: {json}");
    }

    #[test]
    fn sample_pages_makes_the_requested_number_of_pages() {
        assert_eq!(Document::sample_pages(3).pages.len(), 3);
        assert_eq!(Document::sample_pages(0).pages.len(), 1);
    }

    #[test]
    fn ids_are_unique_and_the_counter_only_grows() {
        let mut doc = Document::sample_pages(4);
        assert_eq!(doc.check_ids(), Ok(()));
        let before = doc.next_id;
        let a = doc.new_id();
        let b = doc.new_id();
        assert_eq!(a.get(), before);
        assert_eq!(b.get(), before + 1);
        assert_eq!(doc.next_id, before + 2);
    }

    #[test]
    fn deleted_ids_are_not_reused() {
        let mut doc = Document::sample();
        let last = doc.pages[0].objects.pop().unwrap();
        let fresh = doc.new_id();
        assert!(fresh > last.id);
    }

    #[test]
    fn duplicate_ids_are_found() {
        let mut doc = Document::sample();
        let copy = doc.pages[0].objects[0].clone();
        doc.pages[0].objects.push(copy);
        assert!(doc.check_ids().unwrap_err().contains("used twice"));
    }

    #[test]
    fn ids_at_or_above_next_id_are_found() {
        let mut doc = Document::sample();
        doc.next_id -= 1;
        assert!(doc.check_ids().unwrap_err().contains("not below next_id"));
    }

    #[test]
    fn objects_are_found_at_any_depth() {
        let mut doc = Document::sample();
        let group = &doc.pages[0].objects[1];
        let inner_id = group.children()[1].id;
        assert!(matches!(
            doc.find_object(inner_id).unwrap().kind,
            ObjectKind::Path(_)
        ));
        doc.find_object_mut(inner_id).unwrap().name = Some("Triangle".into());
        assert_eq!(
            doc.find_object(inner_id).unwrap().name.as_deref(),
            Some("Triangle")
        );
        assert!(doc.find_object(Id(9999)).is_none());
    }

    #[test]
    fn page_number_follows_position_not_id() {
        let mut doc = Document::sample_pages(3);
        let first = doc.pages[0].id;
        doc.pages.swap(0, 2);
        assert_eq!(doc.page_index(first), Some(2));
    }
}

#[cfg(test)]
mod page_range_tests {
    use super::parse_page_range;

    #[test]
    fn typed_page_lists_are_understood() {
        assert_eq!(parse_page_range("1-3, 5", 6), Some(vec![0, 1, 2, 4]));
        assert_eq!(parse_page_range(" 4 ", 6), Some(vec![3]));
        assert_eq!(parse_page_range("5-", 6), Some(vec![4, 5]));
        assert_eq!(parse_page_range("-2", 6), Some(vec![0, 1]));
        assert_eq!(parse_page_range("3-1", 6), Some(vec![2, 1, 0]));
        assert_eq!(parse_page_range("2, 2, 1-2", 6), Some(vec![1, 0]));
        assert_eq!(parse_page_range("7", 6), None);
        assert_eq!(parse_page_range("0", 6), None);
        assert_eq!(parse_page_range("a", 6), None);
        assert_eq!(parse_page_range("", 3), Some(vec![0, 1, 2]));
        assert_eq!(parse_page_range(" All ", 3), Some(vec![0, 1, 2]));
        assert_eq!(parse_page_range(",", 6), None);
    }
}
