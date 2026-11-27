//! The interface's texts (Step 13f-1): every text the window shows has a
//! name, and each language has one file giving its words for every name
//! (Project Fluent, the system Firefox uses). The code only asks for a name:
//! `tr!("menu-file")`, or with things to fill in:
//! `tr!("bar-page-of", page = 3, pages = 12)`. A language without a text falls
//! back to English. Only English exists until shortly before a release (the
//! owner's rule); a new language is a new file in `locales/`.

use fluent::{FluentArgs, FluentBundle, FluentResource, FluentValue};
use std::cell::RefCell;

/// The English texts (built into the app).
const ENGLISH: &str = include_str!("../locales/en.ftl");

thread_local! {
    static BUNDLE: RefCell<Option<FluentBundle<FluentResource>>> = const { RefCell::new(None) };
}

fn english() -> FluentBundle<FluentResource> {
    let lang: unic_langid::LanguageIdentifier = "en".parse().expect("a language tag");
    let mut bundle = FluentBundle::new(vec![lang]);
    // No invisible direction marks around filled-in values: our own text
    // drawing lays out right-to-left text by itself.
    bundle.set_use_isolating(false);
    let resource = FluentResource::try_new(ENGLISH.to_string()).unwrap_or_else(|(r, _)| r);
    let _ = bundle.add_resource(resource);
    bundle
}

/// Something filled into a text: a word or a number.
pub enum Arg {
    Text(String),
    Number(f64),
}

impl From<&str> for Arg {
    fn from(s: &str) -> Arg {
        Arg::Text(s.to_string())
    }
}
impl From<String> for Arg {
    fn from(s: String) -> Arg {
        Arg::Text(s)
    }
}
impl From<&String> for Arg {
    fn from(s: &String) -> Arg {
        Arg::Text(s.clone())
    }
}
macro_rules! numbers {
    ($($t:ty),*) => {$(
        impl From<$t> for Arg {
            fn from(n: $t) -> Arg {
                Arg::Number(n as f64)
            }
        }
    )*};
}
numbers!(i32, i64, u16, u32, u64, usize, f32, f64);

/// The text with this name, things filled in. An unknown name shows itself
/// (so a missing text is easy to spot; a test checks there are none).
pub fn tr_args(id: &str, args: &[(&str, Arg)]) -> String {
    BUNDLE.with(|cell| {
        let mut slot = cell.borrow_mut();
        let bundle = slot.get_or_insert_with(english);
        let Some(pattern) = bundle.get_message(id).and_then(|m| m.value()) else { return id.to_string() };
        let mut fargs = FluentArgs::new();
        for (k, v) in args {
            match v {
                Arg::Text(s) => fargs.set(*k, FluentValue::from(s.clone())),
                Arg::Number(n) => fargs.set(*k, FluentValue::from(*n)),
            }
        }
        let mut errors = Vec::new();
        bundle.format_pattern(pattern, if args.is_empty() { None } else { Some(&fargs) }, &mut errors).into_owned()
    })
}

pub fn tr(id: &str) -> String {
    tr_args(id, &[])
}

/// `tr!("name")` or `tr!("name", key = value, ...)`: the interface text with
/// this name.
#[macro_export]
macro_rules! tr {
    ($id:literal) => {
        $crate::i18n::tr($id)
    };
    ($id:literal, $($key:ident = $value:expr),+ $(,)?) => {
        $crate::i18n::tr_args($id, &[$((stringify!($key), $crate::i18n::Arg::from($value))),+])
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_english_file_reads_without_errors() {
        assert!(FluentResource::try_new(ENGLISH.to_string()).is_ok(), "en.ftl has a mistake");
    }

    #[test]
    fn no_name_is_given_twice() {
        let mut seen = std::collections::HashSet::new();
        for line in ENGLISH.lines() {
            let Some((name, _)) = line.split_once(" = ") else { continue };
            if !name.starts_with(' ') && !name.starts_with('#') {
                assert!(seen.insert(name.to_string()), "{name} is in en.ftl twice");
            }
        }
    }

    #[test]
    fn texts_fill_in_numbers_and_choose_plurals() {
        assert_eq!(tr("menu-file"), "File");
        assert_eq!(tr!("bar-page-of", page = 3, pages = 12), "page 3 of 12");
        assert_eq!(tr!("bar-objects", count = 1), "1 object");
        assert_eq!(tr!("bar-objects", count = 4), "4 objects");
        assert_eq!(tr("no-such-text"), "no-such-text");
        // Several paragraphs in one text keep their empty line.
        assert_eq!(tr!("ask-disk-text", problem = "Disk full."), "Disk full.\n\nDesignApp keeps trying every few seconds.");
    }

    /// Every `tr!("name"…)` in the window's code has its English text.
    #[test]
    fn every_text_the_code_asks_for_exists() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut missing = Vec::new();
        for dir in ["ui/src", "shell/src"] {
            let Ok(files) = std::fs::read_dir(root.join(dir)) else { continue };
            for file in files.flatten() {
                let Ok(code) = std::fs::read_to_string(file.path()) else { continue };
                let mut from = 0;
                while let Some(at) = code[from..].find("tr!(\"") {
                    let start = from + at;
                    from = start + 5;
                    // Not the end of a longer word (include_str!).
                    if code[..start].chars().last().is_some_and(|c| c.is_alphanumeric() || c == '_') {
                        continue;
                    }
                    let id = code[from..].split('"').next().unwrap_or("");
                    if id != "name" && tr(id) == id {
                        missing.push(format!("{}: {id}", file.path().display()));
                    }
                }
            }
        }
        assert!(missing.is_empty(), "texts missing from en.ftl:\n{}", missing.join("\n"));
    }
}
