//! The window. For now it only shows the first page, read-only,
//! with zoom, pan and a status line for measuring.

use document::model::{Document, Object};
use document::units::Length;
use eframe::egui;

struct ViewerApp {
    doc: Document,
    /// Screen pixels per PDF point.
    scale: f32,
    /// How far the page center is moved from the window center.
    pan: egui::Vec2,
    fit_requested: bool,
}

/// Where the page sits on screen, and how many screen pixels one PDF point is.
/// This is the only place that converts model coordinates (origin bottom-left,
/// y up) to screen coordinates (origin top-left, y down).
struct PageView {
    page_rect: egui::Rect,
    scale: f32,
}

impl PageView {
    fn rect(&self, x: Length, y: Length, w: Length, h: Length) -> egui::Rect {
        let left = self.page_rect.min.x + x.to_pt() as f32 * self.scale;
        let bottom = self.page_rect.max.y - y.to_pt() as f32 * self.scale;
        let width = w.to_pt() as f32 * self.scale;
        let height = h.to_pt() as f32 * self.scale;
        egui::Rect::from_min_size(
            egui::pos2(left, bottom - height),
            egui::vec2(width, height),
        )
    }

    /// Screen position to page position in mm (origin bottom-left, y up).
    fn screen_to_mm(&self, p: egui::Pos2) -> (f64, f64) {
        let x = (p.x - self.page_rect.min.x) / self.scale;
        let y = (self.page_rect.max.y - p.y) / self.scale;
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
        painter.rect_filled(area, 0.0, egui::Color32::from_gray(90));

        let Some(page) = self.doc.pages.first() else {
            return;
        };
        let page_w = page.width.to_pt() as f32;
        let page_h = page.height.to_pt() as f32;

        // Key 0: fit the whole page in the window.
        if ui.input(|i| i.key_pressed(egui::Key::Num0)) {
            self.fit_requested = true;
        }
        if self.fit_requested {
            let margin = 24.0;
            self.scale = ((area.width() - 2.0 * margin) / page_w)
                .min((area.height() - 2.0 * margin) / page_h)
                .max(0.01);
            self.pan = egui::Vec2::ZERO;
            self.fit_requested = false;
        }

        // Pan: middle-button drag, or Space + left-button drag.
        let space_down = ui.input(|i| i.key_down(egui::Key::Space));
        if response.dragged_by(egui::PointerButton::Middle)
            || (space_down && response.dragged_by(egui::PointerButton::Primary))
        {
            self.pan += response.drag_delta();
        }

        // Zoom with the mouse wheel, keeping the point under the cursor fixed.
        if response.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0.0 {
                if let Some(cursor) = response.hover_pos() {
                    let old = self.scale;
                    let new = (old * (scroll * 0.002).exp()).clamp(0.1, 60.0);
                    let center = area.center() + self.pan;
                    let new_center = cursor - (cursor - center) * (new / old);
                    self.pan = new_center - area.center();
                    self.scale = new;
                }
            }
        }

        // Draw the page and its objects.
        let size = egui::vec2(page_w * self.scale, page_h * self.scale);
        let page_rect = egui::Rect::from_center_size(area.center() + self.pan, size);
        painter.rect_filled(page_rect, 0.0, egui::Color32::WHITE);

        let view = PageView {
            page_rect,
            scale: self.scale,
        };
        for object in &page.objects {
            match object {
                Object::Rect(r) => {
                    let color = egui::Color32::from_rgb(r.fill.r, r.fill.g, r.fill.b);
                    painter.rect_filled(view.rect(r.x, r.y, r.width, r.height), 0.0, color);
                }
            }
        }

        // Status line.
        let position = match response.hover_pos() {
            Some(p) => {
                let (x, y) = view.screen_to_mm(p);
                format!("x {x:8.2} mm   y {y:8.2} mm")
            }
            None => "x        -        y        -".to_string(),
        };
        let text = format!(
            "{position}   zoom {:.0}%   |   wheel: zoom   middle-drag or Space+drag: pan   0: fit page",
            self.scale * 100.0
        );
        let strip = egui::Rect::from_min_max(
            egui::pos2(area.min.x, area.max.y - 24.0),
            area.max,
        );
        painter.rect_filled(strip, 0.0, egui::Color32::from_black_alpha(190));
        painter.text(
            egui::pos2(strip.min.x + 8.0, strip.center().y),
            egui::Align2::LEFT_CENTER,
            text,
            egui::FontId::monospace(13.0),
            egui::Color32::WHITE,
        );
    }
}
