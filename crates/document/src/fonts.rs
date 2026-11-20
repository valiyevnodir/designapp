//! Font files: what a font is (family, style, weight, italic, variable or
//! not) and what its license allows (embedding), read with skrifa (pure
//! Rust). Fonts used in a document are stored inside it (see `Document::fonts`).

use skrifa::raw::{FileRef, TableProvider};
use skrifa::string::StringId;
use skrifa::{FontRef, MetadataProvider, Tag};
use std::sync::Arc;

/// The bytes of a font file, shared (fonts can be large; copies are cheap).
pub type FontBytes = Arc<Vec<u8>>;

/// What a font file's license says about embedding it in documents (the
/// OpenType OS/2 `fsType` field).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Embedding {
    /// May be embedded, also for editing and installing.
    Installable,
    /// May be embedded for editing.
    Editable,
    /// May be embedded only for viewing and printing.
    PreviewAndPrint,
    /// Must not be embedded at all.
    Restricted,
}

impl Embedding {
    fn from_fs_type(fs_type: u16) -> Embedding {
        // Bits 0-3 say the level; if several are set the most permissive
        // counts (the OpenType rule).
        let level = fs_type & 0x000F;
        if level == 0 {
            Embedding::Installable
        } else if level & 0x0008 != 0 {
            Embedding::Editable
        } else if level & 0x0004 != 0 {
            Embedding::PreviewAndPrint
        } else {
            Embedding::Restricted
        }
    }
}

/// What one font face is (one font in a file; collections hold several).
#[derive(Debug, Clone, PartialEq)]
pub struct FaceInfo {
    /// The family the user picks, for example "Source Sans 3".
    pub family: String,
    /// The style within the family, for example "Bold Italic".
    pub style: String,
    /// PostScript name (unique per face), if the font has one.
    pub postscript_name: Option<String>,
    /// Weight: (lightest, heaviest); equal for a fixed font (400 regular, 700 bold).
    pub weight: (f32, f32),
    pub italic: bool,
    /// Variable font (weight or other axes adjustable).
    pub variable: bool,
    pub embedding: Embedding,
    /// Embedding rule also forbids subsetting (only the whole font may be embedded).
    pub no_subsetting: bool,
    pub glyph_count: u16,
}

/// How many faces a font file holds (1, or more for a collection: .ttc/.otc),
/// or None if it is not a font file.
pub fn face_count(data: &[u8]) -> Option<u32> {
    match FileRef::new(data).ok()? {
        FileRef::Font(_) => Some(1),
        FileRef::Collection(c) => Some(c.len()),
    }
}

/// Read what a face is (`index`: its place in a collection, 0 otherwise).
pub fn face_info(data: &[u8], index: u32) -> Option<FaceInfo> {
    let font = FontRef::from_index(data, index).ok()?;
    let name = |ids: &[StringId]| {
        ids.iter().find_map(|id| {
            let s: String = font.localized_strings(*id).english_or_first()?.chars().collect();
            (!s.trim().is_empty()).then(|| s.trim().to_string())
        })
    };
    // The "typographic" names group all weights under one family; older
    // fonts have only the basic ones.
    let family = name(&[StringId::TYPOGRAPHIC_FAMILY_NAME, StringId::FAMILY_NAME])?;
    let style = name(&[StringId::TYPOGRAPHIC_SUBFAMILY_NAME, StringId::SUBFAMILY_NAME]).unwrap_or_else(|| "Regular".into());
    let postscript_name = name(&[StringId::POSTSCRIPT_NAME]);
    let attributes = font.attributes();
    let fixed = attributes.weight.value();
    let wght = font.axes().iter().find(|a| a.tag() == Tag::new(b"wght"));
    let weight = wght.map_or((fixed, fixed), |a| (a.min_value(), a.max_value()));
    let fs_type = font.os2().map(|t| t.fs_type()).unwrap_or(0);
    Some(FaceInfo {
        family,
        style,
        postscript_name,
        weight,
        italic: attributes.style != skrifa::attribute::Style::Normal,
        variable: !font.axes().is_empty(),
        embedding: Embedding::from_fs_type(fs_type),
        no_subsetting: fs_type & 0x0100 != 0,
        glyph_count: font.maxp().map(|m| m.num_glyphs()).unwrap_or(0),
    })
}

/// A short, stable name for a font file's exact bytes (FNV-1a 64 and the
/// length), used to store it in a document once and find it again.
pub fn font_key(data: &[u8]) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for &b in data {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}-{}", data.len())
}

/// The family name the built-in font is shown under.
pub const BUILTIN_FAMILY: &str = "Source Sans 3";

/// The fonts built into the app: Source Sans 3 (variable, upright and
/// italic; SIL Open Font License 1.1, see assets/fonts/SourceSans3). Their
/// files call the family "SourceSans3VF"; it is shown as `BUILTIN_FAMILY`.
pub fn builtin_fonts() -> [(&'static str, &'static [u8]); 2] {
    [
        ("SourceSans3VF-Upright.ttf", include_bytes!("../../../assets/fonts/SourceSans3/SourceSans3VF-Upright.ttf")),
        ("SourceSans3VF-Italic.ttf", include_bytes!("../../../assets/fonts/SourceSans3/SourceSans3VF-Italic.ttf")),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_sans_3_is_read_correctly() {
        let [(_, upright), (_, italic)] = builtin_fonts();
        assert_eq!(face_count(upright), Some(1));
        let u = face_info(upright, 0).unwrap();
        // The variable files name their family "SourceSans3VF" (no nicer
        // name inside); the font list shows it as "Source Sans 3".
        assert_eq!(u.family, "SourceSans3VF");
        assert!(u.variable && !u.italic);
        assert_eq!(u.weight, (200.0, 900.0));
        assert_eq!(u.embedding, Embedding::Installable);
        assert!(u.glyph_count > 1000);
        let i = face_info(italic, 0).unwrap();
        assert!(i.italic, "{:?}", i.style);
        assert_ne!(font_key(upright), font_key(italic));
        assert!(face_count(b"not a font").is_none());
    }

    #[test]
    fn embedding_levels_follow_opentype() {
        assert_eq!(Embedding::from_fs_type(0), Embedding::Installable);
        assert_eq!(Embedding::from_fs_type(0x0002), Embedding::Restricted);
        assert_eq!(Embedding::from_fs_type(0x0004), Embedding::PreviewAndPrint);
        assert_eq!(Embedding::from_fs_type(0x0008), Embedding::Editable);
        assert_eq!(Embedding::from_fs_type(0x000C), Embedding::Editable, "the most permissive counts");
    }
}
