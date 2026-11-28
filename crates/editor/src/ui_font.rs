//! The desktop's own interface font (owner, 28 Nov 2026: the app's
//! interface uses the system font on every system, like other apps).
//! Linux: KDE's setting (`~/.config/kdeglobals`, `[General] font=`; KDE's
//! default Noto Sans 10 pt when unset), else GNOME's (`gsettings`), else
//! Noto Sans / DejaVu Sans 10 pt; Windows: Segoe UI 9 pt; macOS: the system
//! font 13 pt. Sizes in points become window pixels at 96 per inch (KDE's
//! own font DPI when set; macOS counts points as pixels). Documents never
//! use this; only the interface.

use std::path::{Path, PathBuf};

/// The interface font: its family, its size in window pixels, and its files.
pub struct UiFont {
    pub family: String,
    pub size_px: f64,
    pub files: Vec<Vec<u8>>,
}

/// The desktop's choice: family and size in points.
fn desktop_choice() -> (String, f64) {
    #[cfg(target_os = "windows")]
    return ("Segoe UI".into(), 9.0);
    #[cfg(target_os = "macos")]
    return ("System Font".into(), 13.0);
    #[allow(unreachable_code)]
    {
        if let Some(kde) = kde_font() {
            return kde;
        }
        if let Some(gnome) = gnome_font() {
            return gnome;
        }
        ("Noto Sans".into(), 10.0)
    }
}

fn config_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".config")))
}

/// A key of a KDE settings file's [General] group.
fn kde_value(file: &str, key: &str) -> Option<String> {
    let text = std::fs::read_to_string(config_dir()?.join(file)).ok()?;
    let mut in_general = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_general = line == "[General]";
        } else if in_general {
            if let Some(v) = line.strip_prefix(key).and_then(|r| r.strip_prefix('=')) {
                return Some(v.to_string());
            }
        }
    }
    None
}

/// KDE: "Noto Sans,10,-1,5,400,..." in kdeglobals; unset on a KDE desktop =
/// KDE's default Noto Sans 10 pt.
fn kde_font() -> Option<(String, f64)> {
    if let Some(v) = kde_value("kdeglobals", "font") {
        let mut parts = v.split(',');
        let family = parts.next()?.trim().to_string();
        let size = parts.next().and_then(|s| s.trim().parse::<f64>().ok()).unwrap_or(10.0);
        return (!family.is_empty()).then_some((family, size));
    }
    let kde = std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.to_uppercase().contains("KDE"));
    kde.then(|| ("Noto Sans".to_string(), 10.0))
}

/// GNOME and others using its settings: "'Cantarell 11'".
fn gnome_font() -> Option<(String, f64)> {
    let out = std::process::Command::new("gsettings").args(["get", "org.gnome.desktop.interface", "font-name"]).output().ok()?;
    let v = String::from_utf8(out.stdout).ok()?;
    let v = v.trim().trim_matches('\'');
    let (family, size) = v.rsplit_once(' ')?;
    Some((family.trim().to_string(), size.parse().ok()?))
}

/// Window pixels per point: 96 per inch, or KDE's own font DPI.
fn pixels_per_point() -> f64 {
    #[cfg(target_os = "macos")]
    return 1.0;
    #[allow(unreachable_code)]
    {
        let dpi = kde_value("kcmfonts", "forceFontDPI").and_then(|v| v.parse::<f64>().ok()).filter(|d| *d > 0.0).unwrap_or(96.0);
        dpi / 72.0
    }
}

/// The font files of a family, found quickly: files whose name holds the
/// family's name (spaces left out), checked by reading the family inside.
fn family_files(family: &str) -> Vec<Vec<u8>> {
    let want = family.to_lowercase().replace(' ', "");
    let mut out = Vec::new();
    let mut stack = crate::font_library::system_font_dirs();
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            let path = e.path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase().replace([' ', '-', '_'], "")).unwrap_or_default();
            let font_file = name.ends_with(".ttf") || name.ends_with(".otf") || name.ends_with(".ttc");
            if !font_file || !name.starts_with(&want) {
                continue;
            }
            let Ok(bytes) = std::fs::read(&path) else { continue };
            let same = document::fonts::face_info(&bytes, 0).is_some_and(|f| f.family.eq_ignore_ascii_case(family));
            if same {
                out.push(bytes);
            }
        }
    }
    out
}

/// The interface font, or None when its files are not found (the built-in
/// font is used then).
pub fn system_ui_font() -> Option<UiFont> {
    let (family, pt) = desktop_choice();
    let size_px = pt * pixels_per_point();
    let mut files = family_files(&family);
    let mut family = family;
    // The desktop's font not found: the usual Linux interface fonts.
    for fallback in ["Noto Sans", "DejaVu Sans", "Cantarell"] {
        if !files.is_empty() {
            break;
        }
        files = family_files(fallback);
        family = fallback.to_string();
    }
    (!files.is_empty()).then_some(UiFont { family, size_px, files })
}
