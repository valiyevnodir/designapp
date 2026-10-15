//! The window. For now it only shows the first page, read-only.

use document::model::{Document, Object};
use document::units::Length;
use eframe::egui;

struct ViewerApp {
    doc: Document,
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
        Box::new(move |_cc| Ok(Box::new(ViewerApp { doc }))),
    )
}

impl eframe::App for ViewerApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let (response, painter) =
            ui.allocate_painter(ui.available_size(), egui::Sense::hover());
        let area = response.rect;
        painter.rect_filled(area, 0.0, egui::Color32::from_gray(90));

        let Some(page) = self.doc.pages.first() else {
            return;
        };
        let page_w = page.width.to_pt() as f32;
        let page_h = page.height.to_pt() as f32;

        // Fit the page into the window, keeping its proportions.
        let margin = 24.0;
        let scale = ((area.width() - 2.0 * margin) / page_w)
            .min((area.height() - 2.0 * margin) / page_h)
            .max(0.01);
        let size = egui::vec2(page_w * scale, page_h * scale);
        let page_rect = egui::Rect::from_center_size(area.center(), size);
        painter.rect_filled(page_rect, 0.0, egui::Color32::WHITE);

        let view = PageView { page_rect, scale };
        for object in &page.objects {
            match object {
                Object::Rect(r) => {
                    let color = egui::Color32::from_rgb(r.fill.r, r.fill.g, r.fill.b);
                    painter.rect_filled(view.rect(r.x, r.y, r.width, r.height), 0.0, color);
                }
            }
        }
    }
}
