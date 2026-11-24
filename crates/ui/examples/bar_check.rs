//! Draws a toolbar-like row of widgets over a page (light and dark), to check
//! icons, text and tooltips. Run: cargo run -p ui --example bar_check -- out.ppm
use render::{Overlay, Renderer, View};
use ui::{icon, Button, Icon, Label, TextField, Theme, WidgetState, Widgets};

fn main() {
    let out = std::env::args().nth(1).expect("give an output file");
    let doc = document::model::Document::sample();
    let (w, h) = (700u16, 400u16);
    let mut pixels = Vec::new();
    for (row, theme) in [Theme::light(), Theme::dark()].into_iter().enumerate() {
        let y = 0.0;
        let tools = [Icon::MousePointer2, Icon::Square, Icon::Circle, Icon::Slash, Icon::Type, Icon::Undo2, Icon::Redo2, Icon::Check, Icon::TriangleAlert];
        let mut widgets = Widgets { bars: vec![([0.0, y, w as f64, y + 44.0], false)], ..Widgets::default() };
        // A guide's position box with two fields (the first has the keyboard).
        widgets.popups.push([380.0, 80.0, 584.0, 156.0]);
        let mut typed = TextField::new("105");
        typed.insert("105+2");
        for (i, (label, field)) in [("Position", typed), ("Angle", TextField::new("90"))].into_iter().enumerate() {
            let top = 88.0 + i as f64 * 30.0 + 2.0;
            widgets.labels.push(Label { x: 388.0, y: top + 4.0, text: label.into(), dim: false });
            widgets.labels.push(Label { x: 552.0, y: top + 4.0, text: if i == 0 { "mm".into() } else { "\u{00B0}".into() }, dim: true });
            widgets.fields.push(([450.0, top, 546.0, top + 26.0], field, i == 0));
        }
        for (i, ic) in tools.into_iter().enumerate() {
            let x = 8.0 + i as f64 * 36.0;
            widgets.buttons.push(Button { id: i as u32, rect: [x, y + 6.0, x + 32.0, y + 38.0], icon: Some(icon(ic)), label: None, active: i == 1, tip: "Rectangle (R)".into() });
        }
        widgets.buttons.push(Button { id: 50, rect: [600.0, 6.0, 660.0, 38.0], icon: None, label: Some("61%".into()), active: false, tip: String::new() });
        widgets.labels.push(Label { x: 360.0, y: 14.0, text: "text — DesignApp".into(), dim: false });
        let state = WidgetState { hot: Some((2, std::time::Instant::now() - std::time::Duration::from_secs(1))), ..WidgetState::default() };
        let overlay = Overlay {
            ui: widgets.draw(&theme, &state, (w as f64, 200.0)),
            rulers: true,
            ruler_top: 44.0,
            ruler_colors: Some((theme.bar, theme.dim)),
            pointer: Some((300.0, 120.0)),
            ..Overlay::default()
        };
        let view = View::fit_box(w as f64, 200.0, [-297.6, -60.0, 297.6, 841.9]);
        let px = Renderer::new().render_document(&doc, 0, &overlay, view, 1.0, w, 200).to_vec();
        let _ = row;
        pixels.extend(px);
    }
    let mut ppm = format!("P6 {w} {h} 255\n").into_bytes();
    for p in pixels.chunks(4) {
        ppm.extend_from_slice(&p[..3]);
    }
    std::fs::write(out, ppm).unwrap();
}
