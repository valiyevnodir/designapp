//! The window. For now it only shows the first page, read-only.

use document::model::Document;
use eframe::egui;

struct ViewerApp {
    doc: Document,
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
    }
}
