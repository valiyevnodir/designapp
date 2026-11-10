//! The library folder: where documents live as `<name>.pdf` and auto-save.

use std::fmt;
use std::path::{Path, PathBuf};

/// New documents are called DesignApp-1, DesignApp-2, ...
const NEW_NAME_PREFIX: &str = "DesignApp-";
const MAX_NAME_CHARS: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameError {
    Empty,
    TooLong,
    /// Characters a file name cannot hold on Linux, or that hide the file.
    BadCharacter(char),
    StartsWithDot,
    /// Another document in the library already has this name.
    Taken,
}

impl fmt::Display for NameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NameError::Empty => write!(f, "The name cannot be empty."),
            NameError::TooLong => write!(f, "The name is too long (at most {MAX_NAME_CHARS} characters)."),
            NameError::BadCharacter('/') => write!(f, "The name cannot contain \"/\"."),
            NameError::BadCharacter(_) => write!(f, "The name contains a character that cannot be used."),
            NameError::StartsWithDot => write!(f, "The name cannot start with a dot (it would hide the file)."),
            NameError::Taken => write!(f, "Another document in the library already has this name."),
        }
    }
}

/// Clean up a name the user typed (spaces at both ends removed) and check it.
pub fn check_name(name: &str) -> Result<String, NameError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(NameError::Empty);
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(NameError::TooLong);
    }
    if let Some(c) = name.chars().find(|c| *c == '/' || c.is_control()) {
        return Err(NameError::BadCharacter(c));
    }
    if name.starts_with('.') {
        return Err(NameError::StartsWithDot);
    }
    Ok(name.to_string())
}

/// The file a document with this name has in the library.
pub fn file_for(library: &Path, name: &str) -> PathBuf {
    library.join(format!("{name}.pdf"))
}

/// Is `path` directly inside the library folder?
pub fn is_in_library(library: &Path, path: &Path) -> bool {
    let (Ok(lib), Some(parent)) = (library.canonicalize(), path.parent()) else {
        return false;
    };
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    parent.canonicalize().is_ok_and(|p| p == lib)
}

/// The next free name of the form DesignApp-N (lowest N that has no file).
pub fn new_document_name(library: Option<&Path>) -> String {
    (1..)
        .map(|n| format!("{NEW_NAME_PREFIX}{n}"))
        .find(|name| library.is_none_or(|lib| !file_for(lib, name).exists()))
        .expect("there is always a free number")
}

/// `base` if no library file has that name, otherwise "base 2", "base 3", ...
pub fn unique_name(library: Option<&Path>, base: &str) -> String {
    let free = |name: &str| library.is_none_or(|lib| !file_for(lib, name).exists());
    if free(base) {
        return base.to_string();
    }
    (2..)
        .map(|n| format!("{base} {n}"))
        .find(|name| free(name))
        .expect("there is always a free number")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir;

    #[test]
    fn names_are_checked_and_trimmed() {
        assert_eq!(check_name("  Poster A3 "), Ok("Poster A3".to_string()));
        assert_eq!(check_name("   "), Err(NameError::Empty));
        assert_eq!(check_name("a/b"), Err(NameError::BadCharacter('/')));
        assert_eq!(check_name(".hidden"), Err(NameError::StartsWithDot));
        assert_eq!(check_name(&"x".repeat(201)), Err(NameError::TooLong));
        assert_eq!(check_name("Плакат №1 — 海报"), Ok("Плакат №1 — 海报".to_string()));
    }

    #[test]
    fn new_names_count_up_and_fill_gaps() {
        let lib = test_dir::fresh("names");
        assert_eq!(new_document_name(Some(&lib)), "DesignApp-1");
        std::fs::write(file_for(&lib, "DesignApp-1"), b"").unwrap();
        std::fs::write(file_for(&lib, "DesignApp-3"), b"").unwrap();
        assert_eq!(new_document_name(Some(&lib)), "DesignApp-2");
        assert_eq!(new_document_name(None), "DesignApp-1");
    }

    #[test]
    fn unique_names_get_a_number() {
        let lib = test_dir::fresh("unique");
        assert_eq!(unique_name(Some(&lib), "shapes"), "shapes");
        std::fs::write(file_for(&lib, "shapes"), b"").unwrap();
        assert_eq!(unique_name(Some(&lib), "shapes"), "shapes 2");
    }

    #[test]
    fn library_membership() {
        let lib = test_dir::fresh("member");
        assert!(is_in_library(&lib, &lib.join("a.pdf")));
        assert!(!is_in_library(&lib, &lib.join("sub").join("a.pdf")));
        assert!(!is_in_library(&lib, Path::new("/tmp/a.pdf")));
    }
}
