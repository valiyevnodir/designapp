//! The fonts the user can choose from: the built-in Source Sans 3 and the
//! fonts installed on the computer, found by looking through the usual font
//! folders ourselves (pure Rust; no fontconfig). On the web there are no
//! installed fonts: only the built-in ones and the document's own.

use document::fonts::{self, FaceInfo};
use std::path::{Path, PathBuf};

/// Where a face comes from.
#[derive(Debug, Clone, PartialEq)]
pub enum FaceSource {
    /// Built into the app (its file name and bytes).
    Builtin(&'static str, &'static [u8]),
    /// A font file on the computer (and its place in a collection).
    File { path: PathBuf, index: u32 },
}

/// One font face the user can pick.
#[derive(Debug, Clone, PartialEq)]
pub struct LibraryFace {
    /// The family as shown (the built-in font is shown as "Source Sans 3").
    pub family: String,
    pub info: FaceInfo,
    pub source: FaceSource,
}

/// All fonts the user can pick from.
#[derive(Debug, Clone, Default)]
pub struct FontLibrary {
    pub faces: Vec<LibraryFace>,
}

/// Font files bigger than this are skipped while looking (no real font is).
const MAX_FONT_FILE: u64 = 200 * 1024 * 1024;

impl FontLibrary {
    /// The built-in fonts and every font found in `dirs` (and below them).
    pub fn scan(dirs: &[PathBuf]) -> FontLibrary {
        let mut faces = Vec::new();
        for (name, bytes) in fonts::builtin_fonts() {
            if let Some(info) = fonts::face_info(bytes, 0) {
                faces.push(LibraryFace {
                    family: fonts::BUILTIN_FAMILY.to_string(),
                    info,
                    source: FaceSource::Builtin(name, bytes),
                });
            }
        }
        let mut files = Vec::new();
        for dir in dirs {
            collect_font_files(dir, &mut files, 0);
        }
        files.sort();
        files.dedup();
        for path in files {
            let Ok(data) = std::fs::read(&path) else { continue };
            let count = fonts::face_count(&data).unwrap_or(0);
            for index in 0..count {
                if let Some(info) = fonts::face_info(&data, index) {
                    faces.push(LibraryFace {
                        family: info.family.clone(),
                        info,
                        source: FaceSource::File { path: path.clone(), index },
                    });
                }
            }
        }
        FontLibrary { faces }
    }

    /// The family names, sorted (case ignored), each once.
    pub fn families(&self) -> Vec<String> {
        let mut names: Vec<String> = self.faces.iter().map(|f| f.family.clone()).collect();
        names.sort_by_key(|n| n.to_lowercase());
        names.dedup();
        names
    }

    /// The faces of one family.
    pub fn faces_of<'a>(&'a self, family: &'a str) -> impl Iterator<Item = &'a LibraryFace> {
        self.faces.iter().filter(move |f| f.family == family)
    }

    /// A face's whole font file: its name and bytes (to store in a document).
    pub fn file_of(face: &LibraryFace) -> Option<(String, Vec<u8>)> {
        match &face.source {
            FaceSource::Builtin(name, bytes) => Some((name.to_string(), bytes.to_vec())),
            FaceSource::File { path, .. } => {
                let name = path.file_name()?.to_string_lossy().into_owned();
                Some((name, std::fs::read(path).ok()?))
            }
        }
    }
}

/// The usual font folders of this kind of computer.
pub fn system_font_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut dirs = Vec::new();
    if cfg!(target_os = "macos") {
        dirs.extend(["/System/Library/Fonts", "/Library/Fonts"].map(PathBuf::from));
        dirs.extend(home.map(|h| h.join("Library/Fonts")));
    } else if cfg!(target_os = "windows") {
        if let Some(windir) = std::env::var_os("WINDIR") {
            dirs.push(PathBuf::from(windir).join("Fonts"));
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            dirs.push(PathBuf::from(local).join("Microsoft/Windows/Fonts"));
        }
    } else {
        // Linux, FreeBSD and similar (the XDG folders, as fontconfig uses).
        dirs.extend(["/usr/share/fonts", "/usr/local/share/fonts"].map(PathBuf::from));
        let data_home = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| home.as_ref().map(|h| h.join(".local/share")));
        dirs.extend(data_home.map(|d| d.join("fonts")));
        dirs.extend(home.map(|h| h.join(".fonts")));
    }
    dirs
}

/// Font files in `dir` and below it (.ttf, .otf, .ttc, .otc), not following
/// too deep (a link loop must not run forever).
fn collect_font_files(dir: &Path, out: &mut Vec<PathBuf>, depth: u32) {
    if depth > 12 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else { continue };
        if meta.is_dir() {
            collect_font_files(&path, out, depth + 1);
        } else if meta.len() <= MAX_FONT_FILE {
            let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase());
            if matches!(ext.as_deref(), Some("ttf" | "otf" | "ttc" | "otc")) {
                out.push(path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_font_is_always_there() {
        let lib = FontLibrary::scan(&[]);
        assert_eq!(lib.families(), vec!["Source Sans 3".to_string()]);
        let faces: Vec<_> = lib.faces_of("Source Sans 3").collect();
        assert_eq!(faces.len(), 2);
        assert!(faces.iter().any(|f| f.info.italic));
        let (name, bytes) = FontLibrary::file_of(faces[0]).unwrap();
        assert!(name.ends_with(".ttf") && bytes.len() > 300_000);
    }

    #[test]
    fn fonts_in_a_folder_are_found() {
        let dir = crate::test_dir::fresh("font-library");
        let [(_, upright), _] = document::fonts::builtin_fonts();
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub/Copy.TTF"), upright).unwrap();
        std::fs::write(dir.join("notes.txt"), b"not a font").unwrap();
        std::fs::write(dir.join("broken.otf"), b"not a font either").unwrap();
        let lib = FontLibrary::scan(&[dir]);
        // The copy shows under its own family name from the file.
        assert!(lib.families().contains(&"SourceSans3VF".to_string()));
        assert_eq!(lib.faces.len(), 3);
    }
}
