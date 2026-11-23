//! Draws a toolbar-like row of widgets over a page (light and dark), to check
//! icons, text and tooltips. Run: cargo run -p ui --example bar_check -- out.ppm
use render::{Overlay, Renderer, View};
use ui::{icon, Button, Icon, Label, Theme, WidgetState, Widgets};

fn main() {
    let out = std::env::args().nth(1).expect("give an output file");
    let doc = document::model::Document::sample();
    let (w, h) = (700u16, 260u16);
    let mut pixels = Vec::new();
    for (row, theme) in [Theme::light(), Theme::dark()].into_iter().enumerate() {
        let y = 0.0;
        let tools = [Icon::MousePointer2, Icon::Square, Icon::Circle, Icon::Slash, Icon::Type, Icon::Undo2, Icon::Redo2, Icon::Check, Icon::TriangleAlert];
        let mut widgets = Widgets { bars: vec![([0.0, y, w as f64, y + 44.0], false), ([0.0, 102.0, w as f64, 130.0], true)], ..Widgets::default() };
        for (i, ic) in tools.into_iter().enumerate() {
            let x = 8.0 + i as f64 * 36.0;
            widgets.buttons.push(Button { id: i as u32, rect: [x, y + 6.0, x + 32.0, y + 38.0], icon: Some(icon(ic)), label: None, active: i == 1, tip: "Rectangle (R)".into() });
        }
        widgets.buttons.push(Button { id: 50, rect: [600.0, 6.0, 660.0, 38.0], icon: None, label: Some("61%".into()), active: false, tip: String::new() });
        widgets.labels.push(Label { x: 360.0, y: 14.0, text: "text — DesignApp".into(), dim: false });
        widgets.labels.push(Label { x: 10.0, y: 108.0, text: "x 37.26 mm   y 123.89 mm   page 1 of 4".into(), dim: true });
        let state = WidgetState { hot: Some((2, std::time::Instant::now() - std::time::Duration::from_secs(1))), ..WidgetState::default() };
        let overlay = Overlay { ui: widgets.draw(&theme, &state, (w as f64, 130.0)), ..Overlay::default() };
        let view = View::fit_box(w as f64, 130.0, [-297.6, 0.0, 297.6, 841.9]);
        let px = Renderer::new().render_document(&doc, 0, &overlay, view, 1.0, w, 130).to_vec();
        let _ = row;
        pixels.extend(px);
    }
    let mut ppm = format!("P6 {w} {h} 255\n").into_bytes();
    for p in pixels.chunks(4) {
        ppm.extend_from_slice(&p[..3]);
    }
    std::fs::write(out, ppm).unwrap();
}
