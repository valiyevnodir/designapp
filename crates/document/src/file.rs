//! Opening and saving documents on disk.
//! Saving is safe: write a temporary file next to the target, flush it to disk,
//! rename it over the target, then flush the folder. The old file is never
//! half-overwritten.

use crate::load::{from_pdf_bytes, from_pdf_bytes_checked, LoadError, Loaded};
use crate::model::Document;
use crate::pdf::to_pdf_bytes;
use std::ffi::OsString;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub enum SaveError {
    /// The path has no file name (for example, it is a folder).
    BadPath,
    /// The PDF could not be built.
    Build(String),
    /// The disk refused (no permission, folder missing, disk full, ...).
    Io(io::Error),
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SaveError::BadPath => write!(f, "Could not save: the path has no file name."),
            SaveError::Build(e) => write!(f, "Could not build the PDF ({e})."),
            SaveError::Io(e) => write!(f, "Could not save the file ({e}). Your previous file, if any, is unchanged."),
        }
    }
}

impl std::error::Error for SaveError {}

#[derive(Debug)]
pub enum OpenError {
    /// The file could not be read from disk.
    Io(io::Error),
    /// The file was read but could not be loaded as an app document.
    Load(LoadError),
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OpenError::Io(e) => write!(f, "Could not read the file ({e})."),
            OpenError::Load(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for OpenError {}

/// The hidden temporary file used while saving: ".name.ext.tmp" in the same folder.
/// (Same folder matters: a rename within one disk is all-or-nothing.)
fn temp_path_for(path: &Path) -> Result<PathBuf, SaveError> {
    let name = path.file_name().ok_or(SaveError::BadPath)?;
    let mut tmp_name = OsString::from(".");
    tmp_name.push(name);
    tmp_name.push(".tmp");
    Ok(path.with_file_name(tmp_name))
}

fn write_and_flush(file: &mut File, bytes: &[u8]) -> io::Result<()> {
    file.write_all(bytes)?;
    file.sync_all()
}

/// Save a document to `path` as a PDF with the editable data embedded.
pub fn save_to_path(doc: &Document, path: &Path) -> Result<(), SaveError> {
    let bytes = to_pdf_bytes(doc).map_err(|e| SaveError::Build(e.to_string()))?;
    let tmp = temp_path_for(path)?;

    let mut file = File::create(&tmp).map_err(SaveError::Io)?;
    let written = write_and_flush(&mut file, &bytes);
    drop(file);
    if let Err(e) = written {
        let _ = fs::remove_file(&tmp);
        return Err(SaveError::Io(e));
    }

    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(SaveError::Io(e));
    }
    // The rename is recorded in the folder; force the folder to disk too, so a
    // power cut right after saving cannot bring back the old file.
    let folder = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    File::open(folder)
        .and_then(|dir| dir.sync_all())
        .map_err(SaveError::Io)
}

/// Open a PDF made by this app.
pub fn open_from_path(path: &Path) -> Result<Document, OpenError> {
    let bytes = fs::read(path).map_err(OpenError::Io)?;
    from_pdf_bytes(&bytes).map_err(OpenError::Load)
}

/// Open a PDF made by this app, and also report whether another program changed
/// its pages after DesignApp saved it.
pub fn open_checked_from_path(path: &Path) -> Result<Loaded, OpenError> {
    let bytes = fs::read(path).map_err(OpenError::Io)?;
    from_pdf_bytes_checked(&bytes).map_err(OpenError::Load)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::Length;

    /// A fresh empty folder for one test.
    fn fresh_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("designapp-test-{}-{}", std::process::id(), name));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn save_then_open_gives_same_document() {
        let dir = fresh_dir("roundtrip");
        let path = dir.join("out.pdf");
        let doc = Document::sample();
        save_to_path(&doc, &path).unwrap();
        assert_eq!(open_from_path(&path).unwrap(), doc);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn saving_again_replaces_file_and_leaves_no_temp_file() {
        let dir = fresh_dir("replace");
        let path = dir.join("out.pdf");
        save_to_path(&Document::sample(), &path).unwrap();

        let mut changed = Document::sample();
        changed.add_page(Length::from_mm(100.0), Length::from_mm(100.0));
        save_to_path(&changed, &path).unwrap();

        assert_eq!(open_from_path(&path).unwrap(), changed);
        assert!(!temp_path_for(&path).unwrap().exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn failed_save_leaves_original_untouched() {
        let dir = fresh_dir("failed");
        let path = dir.join("out.pdf");
        let original = Document::sample();
        save_to_path(&original, &path).unwrap();

        // Block the temporary file's name with a folder, so the save must fail.
        fs::create_dir(temp_path_for(&path).unwrap()).unwrap();
        let mut changed = Document::sample();
        changed.pages.clear();
        assert!(save_to_path(&changed, &path).is_err());

        assert_eq!(open_from_path(&path).unwrap(), original);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn saving_into_missing_folder_fails_cleanly() {
        let dir = fresh_dir("missing");
        let path = dir.join("no-such-folder").join("out.pdf");
        assert!(matches!(
            save_to_path(&Document::sample(), &path),
            Err(SaveError::Io(_))
        ));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn opening_missing_file_is_an_error() {
        let dir = fresh_dir("openmissing");
        let path = dir.join("nothing.pdf");
        assert!(matches!(open_from_path(&path), Err(OpenError::Io(_))));
        fs::remove_dir_all(&dir).unwrap();
    }
}
