//! File > Print… (Ctrl+P, Step 18c): the desktop's own print window through
//! the desktop portal (org.freedesktop.portal.Print). First the print window
//! (PreparePrint, opened on the current page's size with no margins), then
//! the pages are written as a PDF from what was chosen there, then handed
//! over (Print, with the window's token).
//!
//! What KDE's portal (6.3) does with the file, read in its source: to a
//! printer it runs lpr with the paper, margins, fit-to-page and copies, but
//! NOT the page range; to a file it copies our PDF unchanged. So DesignApp
//! always keeps only the chosen pages, and for a file also puts each page on
//! the chosen paper, fitted into the margins (`document::pdf::Paper`).
//! Without a portal: a message suggesting a PDF export.

use crate::App;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use ui::tr;

/// How a print request ended.
pub enum PrintAnswer {
    /// Sent; the file it went to when printed to a file.
    Printed(Option<PathBuf>),
    Cancelled,
    /// No print window on this system (no portal, or none for printing).
    NotAvailable,
    Failed(String),
}

/// A print request waiting for the print window's answer.
pub type PrintJob = Receiver<PrintAnswer>;

impl App {
    /// File > Print… / Ctrl+P.
    pub fn print(&mut self) {
        if self.dialogs.printing.is_some() {
            return;
        }
        let doc = self.session.doc.clone();
        if doc.pages.is_empty() {
            return;
        }
        let current = self.viewport.page.min(doc.pages.len() - 1);
        // Pictures as the Export section says for this page (Step 20d).
        let chosen_export = doc.pages[current].export.as_ref().unwrap_or(&self.settings.last_export);
        let pictures: Pictures = (chosen_export.picture_ppi, (chosen_export.picture_packing, chosen_export.quality), chosen_export.cut_pictures);
        let mut title = self.session.name().to_string();
        if doc.items().filter(|(i, ..)| !i.loose).count() > 1 {
            title = format!("{title} - {}", self.item_name(doc.place));
        }
        // "Print to file" starts in the last folder used, named after the
        // document (unless the last print went to a printer).
        let start_file = (!self.settings.printed_on_printer).then(|| {
            let folder = self.settings.print_folder.clone().filter(|f| f.is_dir()).or_else(documents_folder).unwrap_or_default();
            folder.join(format!("{}.pdf", file_name(&title)))
        });
        let proxy = self.dialogs.proxy.clone();
        let (tx, rx) = channel();
        self.dialogs.printing = Some(rx);
        std::thread::spawn(move || {
            let answer = portal_print(&doc, current, &title, start_file, pictures);
            let _ = tx.send(answer);
            if let Some(p) = proxy {
                p.wake_up();
            }
        });
    }

    /// The window was woken: the print window may have answered.
    pub fn print_answered(&mut self) {
        let Some(rx) = &self.dialogs.printing else { return };
        let Ok(answer) = rx.try_recv() else { return };
        self.dialogs.printing = None;
        match answer {
            PrintAnswer::Printed(file) => {
                self.settings.printed_on_printer = file.is_none();
                if let Some(folder) = file.as_ref().and_then(|f| f.parent()) {
                    self.settings.print_folder = Some(folder.to_path_buf());
                }
                if let Err(e) = self.settings.save() {
                    eprintln!("Could not save the settings: {e}");
                }
                match file {
                    Some(f) => self.toast(&tr!("export-done-one", file = f.display().to_string())),
                    None => self.toast(&tr!("print-sent")),
                }
            }
            PrintAnswer::Cancelled => {}
            PrintAnswer::NotAvailable => self.tell(&tr!("print-title"), &tr!("print-not-available")),
            PrintAnswer::Failed(why) => self.tell(&tr!("print-failed"), &why),
        }
    }
}

/// What the print window chose, as plain text values (settings and page
/// setup flattened into one list; numbers written out).
type Chosen = HashMap<String, String>;

/// The pages to print (indexes) from the print window's choice: all, the
/// current page, or ranges ("0-2", counted from 0, as the portal sends them).
fn chosen_pages(chosen: &Chosen, count: usize, current: usize) -> Vec<usize> {
    let all: Vec<usize> = (0..count).collect();
    match chosen.get("print-pages").map(String::as_str) {
        Some("current") => vec![current],
        Some("ranges") => {
            let mut out = Vec::new();
            for part in chosen.get("page-ranges").map(String::as_str).unwrap_or("").split(',') {
                let number = |t: &str| t.trim().parse::<usize>().ok().filter(|n| *n < count);
                let (from, to) = match part.split_once('-') {
                    Some((a, b)) => (number(a), number(b)),
                    None => (number(part), number(part)),
                };
                if let (Some(from), Some(to)) = (from, to) {
                    for p in from.min(to)..=from.max(to) {
                        if !out.contains(&p) {
                            out.push(p);
                        }
                    }
                }
            }
            if out.is_empty() { all } else { out }
        }
        _ => all,
    }
}

/// The paper chosen in the print window (mm in the portal; points here),
/// turned for landscape. None when it did not say.
fn chosen_paper(chosen: &Chosen) -> Option<document::pdf::Paper> {
    let mm = |key: &str| chosen.get(key).and_then(|v| v.parse::<f64>().ok());
    let pt = |v: f64| v * 72.0 / 25.4;
    let (w, h) = (mm("Width")?, mm("Height")?);
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let landscape = chosen.get("Orientation").is_some_and(|o| o.contains("landscape"));
    let (w, h) = if landscape { (h.max(w), h.min(w)) } else { (w.min(h), w.max(h)) };
    let m = |key: &str| pt(mm(key).unwrap_or(0.0).max(0.0));
    // Turned with the paper: the margins stay on the sides they were set on
    // in the print window (Qt gives them for the paper as shown).
    Some(document::pdf::Paper { width: pt(w), height: pt(h), margins: [m("MarginLeft"), m("MarginTop"), m("MarginRight"), m("MarginBottom")] })
}

/// The PDF to print, from what the print window chose.
/// The export's picture choices used for printing: resolution, and the
/// packing with its JPEG quality, cropped JPEGs cut on their grid (Step 20d).
type Pictures = (Option<f64>, (document::model::PicturePacking, u8), bool);

fn write_print(doc: &document::model::Document, current: usize, title: &str, chosen: &Chosen, pictures: Pictures, path: &std::path::Path) -> Result<(), String> {
    let pages = chosen_pages(chosen, doc.pages.len(), current);
    // To a file: KDE's portal copies our PDF as it is, so the paper is ours
    // to apply; to a printer it gives the paper to the printing system.
    let to_file = chosen.contains_key("output-uri");
    let paper = if to_file { chosen_paper(chosen) } else { None };
    let options = document::pdf::PrintOptions { title: title.to_string(), page_only: true, paper, picture_ppi: pictures.0, picture_packing: pictures.1, cut_pictures: pictures.2, ..Default::default() };
    let failed = |e: std::io::Error| format!("{}: {e}", path.display());
    let spill = path.parent().and_then(|f| document::spill::Spill::new(f).ok());
    let mut out = std::io::BufWriter::with_capacity(1 << 20, std::fs::File::create(path).map_err(failed)?);
    document::pdf::write_print_pdf(doc, &pages, &options, &mut out, spill.as_ref()).map_err(|e| e.to_string())?;
    std::io::Write::flush(&mut out).map_err(failed)?;
    drop(spill);
    render::give_back_memory();
    Ok(())
}

/// ~/Documents (or the home folder).
fn documents_folder() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let docs = home.join("Documents");
    Some(if docs.is_dir() { docs } else { home })
}

/// The document's name as a file name.
fn file_name(title: &str) -> String {
    let name: String = title.chars().map(|c| if c == '/' || c == '\0' { '_' } else { c }).collect();
    if name.trim().is_empty() { "DesignApp".to_string() } else { name }
}

/// The file "Print to file" wrote, from the print window's answer
/// ("file:///home/…" or a plain path).
fn output_file(chosen: &Chosen) -> Option<PathBuf> {
    let uri = chosen.get("output-uri")?;
    let path = uri.strip_prefix("file://").unwrap_or(uri);
    // Percent-codes (%20 = space) as a URI may carry them.
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(a), Some(b)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((a * 16 + b) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    let path = PathBuf::from(String::from_utf8_lossy(&out).to_string());
    path.is_absolute().then_some(path)
}

/// ~/.cache/designapp/print/<name>.pdf (each print replaces the last).
fn print_file(title: &str) -> Option<PathBuf> {
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
    let folder = cache.join("designapp").join("print");
    // Only the latest print is kept.
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).ok()?;
    Some(folder.join(format!("{}.pdf", file_name(title))))
}

#[cfg(all(unix, not(target_os = "macos"), not(target_os = "android"), not(target_os = "ios")))]
fn portal_print(doc: &document::model::Document, current: usize, title: &str, start_file: Option<PathBuf>, pictures: Pictures) -> PrintAnswer {
    // No session bus at all: nothing to print with.
    let Ok(conn) = zbus::blocking::Connection::session() else {
        return PrintAnswer::NotAvailable;
    };
    let page = &doc.pages[current];
    let size = (page.width.to_mm(), page.height.to_mm());
    let make = |chosen: &Chosen| -> Result<PathBuf, String> {
        // Where the portal can read it.
        let path = print_file(title).ok_or_else(|| tr!("print-no-cache"))?;
        write_print(doc, current, title, chosen, pictures, &path)?;
        Ok(path)
    };
    match portal_print_inner(&conn, size, title, start_file, make) {
        Ok(answer) => answer,
        Err(e) => {
            // No portal, or a portal without printing.
            let missing = matches!(
                &e,
                zbus::Error::MethodError(name, _, _)
                    if name.as_str().ends_with("ServiceUnknown")
                        || name.as_str().ends_with("UnknownInterface")
                        || name.as_str().ends_with("UnknownMethod")
                        || name.as_str().ends_with("UnknownObject")
                        || name.as_str().ends_with("NotSupported")
            ) || matches!(&e, zbus::Error::Address(_) | zbus::Error::InterfaceNotFound | zbus::Error::Unsupported);
            if missing {
                PrintAnswer::NotAvailable
            } else {
                PrintAnswer::Failed(e.to_string())
            }
        }
    }
}

/// The two portal steps; `make` writes the PDF once the print window has
/// answered (from its choices).
#[cfg(all(unix, not(target_os = "macos"), not(target_os = "android"), not(target_os = "ios")))]
fn portal_print_inner(
    conn: &zbus::blocking::Connection,
    page_mm: (f64, f64),
    title: &str,
    start_file: Option<PathBuf>,
    make: impl FnOnce(&Chosen) -> Result<PathBuf, String>,
) -> zbus::Result<PrintAnswer> {
    use zbus::zvariant::{Fd, Value};

    let proxy = zbus::blocking::Proxy::new(conn, "org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop", "org.freedesktop.portal.Print")?;
    // 1. PreparePrint: the print window (printer, copies, pages, paper),
    // opened on the current page's size, the right way round, no margins.
    // KDE's portal prints only with the printer chosen here.
    let mut settings: HashMap<&str, Value> = HashMap::new();
    if let Some(file) = &start_file {
        // A plain path: KDE's portal turns this setting into the file name
        // as it is (a file:// address would end up in the name).
        settings.insert("output-uri", Value::from(file.to_string_lossy().to_string()));
        settings.insert("output-file-format", Value::from("pdf"));
    }
    let (w, h) = page_mm;
    let mut page_setup: HashMap<&str, Value> = HashMap::new();
    page_setup.insert("Name", Value::from(format!("{} x {} mm", trim_number(w.min(h)), trim_number(w.max(h)))));
    page_setup.insert("Width", Value::from(w.min(h)));
    page_setup.insert("Height", Value::from(w.max(h)));
    for side in ["MarginTop", "MarginBottom", "MarginLeft", "MarginRight"] {
        page_setup.insert(side, Value::from(0.0f64));
    }
    page_setup.insert("Orientation", Value::from(if w > h { "landscape" } else { "portrait" }));
    let (code, results) = request(conn, "prepare", |token| {
        let mut options: HashMap<&str, Value> = HashMap::new();
        options.insert("handle_token", Value::from(token));
        options.insert("modal", Value::from(true));
        proxy.call("PreparePrint", &("", title, &settings, &page_setup, options))
    })?;
    if code != 0 {
        return Ok(PrintAnswer::Cancelled);
    }
    let mut chosen = Chosen::new();
    for key in ["settings", "page-setup"] {
        if let Some(v) = results.get(key) {
            flatten(v, &mut chosen);
        }
    }
    let print_token: Option<u32> = results.get("token").and_then(|v| u32::try_from(v).ok());
    // 2. The PDF from what was chosen.
    let path = match make(&chosen) {
        Ok(p) => p,
        Err(why) => return Ok(PrintAnswer::Failed(why)),
    };
    // 3. Print: the file with the printer chosen in the window.
    let file = std::fs::File::open(&path).map_err(|e| zbus::Error::Failure(e.to_string()))?;
    let (code, _) = request(conn, "print", |token| {
        let mut options: HashMap<&str, Value> = HashMap::new();
        options.insert("handle_token", Value::from(token));
        options.insert("modal", Value::from(true));
        if let Some(t) = print_token {
            options.insert("token", Value::from(t));
        }
        proxy.call("Print", &("", title, Fd::from(&file), options))
    })?;
    // KDE's portal (6.3) answers 1 also after handing the file to the
    // printer successfully (it reads lpr's 0 as a failure), so 0 and 1 both
    // mean "sent" once the print window was confirmed.
    Ok(match code {
        0 | 1 => PrintAnswer::Printed(output_file(&chosen)),
        _ => PrintAnswer::Failed(tr!("print-desktop-failed")),
    })
}

/// "210" or "148.5".
fn trim_number(v: f64) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// A dictionary from the portal as plain text values (strings as they are,
/// numbers written out; nested dictionaries are left out).
#[cfg(all(unix, not(target_os = "macos"), not(target_os = "android"), not(target_os = "ios")))]
fn flatten(value: &zbus::zvariant::Value, out: &mut Chosen) {
    use zbus::zvariant::Value;
    fn text(v: &Value) -> Option<String> {
        Some(match v {
            Value::Value(inner) => return text(inner),
            Value::Str(s) => s.to_string(),
            Value::F64(f) => f.to_string(),
            Value::U32(n) => n.to_string(),
            Value::I32(n) => n.to_string(),
            Value::U64(n) => n.to_string(),
            Value::I64(n) => n.to_string(),
            Value::U16(n) => n.to_string(),
            Value::I16(n) => n.to_string(),
            Value::U8(n) => n.to_string(),
            Value::Bool(b) => b.to_string(),
            _ => return None,
        })
    }
    match value {
        Value::Value(inner) => flatten(inner, out),
        Value::Dict(d) => {
            for (k, v) in d.iter() {
                if let (Some(k), Some(v)) = (text(k), text(v)) {
                    out.insert(k, v);
                }
            }
        }
        _ => {}
    }
}

/// One portal request: listens for its Response signal (on the path our
/// token gives) before asking, then waits for the answer code and results.
#[cfg(all(unix, not(target_os = "macos"), not(target_os = "android"), not(target_os = "ios")))]
fn request(
    conn: &zbus::blocking::Connection,
    what: &str,
    ask: impl FnOnce(&str) -> zbus::Result<zbus::zvariant::OwnedObjectPath>,
) -> zbus::Result<(u32, HashMap<String, zbus::zvariant::OwnedValue>)> {
    use zbus::blocking::MessageIterator;
    let listen = |path: &str| -> zbus::Result<MessageIterator> {
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface("org.freedesktop.portal.Request")?
            .member("Response")?
            .path(path.to_string())?
            .build();
        MessageIterator::for_match_rule(rule, conn, Some(4))
    };
    let millis = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let token = format!("designapp_{what}_{}_{millis}", std::process::id());
    let sender = conn.unique_name().map(|n| n.as_str().trim_start_matches(':').replace('.', "_")).unwrap_or_default();
    let expected = format!("/org/freedesktop/portal/desktop/request/{sender}/{token}");
    let signals = listen(&expected)?;
    let handle = ask(&token)?;
    // An old portal may choose another path: listen there instead.
    let signals = if handle.as_str() == expected { signals } else { listen(handle.as_str())? };
    match signals.into_iter().next() {
        Some(message) => Ok(message?.body().deserialize()?),
        None => Err(zbus::Error::Failure("no answer".into())),
    }
}

/// Other systems: their own printing comes with those platforms.
#[cfg(not(all(unix, not(target_os = "macos"), not(target_os = "android"), not(target_os = "ios"))))]
fn portal_print(_doc: &document::model::Document, _current: usize, _title: &str, _start_file: Option<PathBuf>, _pictures: Pictures) -> PrintAnswer {
    PrintAnswer::NotAvailable
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chosen(pairs: &[(&str, &str)]) -> Chosen {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn the_chosen_pages_are_kept() {
        assert_eq!(chosen_pages(&chosen(&[("print-pages", "all")]), 4, 2), vec![0, 1, 2, 3]);
        assert_eq!(chosen_pages(&chosen(&[("print-pages", "current")]), 4, 2), vec![2]);
        assert_eq!(chosen_pages(&chosen(&[("print-pages", "ranges"), ("page-ranges", "1-2")]), 4, 0), vec![1, 2]);
        assert_eq!(chosen_pages(&chosen(&[("print-pages", "ranges"), ("page-ranges", "3")]), 4, 0), vec![3]);
        assert_eq!(chosen_pages(&chosen(&[]), 2, 0), vec![0, 1]);
    }

    #[test]
    fn the_printed_file_is_read_from_the_answer() {
        assert_eq!(output_file(&chosen(&[("output-uri", "file:///home/a/My%20poster.pdf")])), Some(PathBuf::from("/home/a/My poster.pdf")));
        assert_eq!(output_file(&chosen(&[("output-uri", "file:///home/a/My poster.pdf")])), Some(PathBuf::from("/home/a/My poster.pdf")));
        assert_eq!(output_file(&chosen(&[("output-uri", "/home/a/b.pdf")])), Some(PathBuf::from("/home/a/b.pdf")));
        assert_eq!(output_file(&chosen(&[])), None);
    }

    #[test]
    fn the_chosen_paper_is_turned_for_landscape() {
        let p = chosen_paper(&chosen(&[("Width", "210"), ("Height", "297"), ("Orientation", "landscape"), ("MarginLeft", "10")])).unwrap();
        assert!((p.width - 297.0 * 72.0 / 25.4).abs() < 1e-9 && (p.height - 210.0 * 72.0 / 25.4).abs() < 1e-9);
        assert!((p.margins[0] - 10.0 * 72.0 / 25.4).abs() < 1e-9 && p.margins[1] == 0.0);
        assert!(chosen_paper(&chosen(&[])).is_none());
    }

    /// Run by hand with a private, empty message bus (no portal):
    /// `dbus-run-session --config-file=<no services> -- cargo test -p designapp no_portal -- --ignored`
    #[test]
    #[ignore]
    fn no_portal_means_not_available() {
        let mut doc = document::model::Document::new();
        doc.add_page(document::units::Length::from_mm(100.0), document::units::Length::from_mm(50.0));
        assert!(matches!(portal_print(&doc, 0, "Test", None, (None, Default::default(), false)), PrintAnswer::NotAvailable));
    }
}
