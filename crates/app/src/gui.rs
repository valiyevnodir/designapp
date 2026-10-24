//! The window. For now it only shows the first page, read-only,
//! with zoom, pan and a status line for measuring.

use document::model::{Document, Object};
use document::units::Length;
use eframe::egui;

/// How strongly pinch / Ctrl+wheel zooming acts. Higher = faster.
const ZOOM_SPEED: f32 = 1.8;
/// How fast two-finger drag / wheel scrolling pans the page. Higher = faster.
const SCROLL_SPEED: f32 = 3.0;
/// Height of the status line at the bottom, in screen pixels.
const STATUS_HEIGHT: f32 = 24.0;

struct ViewerApp {
    doc: Document,
    /// Screen pixels per PDF point.
    scale: f32,
    /// How far the page center is moved from the canvas center.
    pan: egui::Vec2,
    fit_requested: bool,
}

/// Where the page sits on screen, and how many screen pixels one PDF point is.
/// The model and the screen both measure from the top-left with y pointing down.
/// Keep every model-to-screen conversion in this one place.
struct PageView {
    page_rect: egui::Rect,
    scale: f32,
}

impl PageView {
    fn rect(&self, x: Length, y: Length, w: Length, h: Length) -> egui::Rect {
        let left = self.page_rect.min.x + x.to_pt() as f32 * self.scale;
        let top = self.page_rect.min.y + y.to_pt() as f32 * self.scale;
        egui::Rect::from_min_size(
            egui::pos2(left, top),
            egui::vec2(w.to_pt() as f32 * self.scale, h.to_pt() as f32 * self.scale),
        )
    }

    /// Screen position to page position in mm (origin top-left, y down).
    fn screen_to_mm(&self, p: egui::Pos2) -> (f64, f64) {
        let x = (p.x - self.page_rect.min.x) / self.scale;
        let y = (p.y - self.page_rect.min.y) / self.scale;
        (
            Length::from_pt(x as f64).to_mm(),
            Length::from_pt(y as f64).to_mm(),
        )
    }
}

pub fn run(doc: Document) -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([900.0, 700.0])
            .with_title("DesignApp"),
        ..Default::default()
    };
    eframe::run_native(
        "DesignApp",
        options,
        Box::new(move |_cc| {
            Ok(Box::new(ViewerApp {
                doc,
                scale: 1.0,
                pan: egui::Vec2::ZERO,
                fit_requested: true,
            }))
        }),
    )
}

impl eframe::App for ViewerApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let (response, painter) =
            ui.allocate_painter(ui.available_size(), egui::Sense::click_and_drag());
        let area = response.rect;
        // The canvas is the window minus the status line at the bottom.
        let canvas = egui::Rect::from_min_max(
            area.min,
            egui::pos2(area.max.x, area.max.y - STATUS_HEIGHT),
        );
        painter.rect_filled(area, 0.0, egui::Color32::from_gray(90));
        let canvas_painter = painter.with_clip_rect(canvas);

        let Some(page) = self.doc.pages.first() else {
            return;
        };
        let page_w = page.width.to_pt() as f32;
        let page_h = page.height.to_pt() as f32;

        // Key 0: fit the whole page in the canvas.
        if ui.input(|i| i.key_pressed(egui::Key::Num0)) {
            self.fit_requested = true;
        }
        if self.fit_requested {
            let margin = 24.0;
            self.scale = ((canvas.width() - 2.0 * margin) / page_w)
                .min((canvas.height() - 2.0 * margin) / page_h)
                .max(0.01);
            self.pan = egui::Vec2::ZERO;
            self.fit_requested = false;
        }

        // Pan with middle-button drag, or Space + left-button drag.
        let space_down = ui.input(|i| i.key_down(egui::Key::Space));
        if response.dragged_by(egui::PointerButton::Middle)
            || (space_down && response.dragged_by(egui::PointerButton::Primary))
        {
            self.pan += response.drag_delta();
        }

        if response.hovered() {
            // Two-finger drag / mouse wheel: pan.
            self.pan += ui.input(|i| i.smooth_scroll_delta) * SCROLL_SPEED;

            // Pinch / Ctrl + wheel: zoom, keeping the point under the cursor fixed.
            let zoom = ui.input(|i| i.zoom_delta());
            if zoom != 1.0 {
                let old = self.scale;
                let new = (old * zoom.powf(ZOOM_SPEED)).clamp(0.1, 60.0);
                let pivot = response.hover_pos().unwrap_or(canvas.center());
                let center = canvas.center() + self.pan;
                let new_center = pivot - (pivot - center) * (new / old);
                self.pan = new_center - canvas.center();
                self.scale = new;
            }
        }

        // Draw the page and its objects.
        let size = egui::vec2(page_w * self.scale, page_h * self.scale);
        let page_rect = egui::Rect::from_center_size(canvas.center() + self.pan, size);
        canvas_painter.rect_filled(page_rect, 0.0, egui::Color32::WHITE);

        let view = PageView {
            page_rect,
            scale: self.scale,
        };
        for object in &page.objects {
            match object {
                Object::Rect(r) => {
                    let color = egui::Color32::from_rgb(r.fill.r, r.fill.g, r.fill.b);
                    canvas_painter.rect_filled(
                        view.rect(r.x, r.y, r.width, r.height),
                        0.0,
                        color,
                    );
                }
            }
        }

        // Status line.
        let position = match response.hover_pos() {
            Some(p) if canvas.contains(p) => {
                let (x, y) = view.screen_to_mm(p);
                format!("x {x:8.2} mm   y {y:8.2} mm")
            }
            _ => "x        -        y        -".to_string(),
        };
        let text = format!(
            "{position}   zoom {:.0}%   |   two-finger drag: pan   Ctrl+two-finger drag: zoom   0: fit page",
            self.scale * 100.0
        );
        let strip = egui::Rect::from_min_max(
            egui::pos2(area.min.x, area.max.y - STATUS_HEIGHT),
            area.max,
        );
        painter.rect_filled(strip, 0.0, egui::Color32::from_black_alpha(220));
        painter.text(
            egui::pos2(strip.min.x + 8.0, strip.center().y),
            egui::Align2::LEFT_CENTER,
            text,
            egui::FontId::monospace(13.0),
            egui::Color32::WHITE,
        );
    }
}
