//! GTK4 window (replaces the egui window). Step 3.7a: draws the page and its
//! objects with GTK's Snapshot API, fit to the window, with a status line.

use document::model::{Document, Page};
use document::units::Length;
use gtk::graphene;
use gtk::prelude::*;
use gtk4 as gtk;

const IDLE_STATUS: &str = "x        -        y        -";

/// Where the page sits in the widget, and how many widget pixels one PDF point is.
/// The model and the screen both measure from the top-left with y pointing down.
/// Keep every model-to-screen conversion in this one place.
struct PageView {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    scale: f32,
}

impl PageView {
    /// Fit the page into a widget of the given size, keeping its proportions.
    fn fit(widget_w: f32, widget_h: f32, page: &Page) -> Self {
        let page_w = page.width.to_pt() as f32;
        let page_h = page.height.to_pt() as f32;
        let margin = 24.0;
        let scale = ((widget_w - 2.0 * margin) / page_w)
            .min((widget_h - 2.0 * margin) / page_h)
            .max(0.01);
        let width = page_w * scale;
        let height = page_h * scale;
        PageView {
            x: (widget_w - width) / 2.0,
            y: (widget_h - height) / 2.0,
            width,
            height,
            scale,
        }
    }

    fn page_rect(&self) -> graphene::Rect {
        graphene::Rect::new(self.x, self.y, self.width, self.height)
    }

    fn rect(&self, x: Length, y: Length, w: Length, h: Length) -> graphene::Rect {
        graphene::Rect::new(
            self.x + x.to_pt() as f32 * self.scale,
            self.y + y.to_pt() as f32 * self.scale,
            w.to_pt() as f32 * self.scale,
            h.to_pt() as f32 * self.scale,
        )
    }

    /// Widget position to page position in mm (origin top-left, y down).
    fn screen_to_mm(&self, px: f32, py: f32) -> (f64, f64) {
        let x = (px - self.x) / self.scale;
        let y = (py - self.y) / self.scale;
        (
            Length::from_pt(x as f64).to_mm(),
            Length::from_pt(y as f64).to_mm(),
        )
    }
}

mod canvas {
    use super::PageView;
    use document::model::Document;
    use gtk::prelude::*;
    use gtk::subclass::prelude::*;
    use gtk::glib;
    use gtk4 as gtk;

    mod imp {
        use crate::gtk_gui::PageView;
        use document::model::{Document, Object};
        use gtk::prelude::*;
        use gtk::subclass::prelude::*;
        use gtk::{gdk, glib, graphene};
        use gtk4 as gtk;
        use std::cell::RefCell;

        #[derive(Default)]
        pub struct Canvas {
            pub doc: RefCell<Option<Document>>,
        }

        #[glib::object_subclass]
        impl ObjectSubclass for Canvas {
            const NAME: &'static str = "DesignAppCanvas";
            type Type = super::Canvas;
            type ParentType = gtk::Widget;
        }

        impl ObjectImpl for Canvas {}

        impl WidgetImpl for Canvas {
            fn snapshot(&self, snapshot: &gtk::Snapshot) {
                let obj = self.obj();
                let w = WidgetExt::width(&*obj) as f32;
                let h = WidgetExt::height(&*obj) as f32;

                // Gray background.
                snapshot.append_color(
                    &gdk::RGBA::new(0.35, 0.35, 0.35, 1.0),
                    &graphene::Rect::new(0.0, 0.0, w, h),
                );

                let doc = self.doc.borrow();
                let Some(page) = doc.as_ref().and_then(|d| d.pages.first()) else {
                    return;
                };
                let view = PageView::fit(w, h, page);

                // The page, then its objects.
                snapshot.append_color(&gdk::RGBA::new(1.0, 1.0, 1.0, 1.0), &view.page_rect());
                for object in &page.objects {
                    match object {
                        Object::Rect(r) => {
                            let color = gdk::RGBA::new(
                                r.fill.r as f32 / 255.0,
                                r.fill.g as f32 / 255.0,
                                r.fill.b as f32 / 255.0,
                                1.0,
                            );
                            snapshot.append_color(
                                &color,
                                &view.rect(r.x, r.y, r.width, r.height),
                            );
                        }
                    }
                }
            }
        }
    }

    glib::wrapper! {
        pub struct Canvas(ObjectSubclass<imp::Canvas>)
            @extends gtk::Widget,
            @implements gtk::Buildable, gtk::ConstraintTarget;
    }

    impl Canvas {
        pub fn new(doc: Document) -> Self {
            let canvas: Self = glib::Object::new();
            canvas.imp().doc.replace(Some(doc));
            canvas
        }

        /// For a point in widget pixels: (x in mm, y in mm, zoom in percent).
        pub fn readout(&self, x: f64, y: f64) -> Option<(f64, f64, f64)> {
            let doc = self.imp().doc.borrow();
            let page = doc.as_ref()?.pages.first()?;
            let view = PageView::fit(WidgetExt::width(self) as f32, WidgetExt::height(self) as f32, page);
            let (mx, my) = view.screen_to_mm(x as f32, y as f32);
            Some((mx, my, view.scale as f64 * 100.0))
        }
    }
}

use canvas::Canvas;

pub fn run(doc: Document) {
    let app = gtk::Application::builder()
        .application_id("org.designapp.DesignApp")
        .build();
    app.connect_activate(move |app| build_ui(app, doc.clone()));
    // Pass no command-line arguments on to GTK; our own commands are handled in main.rs.
    let _ = app.run_with_args(&["designapp"]);
}

fn build_ui(app: &gtk::Application, doc: Document) {
    let canvas = Canvas::new(doc);
    canvas.set_hexpand(true);
    canvas.set_vexpand(true);

    let status = gtk::Label::builder()
        .label(IDLE_STATUS)
        .xalign(0.0)
        .margin_start(8)
        .margin_top(4)
        .margin_bottom(4)
        .build();
    status.add_css_class("monospace");

    let layout = gtk::Box::new(gtk::Orientation::Vertical, 0);
    layout.append(&canvas);
    layout.append(&status);

    // Mouse position readout.
    let motion = gtk::EventControllerMotion::new();
    {
        let weak = canvas.downgrade();
        let status = status.clone();
        motion.connect_motion(move |_, x, y| {
            if let Some(canvas) = weak.upgrade() {
                if let Some((mx, my, zoom)) = canvas.readout(x, y) {
                    status.set_text(&format!(
                        "x {mx:8.2} mm   y {my:8.2} mm   zoom {zoom:.0}%"
                    ));
                }
            }
        });
    }
    {
        let status = status.clone();
        motion.connect_leave(move |_| status.set_text(IDLE_STATUS));
    }
    canvas.add_controller(motion);

    let window = gtk::ApplicationWindow::builder()
        .application(app)
        .title("DesignApp")
        .default_width(900)
        .default_height(700)
        .child(&layout)
        .build();
    window.present();
}
