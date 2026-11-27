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

/// May the whole font file be shared (stored in a document, so others get
/// it)? Read from the license text and link inside the font (OpenType name
/// table: license description, license URL) and its embedding rule.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Sharing {
    /// An open license that allows sharing (its short name).
    Open(String),
    /// The license (or the font's embedding rule) does not allow it (why).
    NotAllowed(String),
    /// No license we recognize: treated as not allowed.
    Unknown,
}

impl Sharing {
    pub fn allowed(&self) -> bool {
        matches!(self, Sharing::Open(_))
    }
}

/// Why a font that forbids embedding is not shared.
pub const FORBIDS_EMBEDDING: &str = "the font forbids embedding";

/// Licenses that rule sharing out, looked for first (some name an open
/// license only to restrict it, e.g. "free for personal use").
const NOT_ALLOWED: &[(&str, &str)] = &[
    ("fontshare.com/terms", "ITF Free Font License (Fontshare)"),
    ("free font license", "ITF Free Font License"),
    ("personal use", "personal use only"),
    ("non-commercial", "non-commercial use only"),
    ("noncommercial", "non-commercial use only"),
    ("creativecommons.org/licenses/by-nc", "Creative Commons non-commercial"),
    ("creativecommons.org/licenses/by-nd", "Creative Commons no-derivatives"),
    ("end user license", "commercial license (EULA)"),
    ("eula", "commercial license (EULA)"),
    ("commercial license", "commercial license"),
    ("monotype.com", "commercial license (Monotype)"),
    ("myfonts.com", "commercial license (MyFonts)"),
    ("linotype.com", "commercial license (Linotype)"),
    ("fonts.com", "commercial license"),
    ("typography.com", "commercial license (Hoefler&Co)"),
    ("adobe.com/type/legal", "commercial license (Adobe)"),
    ("microsoft.com/typography/fonts", "commercial license (Microsoft)"),
    ("apple.com", "commercial license (Apple)"),
];

/// Open licenses that allow sharing the font with documents.
const OPEN: &[(&str, &str)] = &[
    ("open font license", "SIL Open Font License"),
    ("scripts.sil.org/ofl", "SIL Open Font License"),
    ("openfontlicense.org", "SIL Open Font License"),
    ("apache license", "Apache License"),
    ("apache.org/licenses", "Apache License"),
    ("mit license", "MIT License"),
    ("opensource.org/licenses/mit", "MIT License"),
    ("ubuntu font licence", "Ubuntu Font Licence"),
    ("font.ubuntu.com/ufl", "Ubuntu Font Licence"),
    ("bitstream vera", "Bitstream Vera License"),
    ("dejavu-fonts.org/wiki/license", "Bitstream Vera License (DejaVu)"),
    ("dejavu.sourceforge.net/wiki/index.php/license", "Bitstream Vera License (DejaVu)"),
    ("liberation fonts license", "Liberation Fonts License"),
    ("liberationfontlicense", "Liberation Fonts License"),
    ("gust font license", "GUST Font License"),
    ("gust.org.pl/projects/e-foundry/licenses", "GUST Font License"),
    ("ipa font license", "IPA Font License"),
    ("arphic public license", "Arphic Public License"),
    ("creativecommons.org/publicdomain", "public domain (CC0)"),
    ("public domain", "public domain"),
    ("creativecommons.org/licenses/by", "Creative Commons Attribution"),
    ("font exception", "GPL with font exception"),
];

/// What a face's license allows (see `Sharing`).
pub fn sharing(data: &[u8], index: u32) -> Sharing {
    let Ok(font) = FontRef::from_index(data, index) else { return Sharing::Unknown };
    let fs_type = font.os2().map(|t| t.fs_type()).unwrap_or(0);
    if Embedding::from_fs_type(fs_type) == Embedding::Restricted {
        return Sharing::NotAllowed(FORBIDS_EMBEDDING.into());
    }
    let text = |id| font.localized_strings(id).english_or_first().map(|s| s.to_string()).unwrap_or_default();
    let license = format!("{} {}", text(StringId::LICENSE_DESCRIPTION), text(StringId::LICENSE_URL));
    classify_license(&license)
}

/// The license text and link, judged: restrictions first, then open licenses.
pub fn classify_license(license: &str) -> Sharing {
    let lower: String = license.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
    if let Some((_, why)) = NOT_ALLOWED.iter().find(|(p, _)| lower.contains(p)) {
        return Sharing::NotAllowed(why.to_string());
    }
    if let Some((_, name)) = OPEN.iter().find(|(p, _)| lower.contains(p)) {
        return Sharing::Open(name.to_string());
    }
    Sharing::Unknown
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

    #[test]
    fn licenses_are_recognized() {
        let open = |t: &str| classify_license(t);
        assert_eq!(open("This Font Software is licensed under the SIL Open Font License, Version 1.1. http://scripts.sil.org/OFL"), Sharing::Open("SIL Open Font License".into()));
        assert_eq!(open("Licensed under the Apache License, Version 2.0 http://www.apache.org/licenses/LICENSE-2.0"), Sharing::Open("Apache License".into()));
        assert!(open("Public Domain").allowed());
        assert!(open("The Ubuntu Font Family are libre fonts http://font.ubuntu.com/ufl/ubuntu-font-licence-1.0.txt").allowed());
        // Fontshare (ITF Free Font License) mentions nothing open but must not be shared.
        assert_eq!(open("This Font Software is protected under domestic and international trademark and copyright law. https://fontshare.com/terms"), Sharing::NotAllowed("ITF Free Font License (Fontshare)".into()));
        assert!(!open("Free for personal use. Licensed under the SIL Open Font License").allowed());
        assert_eq!(open(""), Sharing::Unknown);
        assert_eq!(open("Copyright 2020 Some Foundry. All rights reserved."), Sharing::Unknown);
    }

    #[test]
    fn source_sans_3_may_be_shared() {
        for (_, bytes) in builtin_fonts() {
            assert_eq!(sharing(bytes, 0), Sharing::Open("SIL Open Font License".into()));
        }
    }
}

/// The glyphs an OpenType feature of a face changes one for one (its simple
/// substitutions), e.g. `smcp` (small capitals), `c2sc` (capitals to small
/// capitals), `sups` / `subs` (real superscript / subscript shapes).
pub fn feature_glyphs(data: &[u8], index: u32, tag: &[u8; 4]) -> std::collections::HashSet<u32> {
    use skrifa::raw::tables::gsub::{SingleSubst, SubstitutionSubtables};
    let mut out = std::collections::HashSet::new();
    let Ok(font) = FontRef::from_index(data, index) else { return out };
    let Ok(gsub) = font.gsub() else { return out };
    let (Ok(features), Ok(lookups)) = (gsub.feature_list(), gsub.lookup_list()) else { return out };
    let tag = Tag::new(tag);
    for record in features.feature_records().iter().filter(|r| r.feature_tag() == tag) {
        let Ok(feature) = record.feature(features.offset_data()) else { continue };
        for i in feature.lookup_list_indices() {
            let Ok(lookup) = lookups.lookups().get(i.get() as usize) else { continue };
            let Ok(SubstitutionSubtables::Single(subtables)) = lookup.subtables() else { continue };
            for sub in subtables.iter().flatten() {
                let coverage = match &sub {
                    SingleSubst::Format1(t) => t.coverage(),
                    SingleSubst::Format2(t) => t.coverage(),
                    _ => continue,
                };
                if let Ok(c) = coverage {
                    out.extend(c.iter().map(|g| g.to_u32()));
                }
            }
        }
    }
    out
}

/// The glyph a face uses for a character (0 when it has none).
pub fn glyph_for(data: &[u8], index: u32, c: char) -> u32 {
    FontRef::from_index(data, index).ok().and_then(|f| f.charmap().map(c)).map_or(0, |g| g.to_u32())
}

/// The OpenType features a face has (substitutions and positioning), as
/// 4-letter tags in order, each with the font's own name for it when it
/// gives one (stylistic sets and character variants, e.g. "Single-storey a").
pub fn feature_list(data: &[u8], index: u32) -> Vec<(String, Option<String>)> {
    use skrifa::raw::tables::layout::{FeatureList, FeatureParams};
    let mut out: Vec<(String, Option<String>)> = Vec::new();
    let Ok(font) = FontRef::from_index(data, index) else { return out };
    let name_of = |id: skrifa::raw::types::NameId| -> Option<String> {
        let s = font.localized_strings(StringId::new(id.to_u16())).english_or_first()?.to_string();
        (!s.trim().is_empty()).then_some(s)
    };
    let mut add = |list: FeatureList<'_>| {
        for record in list.feature_records() {
            let tag = record.feature_tag().to_string();
            let name = record.feature(list.offset_data()).ok().and_then(|f| match f.feature_params()?.ok()? {
                FeatureParams::StylisticSet(p) => name_of(p.ui_name_id()),
                FeatureParams::CharacterVariant(p) => name_of(p.feat_ui_label_name_id()),
                FeatureParams::Size(_) => None,
            });
            match out.iter_mut().find(|(t, _)| *t == tag) {
                Some(found) => {
                    if found.1.is_none() {
                        found.1 = name;
                    }
                }
                None => out.push((tag, name)),
            }
        }
    };
    if let Some(list) = font.gsub().ok().and_then(|g| g.feature_list().ok()) {
        add(list);
    }
    if let Some(list) = font.gpos().ok().and_then(|g| g.feature_list().ok()) {
        add(list);
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}
