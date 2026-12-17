//! Actual size (Step 20c): 100% = the document's real size on this screen
//! (mm, pt, in documents: a 100 mm line measures 100 mm with a ruler held
//! to the screen), or for px documents 1 document px = 1 screen pixel. The
//! screen's real size comes from the screen itself (`editor::screen`) or
//! from the user's own measurement (View > Screen size…). The zoom button
//! opens a menu with a field to type any %.

use crate::App;
use ui::tr;

/// The screen the window is on, as last looked up.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Monitor {
    /// The system's name for it ("eDP-1"); None if it has none.
    pub name: Option<String>,
    /// Its picture size in real pixels.
    pub pixels: Option<(u32, u32)>,
    /// The width in mm the screen states about itself.
    pub reported_mm: Option<f64>,
}

impl Monitor {
    /// The name its measured width is kept under in the settings.
    pub fn key(&self) -> String {
        self.name.clone().unwrap_or_else(|| "screen".into())
    }
}

/// A typed zoom: "150", "150%", "150 %", sums like "100*1.5".
pub fn parse_percent(text: &str) -> Option<f64> {
    let t = text.trim().trim_end_matches('%').trim();
    editor::input::parse_number(t).filter(|v| v.is_finite() && *v > 0.0)
}

impl App {
    /// Look up the screen the window is on (its name, size and the size it
    /// states). Cheap to call again: the screen's record is read only when
    /// the screen changes.
    pub fn update_monitor(&mut self) {
        let Some(window) = self.window() else { return };
        let Some(m) = window.current_monitor() else { return };
        let name = m.name().map(|n| n.to_string());
        let pixels = m.current_video_mode().map(|v| {
            let s = v.size();
            (s.width, s.height)
        });
        if self.monitor.name == name && self.monitor.pixels == pixels {
            return;
        }
        let reported_mm = pixels.and_then(|p| editor::screen::reported_width_mm(name.as_deref(), p));
        self.monitor = Monitor { name, pixels, reported_mm };
        if std::env::var_os("DESIGNAPP_FPS").is_some() {
            eprintln!("Screen: {:?} {:?} px, states {:?} mm wide", self.monitor.name, self.monitor.pixels, self.monitor.reported_mm);
        }
        self.redraw();
    }

    /// The screen's width in mm: measured by the user, else as it states.
    pub fn screen_width_mm(&self) -> Option<f64> {
        self.settings.screen_widths.get(&self.monitor.key()).copied().or(self.monitor.reported_mm)
    }

    /// The screen's real pixels per mm (None: unknown).
    fn screen_px_per_mm(&self) -> Option<f64> {
        let (w, _) = self.monitor.pixels?;
        self.screen_width_mm().filter(|mm| *mm > 0.0).map(|mm| w as f64 / mm)
    }

    /// Window pixels per point at 100%, for the document now open.
    pub fn actual_scale(&self) -> f64 {
        let factor = self.scale_factor();
        let doc = &self.session.doc;
        if doc.unit().is_px() {
            // 1 document px = 1 real screen pixel.
            return doc.density().ppi() / 72.0 / factor;
        }
        editor::screen::actual_scale(self.screen_px_per_mm(), factor)
    }

    /// Keep the viewport's 100% up to date (before every picture).
    pub fn update_hundred(&mut self) {
        self.viewport.hundred = self.actual_scale();
    }

    /// Zoom to a percent (100 = actual size) around the canvas's middle.
    pub fn zoom_to(&mut self, percent: f64) {
        self.update_hundred();
        self.viewport.zoom_to(&self.session.doc, percent);
        self.update_overlay();
    }

    /// The zoom button's menu: a field with the zoom (type any %), Fit,
    /// Actual size, Zoom in/out and a few ready-made zooms.
    pub fn open_zoom_menu(&mut self, button: [f64; 4]) {
        let zoom = self.viewport.zoom_percent(&self.session.doc).map_or(String::new(), |z| format!("{z:.0}%"));
        let entries = self.zoom_entries();
        let at = (button[0], button[3] + 4.0);
        self.pages.menu = None;
        self.menu_title_open = None;
        self.main_menu = Some(ui::MainMenu::with_value(at, entries, self.window_size(), &zoom));
        self.redraw();
    }

    /// Enter in the zoom menu's field: zoom to what was typed (not
    /// understood: nothing happens, the menu closes).
    pub fn zoom_typed(&mut self, text: &str) {
        if let Some(p) = parse_percent(text) {
            self.zoom_to(p);
        }
    }

    /// View > Screen size…: a 100 mm line drawn as the screen is believed
    /// to be; the user measures it with a ruler and types its length.
    pub fn open_screen_size(&mut self) {
        let factor = self.scale_factor();
        let px_per_mm = editor::screen::actual_scale(self.screen_px_per_mm(), factor) * 72.0 / 25.4;
        // 100 mm, or shorter when that does not fit in the window.
        let room = self.window_size().0 - 80.0;
        let length = [100.0, 50.0, 20.0].into_iter().find(|l| l * px_per_mm <= room).unwrap_or(20.0);
        let line = length * px_per_mm;
        let measured = self.settings.screen_widths.contains_key(&self.monitor.key());
        let text = match self.screen_width_mm() {
            Some(mm) => tr!("screen-size-text", width = format!("{mm:.1}"), length = length),
            None => tr!("screen-size-unknown"),
        };
        let mut buttons = vec![tr!("button-apply"), tr!("button-cancel")];
        if measured {
            buttons.push(tr!("screen-size-forget"));
        }
        self.ask(&tr!("screen-size-title"), &text, &buttons, |app, choice| match choice {
            Some(0) => app.apply_screen_size(),
            Some(2) => {
                let key = app.monitor.key();
                app.settings.screen_widths.remove(&key);
                app.save_settings();
                app.update_overlay();
            }
            _ => {}
        });
        if let Some(m) = self.dialogs.message.as_mut() {
            m.measure = Some(ui::Measure { line, length, field: ui::TextField::new(format!("{length}")), label: tr!("screen-size-measures") });
        }
    }

    /// The length typed in the Screen size box: the screen is that much
    /// bigger or smaller than believed.
    fn apply_screen_size(&mut self) {
        let Some((typed, length)) = self.dialogs.last_measure.take() else { return };
        let Some(measured) = editor::input::parse_number(typed.trim().trim_end_matches("mm").trim()).filter(|v| *v > 0.0) else { return };
        let Some((w, _)) = self.monitor.pixels else { return };
        // Pixels per mm now (believed): the line (`length` mm) is `measured` mm.
        let factor = self.scale_factor();
        let now = editor::screen::actual_scale(self.screen_px_per_mm(), factor) * factor * 72.0 / 25.4;
        let real = now * length / measured;
        let width = w as f64 / real;
        let key = self.monitor.key();
        self.settings.screen_widths.insert(key, (width * 10.0).round() / 10.0);
        self.save_settings();
        self.update_overlay();
    }

    fn save_settings(&self) {
        if let Err(e) = self.settings.save() {
            eprintln!("Could not save the settings: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_zoom_takes_percent_signs_and_sums() {
        assert_eq!(parse_percent("150%"), Some(150.0));
        assert_eq!(parse_percent(" 75 % "), Some(75.0));
        assert_eq!(parse_percent("100*1.5"), Some(150.0));
        assert_eq!(parse_percent("0"), None);
        assert_eq!(parse_percent("big"), None);
    }
}
