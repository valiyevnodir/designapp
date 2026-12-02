//! Opening and saving documents on disk.
//! Saving is safe: write a temporary file next to the target, flush it to disk,
//! rename it over the target, then flush the folder. The old file is never
//! half-overwritten.

use crate::load::{from_pdf_bytes, LoadError, Loaded};
use crate::model::Document;
use crate::pdf::{to_pdf_bytes, to_pdf_with_layout};
use crate::update::FileLayout;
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
    write_whole(&bytes, path)
}

/// Like `save_to_path`, also giving where the file's parts are (for adding
/// later saves to its end).
pub fn save_whole_with_layout(doc: &Document, path: &Path) -> Result<FileLayout, SaveError> {
    let (bytes, layout) = to_pdf_with_layout(doc).map_err(|e| SaveError::Build(e.to_string()))?;
    write_whole(&bytes, path)?;
    Ok(layout)
}

/// Add `bytes` to the end of the file at `path`, which must still be
/// `expected_len` bytes long (else nothing is written), and force them to
/// disk. The bytes already there are never touched.
pub fn append_to_path(path: &Path, expected_len: u64, bytes: &[u8]) -> Result<(), SaveError> {
    let mut file = fs::OpenOptions::new().append(true).open(path).map_err(SaveError::Io)?;
    let len = file.metadata().map_err(SaveError::Io)?.len();
    if len != expected_len {
        return Err(SaveError::Io(io::Error::other(format!("the file is {len} bytes, expected {expected_len}"))));
    }
    write_and_flush(&mut file, bytes).map_err(SaveError::Io)
}

/// The bytes of a file from `from` to its end.
pub fn read_from(path: &Path, from: u64) -> io::Result<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(from))?;
    let mut out = Vec::new();
    file.read_to_end(&mut out)?;
    Ok(out)
}

/// Put the finished file `ready` in the place of `target` (one all-or-nothing
/// rename in the same folder) and force the folder to disk.
pub fn replace_with(ready: &Path, target: &Path) -> Result<(), SaveError> {
    fs::rename(ready, target).map_err(SaveError::Io)?;
    let folder = match target.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    File::open(folder).and_then(|dir| dir.sync_all()).map_err(SaveError::Io)
}

/// Write a whole file safely: a hidden temporary file, forced to disk, then
/// renamed over the target.
fn write_whole(bytes: &[u8], path: &Path) -> Result<(), SaveError> {
    let tmp = temp_path_for(path)?;

    let mut file = File::create(&tmp).map_err(SaveError::Io)?;
    let written = write_and_flush(&mut file, bytes);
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
/// its pages after DesignApp saved it. If the newest version is damaged (a
/// save added to the end was cut off, by a power cut for example), the
/// version before it is read (`Loaded::recovered`).
pub fn open_checked_from_path(path: &Path) -> Result<Loaded, OpenError> {
    let bytes = fs::read(path).map_err(OpenError::Io)?;
    let file = crate::image::OpenFile::open(path).map_err(OpenError::Io)?;
    match crate::load::from_file_bytes(&bytes, file.clone()) {
        Ok(mut loaded) => {
            // Bytes after the last complete version (an end cut off halfway,
            // which PDF readers skip): read as recovered, so the next save
            // writes the file anew without them.
            if junk_at_end(&bytes) {
                loaded.recovered = true;
                loaded.layout = None;
            }
            Ok(loaded)
        }
        Err(e) => recover(&bytes, &file).ok_or(OpenError::Load(e)),
    }
}

/// Anything but white space after the last "%%EOF"?
fn junk_at_end(bytes: &[u8]) -> bool {
    match bytes.windows(5).rposition(|w| w == b"%%EOF") {
        Some(at) => bytes[at + 5..].iter().any(|b| !b.is_ascii_whitespace()),
        None => true,
    }
}

/// The newest complete version in a file whose end is damaged: each earlier
/// end of a version ("%%EOF"), newest first (at most 100 tried).
fn recover(bytes: &[u8], file: &std::sync::Arc<crate::image::OpenFile>) -> Option<Loaded> {
    let mut end = bytes.len();
    for _ in 0..100 {
        let at = bytes[..end].windows(5).rposition(|w| w == b"%%EOF")?;
        if at + 5 < bytes.len() {
            if let Ok(mut loaded) = crate::load::from_file_bytes(&bytes[..at + 5], file.clone()) {
                loaded.recovered = true;
                loaded.layout = None;
                return Some(loaded);
            }
        }
        end = at;
    }
    None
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
    fn a_save_cut_off_halfway_opens_the_version_before() {
        let dir = fresh_dir("cutoff");
        let path = dir.join("out.pdf");
        let mut doc = Document::sample();
        let layout = save_whole_with_layout(&doc, &path).unwrap();
        let before = doc.clone();
        doc.pages[0].objects.pop();
        let update = crate::update::update_bytes(&doc, &layout).unwrap();
        // Only part of the new end reaches the disk.
        append_to_path(&path, layout.len, &update.bytes[..update.bytes.len() / 2]).unwrap();
        let loaded = open_checked_from_path(&path).unwrap();
        assert!(loaded.recovered && loaded.layout.is_none());
        assert_eq!(loaded.document, before);
        fs::remove_dir_all(&dir).unwrap();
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
