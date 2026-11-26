//! Fonts for the text panel (Step 12e): the families to choose from, each
//! family's styles and weights, adding a chosen font's files to the document
//! (the files that belong together: a variable font with its italic file, a
//! static weight with its italic), finding fonts again when a document is
//! opened on a computer that has them, and the warnings to show.

use crate::font_library::{FaceSource, FontLibrary, LibraryFace};
use document::fonts::{self, Sharing};
use document::model::Document;
use document::text::{self, BUILTIN_FILE_FAMILY};

/// How the built-in font is listed (an installed Source Sans 3 may be in the
/// list too, under its own name).
pub const BUILTIN_LABEL: &str = "Source Sans 3 (built in)";

/// One family in the font list: what is shown, and the family name the text
/// stores (the name inside the font files).
#[derive(Debug, Clone, PartialEq)]
pub struct FamilyChoice {
    pub label: String,
    pub family: String,
}

/// One choice in the Style list.
#[derive(Debug, Clone, PartialEq)]
pub struct StyleChoice {
    pub label: String,
    pub weight: u16,
    pub italic: bool,
}

fn is_builtin(face: &LibraryFace) -> bool {
    matches!(face.source, FaceSource::Builtin(..))
}

/// The family name the text stores for a face.
fn stored_family(face: &LibraryFace) -> String {
    if is_builtin(face) { BUILTIN_FILE_FAMILY.to_string() } else { face.family.clone() }
}

/// All families, sorted by name (the built-in one under its own label).
pub fn families(library: &FontLibrary) -> Vec<FamilyChoice> {
    let mut out: Vec<FamilyChoice> = Vec::new();
    for face in &library.faces {
        let choice = FamilyChoice {
            label: if is_builtin(face) { BUILTIN_LABEL.to_string() } else { face.family.clone() },
            family: stored_family(face),
        };
        if !out.contains(&choice) {
            out.push(choice);
        }
    }
    out.sort_by_key(|c| c.label.to_lowercase());
    out
}

/// The faces of a family (by the name the text stores).
fn faces<'a>(library: &'a FontLibrary, family: &'a str) -> impl Iterator<Item = &'a LibraryFace> {
    library.faces.iter().filter(move |f| stored_family(f) == family)
}

fn face_bytes(face: &LibraryFace) -> Option<Vec<u8>> {
    FontLibrary::file_of(face).map(|(_, b)| b)
}

/// A family's styles: each static face, and each named setting of a variable
/// face (Thin ... Black, their italics). Sorted by weight, upright first.
pub fn styles(library: &FontLibrary, family: &str) -> Vec<StyleChoice> {
    use skrifa::MetadataProvider;
    let mut out: Vec<StyleChoice> = Vec::new();
    for face in faces(library, family) {
        let index = match face.source {
            FaceSource::File { index, .. } => index,
            FaceSource::Builtin(..) => 0,
        };
        let mut named = Vec::new();
        if face.info.variable {
            if let Some(bytes) = face_bytes(face) {
                if let Ok(font) = skrifa::FontRef::from_index(&bytes, index) {
                    let wght = font.axes().iter().position(|a| a.tag() == skrifa::Tag::new(b"wght"));
                    for instance in font.named_instances().iter() {
                        let label = font
                            .localized_strings(instance.subfamily_name_id())
                            .english_or_first()
                            .map(|s| s.to_string())
                            .unwrap_or_default();
                        let weight = wght
                            .and_then(|i| instance.user_coords().nth(i))
                            .unwrap_or(400.0);
                        if !label.is_empty() {
                            named.push(StyleChoice { label, weight: weight.round() as u16, italic: face.info.italic });
                        }
                    }
                }
            }
        }
        if named.is_empty() {
            named.push(StyleChoice {
                label: face.info.style.clone(),
                weight: face.info.weight.0.round() as u16,
                italic: face.info.italic,
            });
        }
        for s in named {
            if !out.iter().any(|o| o.weight == s.weight && o.italic == s.italic) {
                out.push(s);
            }
        }
    }
    out.sort_by_key(|s| (s.italic, s.weight));
    out
}

/// The weights a variable family can take (lightest, heaviest), or None for
/// a family of fixed weights.
pub fn weight_range(library: &FontLibrary, family: &str) -> Option<(f32, f32)> {
    faces(library, family)
        .filter(|f| f.info.variable && f.info.weight.0 < f.info.weight.1)
        .map(|f| f.info.weight)
        .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
}

/// A variable family's axes other than the weight (which has its own
/// slider): (4-letter tag, lightest, default, heaviest), each once, in the
/// order the font lists them. Empty for fixed fonts.
pub fn axes(library: &FontLibrary, family: &str) -> Vec<(String, f32, f32, f32)> {
    use skrifa::MetadataProvider;
    let mut out: Vec<(String, f32, f32, f32)> = Vec::new();
    for face in faces(library, family).filter(|f| f.info.variable) {
        let Some(bytes) = face_bytes(face) else { continue };
        let index = match &face.source {
            crate::font_library::FaceSource::File { index, .. } => *index,
            crate::font_library::FaceSource::Builtin(..) => 0,
        };
        let Ok(font) = skrifa::FontRef::from_index(&bytes, index) else { continue };
        for axis in font.axes().iter() {
            let tag = axis.tag().to_string();
            if tag == "wght" {
                continue;
            }
            match out.iter_mut().find(|a| a.0 == tag) {
                Some(a) => {
                    a.1 = a.1.min(axis.min_value());
                    a.3 = a.3.max(axis.max_value());
                }
                None => out.push((tag, axis.min_value(), axis.default_value(), axis.max_value())),
            }
        }
    }
    out
}

/// The faces that belong in the document for text in `family` at this
/// weight and slant: a variable font with all its files (upright and
/// italic); a static family's face nearest the weight, and the same weight's
/// other slant (its italic, or its upright).
fn needed_faces<'a>(library: &'a FontLibrary, family: &'a str, weight: u16, _italic: bool) -> Vec<&'a LibraryFace> {
    let all: Vec<&LibraryFace> = faces(library, family).collect();
    if all.iter().any(|f| f.info.variable) {
        return all.into_iter().filter(|f| f.info.variable).collect();
    }
    let distance = |f: &&&LibraryFace| (f.info.weight.0 - weight as f32).abs() as i64;
    let Some(nearest) = all.iter().min_by_key(distance).map(|f| f.info.weight.0) else { return Vec::new() };
    all.into_iter().filter(|f| f.info.weight.0 == nearest).collect()
}

/// Add the font files text in `family` at this weight and slant needs to
/// the document (the built-in font needs nothing). Returns false if the
/// family is not on this computer.
pub fn add_to_document(doc: &mut Document, library: &FontLibrary, family: &str, weight: u16, italic: bool) -> bool {
    if family == BUILTIN_FILE_FAMILY {
        return true;
    }
    let needed = needed_faces(library, family, weight, italic);
    if needed.is_empty() {
        return false;
    }
    for face in needed {
        if let Some((name, bytes)) = FontLibrary::file_of(face) {
            doc.add_font(&name, bytes);
        }
    }
    true
}

/// After opening a document: fonts its text uses that are neither stored in
/// it nor built in, but installed here, are added (so they show again).
/// Returns the families still missing.
pub fn find_missing(doc: &mut Document, library: &FontLibrary) -> Vec<String> {
    let mut still_missing = Vec::new();
    for family in text::missing_families(doc) {
        // Every weight and slant the text uses in this family.
        let mut uses: Vec<(u16, bool)> = Vec::new();
        for page in &doc.pages {
            document::model::for_each_object(&page.objects, &mut |o| {
                if let document::model::ObjectKind::Text(t) = &o.kind {
                    for run in t.story.runs.iter().filter(|r| r.style.family == family) {
                        if !uses.contains(&(run.style.weight, run.style.italic)) {
                            uses.push((run.style.weight, run.style.italic));
                        }
                    }
                }
            });
        }
        let mut found = false;
        for (weight, italic) in uses {
            found |= add_to_document(doc, library, &family, weight, italic);
        }
        if !found {
            still_missing.push(family);
        }
    }
    still_missing
}

/// What the panel says about a family's font files, if anything.
#[derive(Debug, Clone, PartialEq)]
pub enum FontNote {
    /// Not on this computer and not in the document: shown in Source Sans 3.
    Missing,
    /// The font forbids embedding: its letters are printed as shapes.
    PrintedAsShapes,
    /// The license does not allow sharing the whole font (or is unknown):
    /// only the letters used go into the pages. `stored_anyway`: the user's
    /// switch "Store the whole font anyway".
    NotShared { license: String, stored_anyway: bool },
}

/// The note for text in `family` (None when all is well).
pub fn note(doc: &Document, family: &str) -> Option<FontNote> {
    if text::missing_families(doc).iter().any(|f| f == family) {
        return Some(FontNote::Missing);
    }
    let records: Vec<_> = doc.fonts.iter().filter(|f| f.family == family).collect();
    if records.iter().any(|f| matches!(&f.sharing, Sharing::NotAllowed(w) if w == fonts::FORBIDS_EMBEDDING)) {
        return Some(FontNote::PrintedAsShapes);
    }
    let not_shared = records.iter().find(|f| !f.sharing.allowed())?;
    let license = match &not_shared.sharing {
        Sharing::NotAllowed(why) => why.clone(),
        _ => "not recognized".to_string(),
    };
    Some(FontNote::NotShared { license, stored_anyway: records.iter().all(|f| f.store_whole) })
}

/// The user's "Store the whole font anyway" switch for a family.
pub fn set_store_whole(doc: &mut Document, family: &str, on: bool) {
    for f in doc.fonts.iter_mut().filter(|f| f.family == family) {
        f.store_whole = on;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn builtin_only() -> FontLibrary {
        FontLibrary::scan(&[])
    }

    #[test]
    fn the_built_in_family_has_its_named_weights() {
        let lib = builtin_only();
        let list = families(&lib);
        assert_eq!(list, vec![FamilyChoice { label: BUILTIN_LABEL.into(), family: BUILTIN_FILE_FAMILY.into() }]);
        let s = styles(&lib, BUILTIN_FILE_FAMILY);
        assert!(s.iter().any(|c| c.label == "Bold" && c.weight == 700 && !c.italic), "{s:?}");
        assert!(s.iter().any(|c| c.italic));
        assert_eq!(weight_range(&lib, BUILTIN_FILE_FAMILY), Some((200.0, 900.0)));
    }

    #[test]
    fn notes_about_fonts() {
        let mut doc = Document::new();
        assert_eq!(note(&doc, "Nothing Here"), None, "a family the text does not use");
        // A font whose license is not recognized.
        let [(name, bytes), _] = document::fonts::builtin_fonts();
        doc.add_font(name, bytes.to_vec());
        doc.fonts[0].sharing = Sharing::Unknown;
        let family = doc.fonts[0].family.clone();
        assert_eq!(note(&doc, &family), Some(FontNote::NotShared { license: "not recognized".into(), stored_anyway: false }));
        set_store_whole(&mut doc, &family, true);
        assert!(doc.fonts[0].stored());
    }
}
