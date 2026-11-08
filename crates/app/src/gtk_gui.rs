//! GTK4 window. Draws the page and its objects with GTK's Snapshot API, with
//! zoom, pan, a status line for measuring, and a menu bar for file handling.

use document::file::{open_checked_from_path, save_to_path};
use document::load::{ContentStatus, Loaded};
use document::model::{Document, Page};
use document::units::Length;
use gtk::gdk;
use gtk::gio;
use gtk::graphene;
use gtk::prelude::*;
use gtk4 as gtk;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Zoom limits, in screen pixels per PDF point.
const MIN_SCALE: f32 = 0.05;
const MAX_SCALE: f32 = 60.0;
/// Pinch zoom strength. Higher = faster.
const PINCH_SPEED: f32 = 1.8;
/// Two-finger pan strength on a touchpad. Higher = faster.
const TOUCHPAD_PAN_SPEED: f32 = 3.0;
/// Pixels moved per notch of a mouse wheel.
const WHEEL_PAN_STEP: f32 = 60.0;
/// Ctrl + two-finger zoom strength on a touchpad. Higher = faster.
const TOUCHPAD_ZOOM_SPEED: f32 = 0.009;
/// Ctrl + mouse wheel zoom per notch (0.1 is about 10 %).
const WHEEL_ZOOM_STEP: f32 = 0.1;

/// Where the page sits in the widget, and how many widget pixels one PDF point is.
/// The model and the screen both measure from the top-left with y pointing down.
/// Keep every model-to-screen conversion in this one place.
pub(crate) struct PageView {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    scale: f32,
}

impl PageView {
    fn new(page: &Page, scale: f32, x: f32, y: f32) -> Self {
        PageView {
            x,
            y,
            width: page.width.to_pt() as f32 * scale,
            height: page.height.to_pt() as f32 * scale,
            scale,
        }
    }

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
        PageView::new(
            page,
            scale,
            (widget_w - width) / 2.0,
            (widget_h - height) / 2.0,
        )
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
    use super::{PageView, MAX_SCALE, MIN_SCALE};
    use document::model::Document;
    use gtk::glib;
    use gtk::prelude::*;
    use gtk::subclass::prelude::*;
    use gtk4 as gtk;

    mod imp {
        use document::model::{for_each_object, Document, ObjectKind};
        use gtk::prelude::*;
        use gtk::subclass::prelude::*;
        use gtk::{gdk, glib, graphene};
        use gtk4 as gtk;
        use std::cell::{Cell, RefCell};

        #[derive(Default)]
        pub struct Canvas {
            pub doc: RefCell<Option<Document>>,
            /// (scale, page left, page top) once the user has zoomed or panned.
            /// None means: fit the page to the window.
            pub user_view: Cell<Option<(f32, f32, f32)>>,
            pub page_index: Cell<usize>,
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

                let Some(view) = obj.view() else {
                    return;
                };
                let doc = self.doc.borrow();
                let Some(page) = doc.as_ref().and_then(|d| d.pages.get(self.page_index.get())) else {
                    return;
                };

                // Keep drawing inside the widget.
                snapshot.push_clip(&graphene::Rect::new(0.0, 0.0, w, h));

                // The page, then its objects.
                snapshot.append_color(&gdk::RGBA::new(1.0, 1.0, 1.0, 1.0), &view.page_rect());
                // Temporary until the Vello renderer (Step 5c): only filled rectangles
                // are drawn on screen; ellipses, paths and outlines appear in the PDF only.
                for_each_object(&page.objects, &mut |object| {
                    if let ObjectKind::Rect(r) = &object.kind {
                        if let Some(fill) = r.style.fill {
                            let color = gdk::RGBA::new(
                                fill.r as f32 / 255.0,
                                fill.g as f32 / 255.0,
                                fill.b as f32 / 255.0,
                                1.0,
                            );
                            snapshot.append_color(
                                &color,
                                &view.rect(r.x, r.y, r.width, r.height),
                            );
                        }
                    }
                });

                snapshot.pop();
            }
        }
    }

    impl Canvas {
        /// Number of pages in the document.
        pub(crate) fn page_count(&self) -> usize {
            self.imp()
                .doc
                .borrow()
                .as_ref()
                .map(|d| d.pages.len())
                .unwrap_or(0)
        }

        /// The page being shown, counting from 0.
        pub(crate) fn current_page(&self) -> usize {
            self.imp().page_index.get()
        }

        /// Text for the status line, for example "page 2 of 5".
        pub(crate) fn page_label(&self) -> String {
            match self.page_count() {
                0 => "no pages".to_string(),
                n => format!("page {} of {}", self.current_page() + 1, n),
            }
        }

        /// Show another page. A number that is too small or too large is moved to
        /// the first or last page. The page is fitted to the window again.
        pub(crate) fn show_page(&self, target: i64) {
            let count = self.page_count();
            if count == 0 {
                return;
            }
            let index = target.clamp(0, count as i64 - 1) as usize;
            self.imp().page_index.set(index);
            self.imp().user_view.set(None);
            self.queue_draw();
        }
    }

    glib::wrapper! {
        pub struct Canvas(ObjectSubclass<imp::Canvas>)
            @extends gtk::Widget,
            @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
    }

    impl Canvas {
        pub fn new(doc: Document) -> Self {
            let canvas: Self = glib::Object::new();
            canvas.imp().doc.replace(Some(doc));
            canvas
        }

        /// A copy of the document being shown.
        pub(crate) fn document(&self) -> Option<Document> {
            self.imp().doc.borrow().clone()
        }

        /// Show a different document, fit to the window.
        pub(crate) fn set_document(&self, doc: Document) {
            self.imp().doc.replace(Some(doc)); self.imp().page_index.set(0);
            self.imp().user_view.set(None);
            self.queue_draw();
        }

        /// Size of the canvas widget in pixels.
        pub(crate) fn canvas_size(&self) -> (f32, f32) {
            (
                WidgetExt::width(self) as f32,
                WidgetExt::height(self) as f32,
            )
        }

        /// The current view: the user's zoom/pan, or the page fit to the window.
        pub(crate) fn view(&self) -> Option<PageView> {
            let doc = self.imp().doc.borrow();
            let page = doc.as_ref()?.pages.get(self.imp().page_index.get())?;
            let (w, h) = self.canvas_size();
            Some(match self.imp().user_view.get() {
                Some((scale, x, y)) => PageView::new(page, scale, x, y),
                None => PageView::fit(w, h, page),
            })
        }

        /// Fit the whole page into the window again.
        pub(crate) fn fit_page(&self) {
            self.imp().user_view.set(None);
            self.queue_draw();
        }

        /// Zoom by `factor`, keeping the point (px, py) under the same spot.
        pub(crate) fn zoom_at(&self, factor: f32, px: f32, py: f32) {
            let Some(v) = self.view() else {
                return;
            };
            let new_scale = (v.scale * factor).clamp(MIN_SCALE, MAX_SCALE);
            let ratio = new_scale / v.scale;
            let x = px - (px - v.x) * ratio;
            let y = py - (py - v.y) * ratio;
            self.imp().user_view.set(Some((new_scale, x, y)));
            self.queue_draw();
        }

        /// Move the page's top-left corner to (x, y), keeping the zoom.
        pub(crate) fn move_view_to(&self, x: f32, y: f32) {
            let Some(v) = self.view() else {
                return;
            };
            self.imp().user_view.set(Some((v.scale, x, y)));
            self.queue_draw();
        }

        /// For a point in widget pixels: its position on the page in mm.
        pub(crate) fn readout(&self, x: f64, y: f64) -> Option<(f64, f64)> {
            Some(self.view()?.screen_to_mm(x as f32, y as f32))
        }

        pub(crate) fn zoom_percent(&self) -> Option<f64> {
            Some(self.view()?.scale as f64 * 100.0)
        }
    }
}

use canvas::Canvas;

// ---------------------------------------------------------------------------
// File handling and menu bar
// ---------------------------------------------------------------------------

/// A new, empty document: one A4 page.
fn blank_document() -> Document {
    let mut doc = Document::new();
    doc.add_page(Length::from_mm(210.0), Length::from_mm(297.0));
    doc
}

fn window_title(path: Option<&Path>) -> String {
    let name = path
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Untitled".to_string());
    format!("{name} \u{2014} DesignApp")
}

fn show_error(window: &gtk::ApplicationWindow, message: &str, detail: &str) {
    let dialog = gtk::AlertDialog::builder()
        .message(message)
        .detail(detail)
        .modal(true)
        .build();
    dialog.show(Some(window));
}

/// A file dialog that lists PDF files, starting in the current file's folder.
fn pdf_dialog(title: &str, current: Option<&Path>) -> gtk::FileDialog {
    let filter = gtk::FileFilter::new();
    filter.set_name(Some("PDF files"));
    filter.add_suffix("pdf");
    let filters = gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&filter);

    let dialog = gtk::FileDialog::new();
    dialog.set_title(title);
    dialog.set_modal(true);
    dialog.set_filters(Some(&filters));
    dialog.set_default_filter(Some(&filter));
    if let Some(dir) = current.and_then(|p| p.parent()) {
        dialog.set_initial_folder(Some(&gio::File::for_path(dir)));
    }
    dialog
}

/// Everything the menu actions need, bundled so it is easy to hand around.
#[derive(Clone)]
struct Shell {
    window: gtk::ApplicationWindow,
    canvas: Canvas,
    /// Where the current document is saved. None = never saved ("Untitled").
    path: Rc<RefCell<Option<PathBuf>>>,
    /// Redraws the status line.
    refresh: Rc<dyn Fn()>,
}

impl Shell {
    fn set_path(&self, path: Option<PathBuf>) {
        let title = window_title(path.as_deref());
        self.window.set_title(Some(title.as_str()));
        *self.path.borrow_mut() = path;
    }

    fn new_document(&self) {
        self.canvas.set_document(blank_document());
        self.set_path(None);
        (self.refresh)();
    }

    fn open(&self) {
        let dialog = pdf_dialog("Open", self.path.borrow().as_deref());
        let shell = self.clone();
        dialog.open(Some(&self.window), gio::Cancellable::NONE, move |result| {
            // An error here means the dialog was cancelled.
            let Ok(file) = result else { return };
            let Some(path) = file.path() else { return };
            match open_checked_from_path(&path) {
                Ok(loaded) => {
                    shell.open_loaded(path, loaded);
                }
                Err(e) => show_error(&shell.window, "Could not open the file", &e.to_string()),
            }
        });
    }

    fn save(&self) {
        let path = self.path.borrow().clone();
        match path {
            Some(p) => self.write_to(p),
            None => self.save_as(),
        }
    }

    fn save_as(&self) {
        let dialog = pdf_dialog("Save As", self.path.borrow().as_deref());
        let suggested = self
            .path
            .borrow()
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "untitled.pdf".to_string());
        dialog.set_initial_name(Some(suggested.as_str()));
        let shell = self.clone();
        dialog.save(Some(&self.window), gio::Cancellable::NONE, move |result| {
            let Ok(file) = result else { return };
            let Some(mut path) = file.path() else { return };
            if path.extension().is_none() {
                path.set_extension("pdf");
                // The dialog did not ask about overwriting this name, so refuse here.
                if path.exists() {
                    show_error(
                        &shell.window,
                        "Could not save the file",
                        &format!(
                            "{} already exists. Please choose a different name.",
                            path.display()
                        ),
                    );
                    return;
                }
            }
            shell.write_to(path);
        });
    }

    fn write_to(&self, path: PathBuf) {
        let Some(doc) = self.canvas.document() else {
            return;
        };
        match save_to_path(&doc, &path) {
            Ok(()) => self.set_path(Some(path)),
            Err(e) => show_error(&self.window, "Could not save the file", &e.to_string()),
        }
    }
}

/// Register a menu action with a keyboard shortcut.
fn add_action(app: &gtk::Application, name: &str, accel: &str, f: impl Fn() + 'static) {
    let action = gio::SimpleAction::new(name, None);
    action.connect_activate(move |_, _| f());
    app.add_action(&action);
    app.set_accels_for_action(&format!("app.{name}"), &[accel]);
}

fn build_menu_bar() -> gio::Menu {
    let main_section = gio::Menu::new();
    main_section.append(Some("_New"), Some("app.new"));
    main_section.append(Some("_Open\u{2026}"), Some("app.open"));
    main_section.append(Some("_Save"), Some("app.save"));
    main_section.append(Some("Save _As\u{2026}"), Some("app.save-as"));

    let quit_section = gio::Menu::new();
    quit_section.append(Some("_Quit"), Some("app.quit"));

    let file_menu = gio::Menu::new();
    file_menu.append_section(None, &main_section);
    file_menu.append_section(None, &quit_section);

    let menubar = gio::Menu::new();
    menubar.append_submenu(Some("_File"), &file_menu);
    let view_pages = gio::Menu::new();
    view_pages.append(Some("_Previous page"), Some("app.prev-page"));
    view_pages.append(Some("_Next page"), Some("app.next-page"));
    view_pages.append(Some("_First page"), Some("app.first-page"));
    view_pages.append(Some("_Last page"), Some("app.last-page"));
    let view_zoom = gio::Menu::new();
    view_zoom.append(Some("_Fit page"), Some("app.fit-page"));
    let view_menu = gio::Menu::new();
    view_menu.append_section(None, &view_pages);
    view_menu.append_section(None, &view_zoom);
    menubar.append_submenu(Some("_View"), &view_menu);
    menubar
}

// ---------------------------------------------------------------------------
// The window
// ---------------------------------------------------------------------------

pub fn run(doc: Document, path: Option<PathBuf>) {
    let app = gtk::Application::builder()
        .application_id("org.designapp.DesignApp")
        .build();
    app.connect_activate(move |app| build_ui(app, doc.clone(), path.clone()));
    // Pass no command-line arguments on to GTK; our own commands are handled in main.rs.
    let _ = app.run_with_args(&["designapp"]);
}

/// The point that zoom should keep fixed: the mouse pointer, or the canvas center.
fn anchor(pointer: &Cell<Option<(f64, f64)>>, canvas: &Canvas) -> (f32, f32) {
    match pointer.get() {
        Some((x, y)) => (x as f32, y as f32),
        None => {
            let (w, h) = canvas.canvas_size();
            (w / 2.0, h / 2.0)
        }
    }
}

fn build_ui(app: &gtk::Application, doc: Document, path: Option<PathBuf>) {
    let canvas = Canvas::new(doc);
    canvas.set_hexpand(true);
    canvas.set_vexpand(true);

    let status = gtk::Label::builder()
        .label("x        -        y        -    zoom -")
        .xalign(0.0)
        .margin_start(8)
        .margin_top(4)
        .margin_bottom(4)
        .build();
    status.add_css_class("monospace");

    let layout = gtk::Box::new(gtk::Orientation::Vertical, 0);
    layout.append(&gtk::PopoverMenuBar::from_model(Some(&build_menu_bar())));
    layout.append(&canvas);
    layout.append(&status);

    // Shared state for the controllers below.
    let pointer: Rc<Cell<Option<(f64, f64)>>> = Rc::new(Cell::new(None));
    let space_down: Rc<Cell<bool>> = Rc::new(Cell::new(false));

    // Refreshes the status line from the pointer position and the current view.
    let update_status: Rc<dyn Fn()> = {
        let canvas = canvas.clone();
        let status = status.clone();
        let pointer = pointer.clone();
        Rc::new(move || {
            let zoom = canvas.zoom_percent().unwrap_or(0.0);
            let page = canvas.page_label();
            match pointer.get().and_then(|(x, y)| canvas.readout(x, y)) {
                Some((mx, my)) => status.set_text(&format!(
                    "x {mx:8.2} mm   y {my:8.2} mm   zoom {zoom:.0}%   {page}"
                )),
                None => status.set_text(&format!(
                    "x        -        y        -    zoom {zoom:.0}%   {page}"
                )),
            }
        })
    };

    // Mouse position.
    let motion = gtk::EventControllerMotion::new();
    {
        let pointer = pointer.clone();
        let update = update_status.clone();
        motion.connect_motion(move |_, x, y| {
            pointer.set(Some((x, y)));
            update();
        });
    }
    {
        let pointer = pointer.clone();
        let update = update_status.clone();
        motion.connect_leave(move |_| {
            pointer.set(None);
            update();
        });
    }
    canvas.add_controller(motion);

    // Pinch: zoom around the center of the fingers. GTK reports the scale
    // relative to the start of the gesture, so apply only the change since the
    // previous report.
    let pinch = gtk::GestureZoom::new();
    let last_scale = Rc::new(Cell::new(1.0_f64));
    {
        let last = last_scale.clone();
        pinch.connect_begin(move |_, _| last.set(1.0));
    }
    {
        let last = last_scale.clone();
        pinch.connect_end(move |_, _| last.set(1.0));
    }
    {
        let canvas = canvas.clone();
        let pointer = pointer.clone();
        let update = update_status.clone();
        let last = last_scale.clone();
        pinch.connect_scale_changed(move |gesture, scale| {
            let step = scale / last.get();
            last.set(scale);
            if !step.is_finite() || step <= 0.0 {
                return;
            }
            let (px, py) = match gesture.bounding_box_center() {
                Some((x, y)) => (x as f32, y as f32),
                None => anchor(&pointer, &canvas),
            };
            canvas.zoom_at((step as f32).powf(PINCH_SPEED), px, py);
            update();
        });
    }
    canvas.add_controller(pinch);

    // Two-finger drag / mouse wheel pans; with Ctrl held it zooms.
    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
    {
        let canvas = canvas.clone();
        let pointer = pointer.clone();
        let update = update_status.clone();
        scroll.connect_scroll(move |ctrl, dx, dy| {
            let wheel = ctrl.unit() == gdk::ScrollUnit::Wheel;
            let ctrl_held = ctrl
                .current_event_state()
                .contains(gdk::ModifierType::CONTROL_MASK);
            if ctrl_held {
                let k = if wheel {
                    WHEEL_ZOOM_STEP
                } else {
                    TOUCHPAD_ZOOM_SPEED
                };
                let factor = (-(dy as f32) * k).exp();
                let (px, py) = anchor(&pointer, &canvas);
                canvas.zoom_at(factor, px, py);
            } else if let Some(v) = canvas.view() {
                let speed = if wheel {
                    WHEEL_PAN_STEP
                } else {
                    TOUCHPAD_PAN_SPEED
                };
                canvas.move_view_to(v.x - dx as f32 * speed, v.y - dy as f32 * speed);
            }
            update();
            gtk::glib::Propagation::Stop
        });
    }
    canvas.add_controller(scroll);

    // Middle-button drag, or Space + left-button drag, pans.
    let drag = gtk::GestureDrag::builder().button(0).build();
    let drag_origin: Rc<Cell<(f32, f32)>> = Rc::new(Cell::new((0.0, 0.0)));
    {
        let canvas = canvas.clone();
        let origin = drag_origin.clone();
        drag.connect_drag_begin(move |_, _, _| {
            if let Some(v) = canvas.view() {
                origin.set((v.x, v.y));
            }
        });
    }
    {
        let canvas = canvas.clone();
        let origin = drag_origin.clone();
        let space = space_down.clone();
        let update = update_status.clone();
        drag.connect_drag_update(move |gesture, dx, dy| {
            let button = gesture.current_button();
            if button == 2 || (button == 1 && space.get()) {
                let (ox, oy) = origin.get();
                canvas.move_view_to(ox + dx as f32, oy + dy as f32);
                update();
            }
        });
    }
    canvas.add_controller(drag);

    let window = gtk::ApplicationWindow::builder()
        .application(app)
        .title("DesignApp")
        .default_width(900)
        .default_height(700)
        .child(&layout)
        .build();

    // File menu and its keyboard shortcuts.
    let shell = Shell {
        window: window.clone(),
        canvas: canvas.clone(),
        path: Rc::new(RefCell::new(None)),
        refresh: update_status.clone(),
    };
    shell.set_path(path);
    {
        let s = shell.clone();
        add_action(app, "new", "<Control>n", move || s.new_document());
    }
    {
        let s = shell.clone();
        add_action(app, "open", "<Control>o", move || s.open());
    }
    {
        let s = shell.clone();
        add_action(app, "save", "<Control>s", move || s.save());
    }
    {
        let s = shell.clone();
        add_action(app, "save-as", "<Control><Shift>s", move || s.save_as());
    }
    {
        let a = app.clone();
        add_action(app, "quit", "<Control>q", move || a.quit());
    }

    // View menu: moving between pages, and fitting the page.
    {
        let s = shell.clone();
        add_action(app, "prev-page", "Page_Up", move || s.step_page(-1));
    }
    {
        let s = shell.clone();
        add_action(app, "next-page", "Page_Down", move || s.step_page(1));
    }
    {
        let s = shell.clone();
        add_action(app, "first-page", "Home", move || s.go_to_page(0));
    }
    {
        let s = shell.clone();
        add_action(app, "last-page", "End", move || s.go_to_page(i64::MAX));
    }
    {
        let s = shell.clone();
        add_action(app, "fit-page", "<Control>0", move || s.fit_page());
    }

    // Keyboard: Space is remembered (for Space + drag); 0 fits the page.
    let keys = gtk::EventControllerKey::new();
    {
        let canvas = canvas.clone();
        let space = space_down.clone();
        let update = update_status.clone();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::space {
                space.set(true);
                gtk::glib::Propagation::Stop
            } else if key == gdk::Key::_0 || key == gdk::Key::KP_0 {
                canvas.fit_page();
                update();
                gtk::glib::Propagation::Stop
            } else {
                gtk::glib::Propagation::Proceed
            }
        });
    }
    {
        let space = space_down.clone();
        keys.connect_key_released(move |_, key, _, _| {
            if key == gdk::Key::space {
                space.set(false);
            }
        });
    }
    window.add_controller(keys);

    window.present();
    update_status();
}

impl Shell {
    /// Show a document that was just read from `path`. If another program changed
    /// the pages after DesignApp saved them, ask first.
    fn open_loaded(&self, path: PathBuf, loaded: Loaded) {
        if loaded.status == ContentStatus::Unchanged {
            self.show_loaded(path, loaded.document);
            return;
        }
        let dialog = gtk::AlertDialog::builder()
            .message("This file was changed in another program")
            .detail(
                "The pages of this PDF were changed after DesignApp saved it. \
                 DesignApp can open the version it saved, but the changes made in \
                 the other program will not be shown, and they will be lost if you \
                 save over this file.",
            )
            .modal(true)
            .build();
        let labels: &[&str] = &["Do not open", "Open saved version"];
        dialog.set_buttons(labels);
        dialog.set_cancel_button(0);
        dialog.set_default_button(0);
        let shell = self.clone();
        let document = loaded.document;
        dialog.choose(Some(&self.window), gio::Cancellable::NONE, move |result| {
            if let Ok(1) = result {
                shell.show_loaded(path, document);
            }
        });
    }

    fn show_loaded(&self, path: PathBuf, doc: Document) {
        self.canvas.set_document(doc);
        self.set_path(Some(path));
        (self.refresh)();
    }
}

impl Shell {
    /// Go forward or back by some pages.
    fn step_page(&self, delta: i64) {
        self.canvas
            .show_page(self.canvas.current_page() as i64 + delta);
        (self.refresh)();
    }

    /// Go to a given page (counting from 0).
    fn go_to_page(&self, page: i64) {
        self.canvas.show_page(page);
        (self.refresh)();
    }

    fn fit_page(&self) {
        self.canvas.fit_page();
        (self.refresh)();
    }
}
