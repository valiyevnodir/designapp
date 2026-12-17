//! How big the screen really is (Step 20c, "Actual size"): every monitor
//! describes itself in a small record called EDID (Extended Display
//! Identification Data), which holds its width and height in millimetres.
//! On Linux the system shows each connected screen's record as a file,
//! `/sys/class/drm/card*-<name>/edid`. Other systems: later (Windows and
//! macOS have their own ways). The user can always correct the size by hand
//! (View > Screen size…, kept in the settings).

/// The width and height in mm an EDID record states (None: not stated, or
/// only an aspect ratio, as projectors do). The first detailed timing
/// block gives whole mm; else bytes 21/22 give whole cm.
pub fn edid_size_mm(edid: &[u8]) -> Option<(f64, f64)> {
    if edid.len() < 128 || edid[..8] != [0, 255, 255, 255, 255, 255, 255, 0] {
        return None;
    }
    let block = &edid[54..72];
    // A detailed timing block starts with a non-zero pixel clock.
    if block[0] != 0 || block[1] != 0 {
        let w = block[12] as u32 | ((block[14] as u32 & 0xF0) << 4);
        let h = block[13] as u32 | ((block[14] as u32 & 0x0F) << 8);
        if w >= 50 && h >= 30 {
            return Some((w as f64, h as f64));
        }
    }
    let (w, h) = (edid[21], edid[22]);
    (w >= 5 && h >= 3).then_some((w as f64 * 10.0, h as f64 * 10.0))
}

/// The real width in mm of the screen called `name` (as the system names
/// it, e.g. "eDP-1"), from its EDID; if no screen has that name and only
/// one is connected, that one's. `pixels` = the screen's picture size: a
/// screen turned upright gets its width and height swapped to match.
pub fn reported_width_mm(name: Option<&str>, pixels: (u32, u32)) -> Option<f64> {
    let sizes = connected_sizes();
    let size = match name.and_then(|n| sizes.iter().find(|(s, _)| s == n)) {
        Some((_, size)) => Some(*size),
        None if sizes.len() == 1 => Some(sizes[0].1),
        None => None,
    }?;
    let upright = pixels.0 < pixels.1;
    Some(if upright == (size.0 < size.1) { size.0 } else { size.1 })
}

/// Every connected screen with a stated size: (name, (width, height) mm).
#[cfg(target_os = "linux")]
fn connected_sizes() -> Vec<(String, (f64, f64))> {
    let mut out = Vec::new();
    let Ok(dir) = std::fs::read_dir("/sys/class/drm") else { return out };
    for entry in dir.flatten() {
        let file = entry.file_name().to_string_lossy().to_string();
        // "card0-eDP-1" -> "eDP-1" (card folders without a dash are the cards).
        let Some((card, name)) = file.split_once('-') else { continue };
        if !card.starts_with("card") {
            continue;
        }
        let path = entry.path();
        if std::fs::read_to_string(path.join("status")).map(|s| s.trim() != "connected").unwrap_or(true) {
            continue;
        }
        if let Some(size) = std::fs::read(path.join("edid")).ok().and_then(|e| edid_size_mm(&e)) {
            out.push((name.to_string(), size));
        }
    }
    out
}

#[cfg(not(target_os = "linux"))]
fn connected_sizes() -> Vec<(String, (f64, f64))> {
    Vec::new()
}

/// Window pixels per point at actual size (100%). `screen_px_per_mm`:
/// the screen's real pixels per mm (None: unknown, 96 per inch at scale 1
/// is assumed, the usual desktop guess); `scale`: real pixels per window
/// pixel.
pub fn actual_scale(screen_px_per_mm: Option<f64>, scale: f64) -> f64 {
    let scale = if scale > 0.0 { scale } else { 1.0 };
    match screen_px_per_mm {
        Some(p) if p > 0.0 => p * 25.4 / 72.0 / scale,
        _ => 96.0 / 72.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edid(dtd_mm: (u32, u32), cm: (u8, u8)) -> Vec<u8> {
        let mut e = vec![0u8; 128];
        e[..8].copy_from_slice(&[0, 255, 255, 255, 255, 255, 255, 0]);
        e[21] = cm.0;
        e[22] = cm.1;
        e[54] = 0x60; // pixel clock
        e[66] = (dtd_mm.0 & 0xFF) as u8;
        e[67] = (dtd_mm.1 & 0xFF) as u8;
        e[68] = (((dtd_mm.0 >> 8) as u8) << 4) | (dtd_mm.1 >> 8) as u8;
        e
    }

    #[test]
    fn the_screen_size_comes_from_its_edid() {
        // The owner's laptop: 309 x 174 mm.
        assert_eq!(edid_size_mm(&edid((309, 174), (31, 17))), Some((309.0, 174.0)));
        // A big screen: sizes over 255 mm use the high bits.
        assert_eq!(edid_size_mm(&edid((597, 336), (60, 34))), Some((597.0, 336.0)));
        // No detailed size: whole cm.
        assert_eq!(edid_size_mm(&edid((0, 0), (31, 17))), Some((310.0, 170.0)));
        // Only an aspect ratio (projectors): unknown.
        assert_eq!(edid_size_mm(&edid((0, 0), (0, 0))), None);
        assert_eq!(edid_size_mm(&[0; 10]), None);
    }

    #[test]
    fn actual_size_turns_screen_pixels_into_window_pixels() {
        // 1920 px over 309 mm at scale 1: 100 mm = 621.4 px.
        let s = actual_scale(Some(1920.0 / 309.0), 1.0);
        assert!((s * 100.0 / 25.4 * 72.0 - 621.36).abs() < 0.01);
        // At scale 2 the same screen needs half as many window pixels.
        assert!((actual_scale(Some(1920.0 / 309.0), 2.0) - s / 2.0).abs() < 1e-12);
        assert_eq!(actual_scale(None, 1.0), 96.0 / 72.0);
    }
}
