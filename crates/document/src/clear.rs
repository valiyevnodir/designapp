//! A photo's background made see-through by its colour (Step 22, owner's
//! answers of 26 Dec): the photo itself is never changed. The fill keeps the
//! colour and how close to it a colour must be (`ClearColor`); from them a
//! see-through channel is worked out whenever the photo is drawn, written
//! into a PDF or asked for its outline. Only background connected to the
//! photo's edge goes: a white shirt on white stays
//! (unless `everywhere`).

use crate::image::{ImageData, Look};
use crate::model::Color;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};

/// The background colour taken out of a photo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ClearColor {
    pub color: Color,
    /// How far a colour may be from it and still be background, in percent.
    pub near: u8,
    /// The colour goes wherever it is in the photo, not only where it is
    /// connected to the edge (owner, 26 Dec: for rare cases).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub everywhere: bool,
}

/// What a photo starts with (owner, 27 Dec: enough for the whole background
/// round an object on white; the panel shows it as Closeness 40 %).
pub const NEAR: u8 = 60;

/// A see-through channel for the photo's stored pixels: 0 = clear.
#[derive(Debug, PartialEq)]
pub struct Mask {
    pub width: u32,
    pub height: u32,
    pub solid: Vec<u8>,
}

impl ClearColor {
    /// Names a photo's channel for these settings.
    pub fn key(&self, picture: &str) -> String {
        let c = self.color;
        let all = if self.everywhere { " all" } else { "" };
        format!("{picture}|clear {:02x}{:02x}{:02x} {}{all}", c.r, c.g, c.b, self.near)
    }
}

/// `clear` applied to pixels (`channels` 1 or 3 values each).
pub fn solid_of(width: usize, height: usize, channels: usize, pixels: &[u8], alpha: Option<&[u8]>, clear: &ClearColor) -> Vec<u8> {
    let n = width * height;
    let mut solid = vec![255u8; n];
    if n == 0 || pixels.len() < n * channels {
        return solid;
    }
    let want = [clear.color.r, clear.color.g, clear.color.b];
    // Up to `full` away: background. From there to `none` it fades, so the
    // edge of a photo stays soft.
    let full = clear.near.min(100) as i32 * 255 / 100;
    let none = full + (full / 2).max(8);
    let away = |i: usize| -> i32 {
        if alpha.is_some_and(|a| a[i] == 0) {
            return 0;
        }
        (0..3).map(|c| (pixels[i * channels + if channels == 1 { 0 } else { c }] as i32 - want[c] as i32).abs()).max().unwrap_or(0)
    };
    if clear.everywhere {
        for (i, s) in solid.iter_mut().enumerate() {
            *s = ((away(i) - full).clamp(0, none - full) * 255 / (none - full)) as u8;
        }
        return solid;
    }
    let mut seen = vec![false; n];
    let mut next: Vec<u32> = Vec::new();
    let mut visit = |i: usize, next: &mut Vec<u32>| {
        if std::mem::replace(&mut seen[i], true) {
            return;
        }
        let d = away(i);
        if d <= full {
            solid[i] = 0;
            next.push(i as u32);
        } else if d < none {
            solid[i] = ((d - full) * 255 / (none - full)) as u8;
        }
    };
    for x in 0..width {
        visit(x, &mut next);
        visit(n - 1 - x, &mut next);
    }
    for y in 0..height {
        visit(y * width, &mut next);
        visit(y * width + width - 1, &mut next);
    }
    while let Some(i) = next.pop() {
        let i = i as usize;
        let x = i % width;
        if x > 0 {
            visit(i - 1, &mut next);
        }
        if x + 1 < width {
            visit(i + 1, &mut next);
        }
        if i >= width {
            visit(i - width, &mut next);
        }
        if i + width < n {
            visit(i + width, &mut next);
        }
    }
    solid
}

/// The last channels worked out (a photo is written and drawn several times).
static KEPT: Mutex<Vec<(String, Arc<Mask>)>> = Mutex::new(Vec::new());
const KEPT_BYTES: usize = 48 << 20;

/// The see-through channel of a photo at its full size. None: unreadable.
pub fn mask(picture: &str, data: &ImageData, clear: &ClearColor) -> Option<Arc<Mask>> {
    let key = clear.key(picture);
    let kept = || KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(found) = kept().iter().find(|e| e.0 == key) {
        return Some(found.1.clone());
    }
    let data = data.in_memory()?;
    let (width, height) = data.raw_size();
    let (channels, pixels, alpha) = data.pixels()?;
    let solid = solid_of(width as usize, height as usize, channels as usize, &pixels, alpha.as_deref(), clear);
    let made = Arc::new(Mask { width, height, solid });
    let mut all = kept();
    all.push((key, made.clone()));
    while all.len() > 1 && all.iter().map(|e| e.1.solid.len()).sum::<usize>() > KEPT_BYTES {
        all.remove(0);
    }
    Some(made)
}

/// The photo for the screen, its background gone (its own see-through
/// channel, if any, still counts).
pub fn cleared(picture: &str, data: &ImageData, clear: &ClearColor) -> Option<ImageData> {
    let mask = mask(picture, data, clear)?;
    let data = data.in_memory()?;
    let (channels, pixels, own) = data.pixels()?;
    let alpha = match own {
        Some(own) => own.iter().zip(&mask.solid).map(|(a, b)| (*a as u32 * *b as u32 / 255) as u8).collect(),
        None => mask.solid.clone(),
    };
    Some(ImageData::Pixels { width: mask.width, height: mask.height, look: Look::plain(channels), data: pixels.into_owned(), alpha: Some(alpha) })
}

/// The colour most of the photo's edge has: its likely background.
pub fn edge_color(data: &ImageData) -> Option<Color> {
    let data = data.in_memory()?;
    let (w, h) = data.raw_size();
    let (channels, pixels, alpha) = data.pixels()?;
    edge_color_of(w as usize, h as usize, channels as usize, &pixels, alpha.as_deref())
}

pub(crate) fn edge_color_of(w: usize, h: usize, channels: usize, pixels: &[u8], alpha: Option<&[u8]>) -> Option<Color> {
    if w == 0 || h == 0 {
        return None;
    }
    // Counted in coarse steps; the average of the fullest one is the colour.
    let mut bins: std::collections::HashMap<[u8; 3], (u64, [u64; 3])> = std::collections::HashMap::new();
    let edge = (0..w).flat_map(|x| [x, (h - 1) * w + x]).chain((0..h).flat_map(|y| [y * w, y * w + w - 1]));
    for i in edge {
        if alpha.as_ref().is_some_and(|a| a[i] < 128) {
            continue;
        }
        let c: [u8; 3] = std::array::from_fn(|k| pixels[i * channels + if channels == 1 { 0 } else { k }]);
        // (Rounded, so white and nearly white fall into one.)
        let bin = bins.entry(c.map(|v| ((v as u16 + 8) / 16) as u8)).or_default();
        bin.0 += 1;
        (0..3).for_each(|k| bin.1[k] += c[k] as u64);
    }
    let (n, sum) = bins.into_iter().max_by_key(|(k, (n, _))| (*n, *k))?.1;
    let [r, g, b] = sum.map(|s| ((s + n / 2) / n) as u8);
    Some(Color { r, g, b })
}

/// Every photo and setting the document's shapes use, in a stable order.
pub fn used(doc: &crate::model::Document) -> Vec<(String, ClearColor)> {
    let mut out: Vec<(String, ClearColor)> = Vec::new();
    for list in doc.object_lists() {
        crate::model::for_each_object(list, &mut |o| {
            let fill = crate::model::style_of(&o.kind).and_then(|s| s.image.as_ref());
            if let Some((fill, clear)) = fill.and_then(|f| Some((f, f.clear?))) {
                if !out.iter().any(|(k, c)| *k == fill.image && *c == clear) {
                    out.push((fill.image.clone(), clear));
                }
            }
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A gray background, a dark ring, and the background's gray inside it.
    fn ring() -> ImageData {
        let (w, h) = (40usize, 40usize);
        let mut data = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let d = ((x as f64 - 19.5).powi(2) + (y as f64 - 19.5).powi(2)).sqrt();
                let v = if (8.0..14.0).contains(&d) { [30, 60, 90] } else { [238, 238, 238] };
                data.extend_from_slice(&v);
            }
        }
        ImageData::Pixels { width: 40, height: 40, look: Look::plain(3), data, alpha: None }
    }

    #[test]
    fn only_background_at_the_edge_goes() {
        let photo = ring();
        let color = edge_color(&photo).unwrap();
        assert_eq!(color, Color { r: 238, g: 238, b: 238 });
        let m = mask("ring", &photo, &ClearColor { color, near: 10, everywhere: false }).unwrap();
        let at = |x: usize, y: usize| m.solid[y * 40 + x];
        assert_eq!((at(0, 0), at(20, 2)), (0, 0), "background");
        assert_eq!(at(9, 20), 255, "the ring");
        assert_eq!(at(20, 20), 255, "the same gray inside the ring stays");
        // Another colour: nothing goes.
        let white = mask("ring", &photo, &ClearColor { color: Color { r: 255, g: 0, b: 0 }, near: 10, everywhere: false }).unwrap();
        assert!(white.solid.iter().all(|s| *s == 255));
    }

    #[test]
    fn everywhere_takes_a_colour_out_inside_the_photo_too() {
        let photo = ring();
        let at = |clear: ClearColor, x: usize| mask("ring", &photo, &clear).unwrap().solid[20 * 40 + x];
        let gray = ClearColor { color: Color { r: 238, g: 238, b: 238 }, near: 10, everywhere: true };
        assert_eq!([at(gray, 0), at(gray, 9), at(gray, 20)], [0, 255, 0], "the gray inside the ring goes as well");
        // A colour that is nowhere at the edge: the ring's own.
        let dark = ClearColor { color: Color { r: 30, g: 60, b: 90 }, ..gray };
        assert_eq!([at(dark, 0), at(dark, 9), at(dark, 20)], [255, 0, 255]);
        let edge_only = ClearColor { everywhere: false, ..dark };
        assert_eq!(at(edge_only, 9), 255);
        assert!(!serde_json::to_string(&edge_only).unwrap().contains("everywhere"), "left out of files as long as it is off");
    }

    #[test]
    fn what_a_photo_starts_with_takes_the_whole_background_of_an_object_on_white() {
        // White that darkens to a soft shadow round a black box.
        let w = 60usize;
        let data: Vec<u8> = (0..w * w)
            .map(|i| {
                let d = (i % w).abs_diff(30).max((i / w).abs_diff(30));
                if d <= 10 { 0 } else { (150 + (d - 11) * 8).min(255) as u8 }
            })
            .collect();
        let solid = solid_of(w, w, 1, &data, None, &ClearColor { color: Color { r: 255, g: 255, b: 255 }, near: NEAR, everywhere: false });
        assert!((0..w * w).all(|i| solid[i] == if data[i] == 0 { 255 } else { 0 }), "all of the shadow goes, all of the box stays");
    }

    #[test]
    fn the_edge_fades() {
        // One row from white to black.
        let data: Vec<u8> = (0..256).rev().map(|v| v as u8).collect();
        let solid = solid_of(256, 1, 1, &data, None, &ClearColor { color: Color { r: 255, g: 255, b: 255 }, near: 10, everywhere: false });
        assert_eq!((solid[0], solid[25]), (0, 0));
        assert!(solid[30] > 0 && solid[30] < 255, "{}", solid[30]);
        assert_eq!(solid[60], 255);
        assert!(solid[25..45].windows(2).all(|w| w[0] <= w[1]));
    }
}
