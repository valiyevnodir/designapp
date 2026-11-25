//! GTK4 window: a thin frame around the pure-Rust parts. The renderer (crate
//! `render`) draws the page into pixels, which GTK only shows; the open document,
//! its library file and auto-saving live in crate `editor`. GTK provides the
//! window, the left panel, menus, dialogs, timers and input.

use document::file::save_to_path;
use document::model::Document;
use document::units::Length;
use crate::panel::{Edit, Field, Panel};
use crate::text_panel;
use document::units::Unit;
use editor::draw::{DrawTool, Keys, Shape};
use editor::input::{parse_hex_color, parse_length};
use editor::props::{self, Change, LayoutChange};

/// An item sliding to its new place: how far it started from it (points), and when.
type Slide = ((f64, f64), std::time::Instant);

/// A guide being placed from a ruler or moved.
struct GuideDrag {
    /// The guide being moved (its page and place in the list); None = a new one.
    existing: Option<(usize, usize)>,
    vertical: bool,
    /// Across the whole spread (Ctrl while placing a new guide).
    spread: bool,
    /// The page it goes on, and where (page position).
    page: usize,
    at: Length,
    /// Over a ruler: letting go deletes it (or places nothing).
    over_ruler: bool,
    /// A diagonal guide: its line now (through the held point).
    slant: Option<document::model::Slant>,
    /// From the mouse to the point of the line it holds (points), so the
    /// line does not jump to the mouse when grabbed.
    grab: (f64, f64),
}

impl GuideDrag {
    /// The guide as it is now.
    fn guide(&self) -> document::model::Guide {
        document::model::Guide { vertical: self.vertical, at: self.at, spread: self.spread, slant: self.slant }
    }
}

/// Which sizing list was changed in the panel.
enum EditKind {
    Width,
    Other,
}
use editor::select::SelectTool;
use editor::snap::RefPoint;
use editor::session::{self, Opened, SaveProblem, SaveState, Session};
use editor::settings::{self, Settings};
use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use gtk4 as gtk;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

/// Zoom limits, in window pixels per PDF point.
const MIN_SCALE: f64 = 0.05;
const MAX_SCALE: f64 = 60.0;
/// Pinch zoom strength. Higher = faster.
const PINCH_SPEED: f64 = 1.8;
/// Two-finger pan strength on a touchpad. Higher = faster.
const TOUCHPAD_PAN_SPEED: f64 = 3.0;
/// Pixels moved per notch of a mouse wheel.
const WHEEL_PAN_STEP: f64 = 60.0;
/// Ctrl + two-finger zoom strength on a touchpad. Higher = faster.
const TOUCHPAD_ZOOM_SPEED: f64 = 0.009;
/// Ctrl + mouse wheel zoom per notch (0.1 is about 10 %).
const WHEEL_ZOOM_STEP: f64 = 0.1;
/// Auto-save waits this long after the last change, so a quick series of
/// changes becomes one save.
const SAVE_DELAY: Duration = Duration::from_secs(1);
/// Items making room in an auto layout frame slide there in this long.
const SLIDE_TIME: Duration = Duration::from_millis(150);
/// After a failed save, try again this often.
const RETRY_DELAY: Duration = Duration::from_secs(5);
/// How often to check that the saved file is still there and unchanged.
const DISK_CHECK_INTERVAL: Duration = Duration::from_secs(2);
/// Width of the left panel, in window pixels.
const PANEL_WIDTH: i32 = 180;
/// A click this close (window pixels) to a shape's outline still hits it.
const HIT_TOLERANCE_PX: f64 = 4.0;
/// The mouse must move this far (window pixels) before a click becomes a drag.
const DRAG_THRESHOLD_PX: f64 = 3.0;
/// Edge scrolling: holding something this close to the canvas edge (window
/// pixels) scrolls the view: slowly at the start of the zone, faster deeper
/// in it (on a curve), fastest at the edge and beyond (pixels per second).
const EDGE_ZONE_PX: f64 = 56.0;
const EDGE_SPEED_MIN: f64 = 60.0;
const EDGE_SPEED_MAX: f64 = 1800.0;
/// Snapping catches lines this close: whichever is larger, in window pixels or mm.
const SNAP_DISTANCE_PX: f64 = 6.0;
const SNAP_DISTANCE_MM: f64 = 1.0;

mod canvas {
    use super::{MAX_SCALE, MIN_SCALE};
    use editor::session::Session;
    use gtk::glib;
    use gtk::prelude::*;
    use gtk::subclass::prelude::*;
    use gtk4 as gtk;
    use render::View;
    use std::cell::RefCell;
    use std::rc::Rc;

    mod imp {
        use editor::session::Session;
        use gtk::prelude::*;
        use gtk::subclass::prelude::*;
        use gtk::{gdk, glib, graphene};
        use gtk4 as gtk;
        use render::{Overlay, Renderer, View};
        use std::cell::{Cell, RefCell};
        use std::rc::Rc;

        #[derive(Default)]
        pub struct Canvas {
            /// The open document (shared with the rest of the window).
            pub session: RefCell<Option<Rc<RefCell<Session>>>>,
            /// The user's zoom and pan, in canvas positions (all pages, see
            /// `document::pages::canvas_positions`). None means: fit the
            /// current page (or its spread) to the window.
            pub user_view: Cell<Option<View>>,
            pub page_index: Cell<usize>,
            pub renderer: RefCell<Renderer>,
            /// Selection marks drawn over the page.
            pub overlay: RefCell<Overlay>,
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
                let w = WidgetExt::width(&*obj) as f64;
                let h = WidgetExt::height(&*obj) as f64;
                let Some(view) = obj.canvas_view() else {
                    return;
                };
                let shared = self.session.borrow();
                let Some(session) = shared.as_ref().map(|s| s.borrow()) else {
                    return;
                };
                if session.doc.pages.is_empty() {
                    return;
                }

                // Real screen pixels per window pixel (for example 1.25 or 2 on
                // high-resolution screens), so the picture is sharp.
                let factor = obj
                    .native()
                    .and_then(|n| n.surface())
                    .map(|s| s.scale())
                    .filter(|f| *f > 0.0)
                    .unwrap_or(1.0);
                let real_w = (w * factor).ceil().clamp(0.0, u16::MAX as f64) as u16;
                let real_h = (h * factor).ceil().clamp(0.0, u16::MAX as f64) as u16;
                if real_w == 0 || real_h == 0 {
                    return;
                }

                let mut renderer = self.renderer.borrow_mut();
                let overlay = self.overlay.borrow();
                let current = self.page_index.get().min(session.doc.pages.len() - 1);
                let pixels =
                    renderer.render_document(&session.doc, current, &overlay, view, factor, real_w, real_h);
                let texture = gdk::MemoryTexture::new(
                    real_w as i32,
                    real_h as i32,
                    gdk::MemoryFormat::R8g8b8a8Premultiplied,
                    &glib::Bytes::from(pixels),
                    real_w as usize * 4,
                );
                let bounds = graphene::Rect::new(
                    0.0,
                    0.0,
                    (real_w as f64 / factor) as f32,
                    (real_h as f64 / factor) as f32,
                );
                snapshot.append_texture(&texture, &bounds);
            }
        }
    }

    glib::wrapper! {
        pub struct Canvas(ObjectSubclass<imp::Canvas>)
            @extends gtk::Widget,
            @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
    }

    impl Canvas {
        pub fn new(session: Rc<RefCell<Session>>) -> Self {
            let canvas: Self = glib::Object::new();
            canvas.imp().session.replace(Some(session));
            canvas
        }

        /// Replace the selection marks and redraw.
        pub(crate) fn set_overlay(&self, overlay: render::Overlay) {
            if *self.imp().overlay.borrow() != overlay {
                self.imp().overlay.replace(overlay);
                self.queue_draw();
            }
        }

        /// The mouse moved: its place on the rulers (only redraws if it changed).
        pub(crate) fn set_pointer(&self, pointer: Option<(f64, f64)>) {
            let mut overlay = self.imp().overlay.borrow_mut();
            if overlay.pointer != pointer {
                overlay.pointer = pointer;
                if overlay.rulers {
                    self.queue_draw();
                }
            }
        }

        /// A page position in PDF points for a window position.
        pub(crate) fn page_point(&self, wx: f64, wy: f64) -> Option<(f64, f64)> {
            let v = self.view()?;
            Some(((wx - v.left) / v.scale, (wy - v.top) / v.scale))
        }

        /// A distance in window pixels as PDF points at the current zoom.
        pub(crate) fn px_to_pt(&self, px: f64) -> f64 {
            self.view().map_or(px, |v| px / v.scale)
        }

        /// A different document was put into the shared session: start at page 1, fitted.
        pub(crate) fn document_replaced(&self) {
            self.imp().page_index.set(0);
            self.imp().user_view.set(None);
            self.queue_draw();
        }

        /// Number of pages in the document.
        pub(crate) fn page_count(&self) -> usize {
            self.imp()
                .session
                .borrow()
                .as_ref()
                .map(|s| s.borrow().doc.pages.len())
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

        /// Size of the canvas widget in window pixels.
        pub(crate) fn canvas_size(&self) -> (f64, f64) {
            (
                WidgetExt::width(self) as f64,
                WidgetExt::height(self) as f64,
            )
        }

        /// Where the current page's top-left corner is on the canvas, in points.
        fn page_origin(&self) -> Option<(f64, f64)> {
            let shared = self.imp().session.borrow();
            let session = shared.as_ref()?.borrow();
            let positions = document::pages::canvas_positions(&session.doc);
            let (x, y) = positions.get(self.imp().page_index.get())?;
            Some((x.to_pt(), y.to_pt()))
        }

        /// The view of the whole canvas: the user's zoom/pan, or the current
        /// page (or its spread) fit to the window.
        pub(crate) fn canvas_view(&self) -> Option<View> {
            if let Some(v) = self.imp().user_view.get() {
                return Some(v);
            }
            let shared = self.imp().session.borrow();
            let session = shared.as_ref()?.borrow();
            let doc = &session.doc;
            let current = self.imp().page_index.get();
            let positions = document::pages::canvas_positions(doc);
            let spread = document::pages::spreads(doc).into_iter().find(|s| s.contains(&current))?;
            let b = spread
                .iter()
                .map(|&i| {
                    let (x, y) = positions[i];
                    let p = &doc.pages[i];
                    [x.to_pt(), y.to_pt(), (x + p.width).to_pt(), (y + p.height).to_pt()]
                })
                .reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])?;
            let (w, h) = self.canvas_size();
            Some(View::fit_box(w, h, b))
        }

        /// The current view of the current page: page positions <-> window.
        pub(crate) fn view(&self) -> Option<View> {
            let (x, y) = self.page_origin()?;
            Some(self.canvas_view()?.shifted(x, y))
        }

        /// Set the view from a view of the current page.
        fn set_page_view(&self, v: View) {
            if let Some((x, y)) = self.page_origin() {
                self.imp().user_view.set(Some(v.shifted(-x, -y)));
                self.queue_draw();
            }
        }

        /// Make another page the current one without moving the picture.
        pub(crate) fn set_current_page(&self, index: usize) {
            if index == self.imp().page_index.get() || index >= self.page_count() {
                return;
            }
            self.imp().user_view.set(self.canvas_view());
            self.imp().page_index.set(index);
            self.queue_draw();
        }

        /// A window position as a canvas position (for finding the page there).
        pub(crate) fn canvas_point(&self, wx: f64, wy: f64) -> Option<(document::units::Length, document::units::Length)> {
            Some(self.canvas_view()?.to_page(wx, wy))
        }

        /// Fit the current page (or spread) into the window again.
        pub(crate) fn fit_page(&self) {
            self.imp().user_view.set(None);
            self.queue_draw();
        }

        /// Zoom by `factor`, keeping the point (px, py) under the same spot.
        pub(crate) fn zoom_at(&self, factor: f64, px: f64, py: f64) {
            let Some(v) = self.view() else {
                return;
            };
            let scale = (v.scale * factor).clamp(MIN_SCALE, MAX_SCALE);
            let ratio = scale / v.scale;
            self.set_page_view(View {
                scale,
                left: px - (px - v.left) * ratio,
                top: py - (py - v.top) * ratio,
            });
        }

        /// Move the page's top-left corner to (left, top), keeping the zoom.
        pub(crate) fn move_view_to(&self, left: f64, top: f64) {
            let Some(v) = self.view() else {
                return;
            };
            self.set_page_view(View { left, top, ..v });
        }

        /// For a point in window pixels: its position on the page, as text in
        /// the document's unit, and the unit's name.
        pub(crate) fn readout(&self, x: f64, y: f64) -> Option<(String, String, &'static str)> {
            let (px, py) = self.view()?.to_page(x, y);
            let unit = self.unit();
            Some((format!("{:.2}", unit.of(px)), format!("{:.2}", unit.of(py)), unit.name()))
        }

        /// The unit the document is shown in.
        pub(crate) fn unit(&self) -> document::units::Unit {
            self.imp()
                .session
                .borrow()
                .as_ref()
                .map(|s| s.borrow().doc.display_unit)
                .unwrap_or_default()
        }

        pub(crate) fn zoom_percent(&self) -> Option<f64> {
            Some(self.view()?.scale * 100.0)
        }
    }
}

use canvas::Canvas;
use crate::pages_list::{PageEvent, PageList};

// ---------------------------------------------------------------------------
// The application: one window, one open document, auto-saved into the library
// ---------------------------------------------------------------------------

/// A new, empty document: one A4 page.
fn blank_document() -> Document {
    let mut doc = Document::new();
    doc.add_page(Length::from_mm(210.0), Length::from_mm(297.0));
    doc
}

fn show_error(window: &gtk::ApplicationWindow, message: &str, detail: &str) {
    let dialog = gtk::AlertDialog::builder()
        .message(message)
        .detail(detail)
        .modal(true)
        .build();
    dialog.show(Some(window));
}

/// A dialog with buttons; `on_choice` gets the index of the button pressed,
/// or None if the dialog was closed with Esc. The first button is the default.
fn ask(
    window: &gtk::ApplicationWindow,
    message: &str,
    detail: &str,
    buttons: &[&str],
    on_choice: impl FnOnce(Option<usize>) + 'static,
) {
    let dialog = gtk::AlertDialog::builder()
        .message(message)
        .detail(detail)
        .modal(true)
        .build();
    dialog.set_buttons(buttons);
    dialog.set_default_button(0);
    dialog.set_cancel_button(-1);
    dialog.choose(Some(window), gio::Cancellable::NONE, move |result| {
        on_choice(result.ok().and_then(|i| usize::try_from(i).ok()));
    });
}

/// A file dialog that lists PDF files, starting in `folder`.
fn pdf_dialog(title: &str, folder: Option<&Path>) -> gtk::FileDialog {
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
    if let Some(dir) = folder.filter(|d| d.is_dir()) {
        dialog.set_initial_folder(Some(&gio::File::for_path(dir)));
    }
    dialog
}

/// Everything the window shares between its parts.
struct App {
    window: gtk::ApplicationWindow,
    canvas: Canvas,
    session: Rc<RefCell<Session>>,
    settings: RefCell<Settings>,
    /// The pending auto-save or retry, if any.
    save_timer: RefCell<Option<glib::SourceId>>,
    /// A problem found without the user doing anything (folder gone, file
    /// changed elsewhere) is explained once, not every few seconds.
    asked_about_problem: Cell<bool>,
    /// Set when the user chose to close without saving.
    closing_anyway: Cell<bool>,
    name_label: gtk::EditableLabel,
    save_icon: gtk::Button,
    page_list: Rc<PageList>,
    /// Redraws the status line at the bottom.
    status_line: RefCell<Option<Rc<dyn Fn()>>>,
    /// Selecting and moving objects.
    tool: RefCell<SelectTool>,
    /// Position and size of the selection, at the right of the status line.
    selection_label: gtk::Label,
    /// The object a click would select now (shown with a blue box).
    hovered: Cell<Option<document::model::Id>>,
    /// The drawing tool, when one is chosen (None = the Select tool).
    draw: RefCell<Option<DrawTool>>,
    /// Typing in a text frame (its cursor and selection), if any.
    editing: RefCell<Option<editor::text_edit::TextEdit>>,
    /// The input method for typing (dead keys, other keyboard layouts).
    im: gtk::IMMulticontext,
    /// A drag inside the text being edited selects text.
    text_dragging: Cell<bool>,
    /// Updates the page list a moment after typing pauses.
    list_timer: RefCell<Option<glib::SourceId>>,
    /// The computer's fonts (found in the background at start).
    font_library: RefCell<Option<Rc<editor::font_library::FontLibrary>>>,
    /// The text part of the properties panel.
    text_panel: std::cell::OnceCell<text_panel::TextPanel>,
    /// Each family's styles and weight range (reading them opens font files).
    font_styles: RefCell<std::collections::HashMap<String, FamilyStyles>>,
    /// The undo step of the last weight slider change (a drag is one step).
    weight_step: Cell<Option<u64>>,
    /// The toolbar buttons: Select, Rectangle, Ellipse, Line.
    tool_buttons: RefCell<Vec<(gtk::ToggleButton, Option<Shape>)>>,
    /// The properties panel on the right.
    panel: std::cell::OnceCell<Panel>,
    /// The copies made by the last Ctrl+D and how far they were moved since,
    /// so the next Ctrl+D repeats that move (like Figma).
    duplicate_memory: RefCell<Option<(Vec<document::model::Id>, Length, Length)>>,
    /// The objects of the last paste: how far that paste was moved from the
    /// original position, and how far they were moved since; the next paste
    /// repeats that move.
    paste_memory: RefCell<Option<PasteMemory>>,
    /// Alt is held: show distances from the selection to what is under the mouse.
    alt_down: Cell<bool>,
    /// Alt tapped twice quickly: distances stay shown without holding Alt,
    /// until Alt is tapped twice again or nothing is selected.
    measure_locked: Cell<bool>,
    /// When Alt last went down (for the double tap), if no other key since.
    last_alt_tap: Cell<Option<std::time::Instant>>,
    /// Items of auto layout frames sliding to their new place: how far they
    /// were from it (points) and when they started.
    slides: RefCell<std::collections::HashMap<document::model::Id, Slide>>,
    /// Where the items of auto layout frames were (top-left, points), to see
    /// which ones moved.
    layout_positions: RefCell<std::collections::HashMap<document::model::Id, (f64, f64)>>,
    animating: Cell<bool>,
    /// While something is held: where the mouse is (window pixels) and the
    /// keys, for scrolling the view when the mouse is at the canvas edge.
    edge_pointer: Cell<Option<(f64, f64, Keys)>>,
    /// A guide being placed (from a ruler) or moved.
    guide_drag: RefCell<Option<GuideDrag>>,
    /// The edge scrolling is running (one frame callback at a time).
    edge_scrolling: Cell<bool>,
    /// Where the mouse is over the page (window pixels), if it is.
    pointer_at: Cell<Option<(f64, f64)>>,
}

#[derive(Debug, Clone)]
struct PasteMemory {
    ids: Vec<document::model::Id>,
    applied: (Length, Length),
    last_step: (Length, Length),
    moved: (Length, Length),
}

impl App {
    fn library(&self) -> Option<PathBuf> {
        self.settings.borrow().library.clone()
    }

    // --- Showing the state -------------------------------------------------

    /// Bring the name, the save icon, the page list and the status line up to date.
    fn refresh(&self) {
        self.refresh_status();
        self.sync_page_list();
    }

    /// The name, the save icon and the status line (not the page list).
    fn refresh_status(&self) {
        let session = self.session.borrow();
        if !self.name_label.is_editing() && self.name_label.text() != session.name() {
            self.name_label.set_text(session.name());
        }
        self.window
            .set_title(Some(&format!("{} \u{2014} DesignApp", session.name())));

        let (icon, tooltip, class) = match session.state() {
            SaveState::Untouched => (
                "\u{25CB}", // ○
                "New document. It is saved to your library as soon as you change something."
                    .to_string(),
                "dim-label",
            ),
            SaveState::Pending => (
                "\u{25CF}", // ●
                "Changes not saved yet. Saving in a moment.".to_string(),
                "dim-label",
            ),
            SaveState::Saved => (
                "\u{2713}", // ✓
                match session.file() {
                    Some(f) => format!(
                        "Saved to {}.\nChecked by reading the file back.",
                        f.display()
                    ),
                    None => "Saved.".to_string(),
                },
                "success",
            ),
            SaveState::Failed(problem) => (
                "\u{26A0} Not saved", // ⚠
                format!("Not saved: {problem}\nClick to fix."),
                "error",
            ),
        };
        self.save_icon.set_label(icon);
        self.save_icon.set_tooltip_text(Some(&tooltip));
        for c in ["dim-label", "success", "error"] {
            self.save_icon.remove_css_class(c);
        }
        self.save_icon.add_css_class(class);
        drop(session);

        if let Some(update) = self.status_line.borrow().as_ref() {
            update();
        }
    }

    /// The page pictures; the current page is marked.
    fn sync_page_list(&self) {
        let session = self.session.borrow();
        let selected = self.tool.borrow().selection.ids.clone();
        self.page_list.sync(&session.doc, self.canvas.current_page(), &selected);
    }

    // --- Saving ------------------------------------------------------------

    fn cancel_save_timer(&self) {
        if let Some(id) = self.save_timer.borrow_mut().take() {
            id.remove();
        }
    }

    fn schedule_save(self: &Rc<Self>, delay: Duration) {
        self.cancel_save_timer();
        let app = self.clone();
        let id = glib::timeout_add_local_once(delay, move || {
            // This timer has fired; forget it before anything can try to cancel it.
            app.save_timer.borrow_mut().take();
            app.save_now();
        });
        *self.save_timer.borrow_mut() = Some(id);
    }

    /// A letter was typed (or deleted): the canvas at once; the page picture
    /// and the layers list (whose name shows the text) after a short pause,
    /// so fast typing never waits for them.
    fn typed(self: &Rc<Self>) {
        self.duplicate_memory.borrow_mut().take();
        self.session.borrow_mut().mark_changed();
        self.canvas.queue_draw();
        self.refresh_status();
        self.schedule_save(SAVE_DELAY);
        if let Some(id) = self.list_timer.borrow_mut().take() {
            id.remove();
        }
        let app = self.clone();
        let id = glib::timeout_add_local_once(Duration::from_millis(400), move || {
            app.list_timer.borrow_mut().take();
            app.sync_page_list();
        });
        *self.list_timer.borrow_mut() = Some(id);
    }

    /// The document changed: show it, and save it shortly.
    fn changed(self: &Rc<Self>) {
        // Any change ends a Ctrl+D series, except moving the copies themselves
        // (see `remember_move`).
        self.duplicate_memory.borrow_mut().take();
        self.session.borrow_mut().mark_changed();
        self.canvas.queue_draw();
        self.refresh();
        self.schedule_save(SAVE_DELAY);
    }

    /// Save now if needed. Returns true if nothing is left unsaved.
    fn save_now(self: &Rc<Self>) -> bool {
        self.cancel_save_timer();
        let library = self.library();
        let state = self.session.borrow_mut().save_now(library.as_deref()).clone();
        self.refresh();
        match state {
            SaveState::Failed(SaveProblem::LibraryMissing(_))
            | SaveState::Failed(SaveProblem::ChangedOnDisk(_)) => {
                if !self.asked_about_problem.replace(true) {
                    self.fix_save_problem();
                }
                false
            }
            SaveState::Failed(SaveProblem::NoLibrary) => false,
            SaveState::Failed(_) => {
                self.schedule_save(RETRY_DELAY);
                false
            }
            _ => {
                self.asked_about_problem.set(false);
                true
            }
        }
    }

    /// Is the saved file still there and unchanged? If not, the icon stops
    /// saying "saved": a deleted file is saved again, other problems are explained.
    fn check_disk(self: &Rc<Self>) {
        let library = self.library();
        let changed = self.session.borrow_mut().check_disk(library.as_deref());
        if changed {
            self.save_now();
        }
    }

    /// Explain the current save problem and offer the fitting way out.
    fn fix_save_problem(self: &Rc<Self>) {
        let problem = match self.session.borrow().state() {
            SaveState::Failed(p) => p.clone(),
            _ => return,
        };
        let app = self.clone();
        match &problem {
            SaveProblem::NoLibrary => ask(
                &self.window,
                "Your changes are not saved",
                "Choose the folder where DesignApp keeps your documents.",
                &["Choose folder\u{2026}", "Later"],
                move |choice| {
                    if choice == Some(0) {
                        app.choose_library(|_| {});
                    }
                },
            ),
            SaveProblem::LibraryMissing(dir) => {
                let dir = dir.clone();
                ask(
                    &self.window,
                    "Your library folder is gone",
                    &format!(
                        "{}\n\nYour changes are not saved. Create the folder again, \
                         or choose another one.",
                        problem
                    ),
                    &["Create it again", "Choose another folder\u{2026}", "Later"],
                    move |choice| match choice {
                        Some(0) => match std::fs::create_dir_all(&dir) {
                            Ok(()) => {
                                app.session.borrow_mut().moved_to_library(&dir);
                                app.save_now();
                            }
                            Err(e) => show_error(
                                &app.window,
                                "Could not create the folder",
                                &e.to_string(),
                            ),
                        },
                        Some(1) => app.choose_library(|_| {}),
                        _ => {}
                    },
                )
            }
            SaveProblem::ChangedOnDisk(_) => ask(
                &self.window,
                "The file was changed by another program",
                &format!(
                    "{problem}\n\nDesignApp has not overwritten it. Save DesignApp's \
                     version over it, or leave the other program's version."
                ),
                &["Save DesignApp\u{2019}s version", "Later"],
                move |choice| {
                    if choice == Some(0) {
                        app.overwrite_changed_file();
                    }
                },
            ),
            SaveProblem::Disk(_) | SaveProblem::NotConfirmed(_) => ask(
                &self.window,
                "Your changes are not saved",
                &format!("{problem}\n\nDesignApp keeps trying every few seconds."),
                &["Try again", "Choose another folder\u{2026}", "Later"],
                move |choice| match choice {
                    Some(0) => {
                        app.save_now();
                    }
                    Some(1) => app.choose_library(|_| {}),
                    _ => {}
                },
            ),
        }
    }

    fn overwrite_changed_file(self: &Rc<Self>) {
        let library = self.library();
        self.session
            .borrow_mut()
            .overwrite_changed_file(library.as_deref());
        self.asked_about_problem.set(false);
        self.save_now();
    }

    /// Let the user pick the library folder. `then` gets true if one was chosen.
    fn choose_library(self: &Rc<Self>, then: impl FnOnce(bool) + 'static) {
        let dialog = gtk::FileDialog::new();
        dialog.set_title("Choose your library folder");
        dialog.set_modal(true);
        let start = self.library().or_else(settings::default_library);
        if let Some(dir) = start.as_deref().and_then(Path::parent).filter(|d| d.is_dir()) {
            dialog.set_initial_folder(Some(&gio::File::for_path(dir)));
        }
        let app = self.clone();
        dialog.select_folder(Some(&self.window), gio::Cancellable::NONE, move |result| {
            match result.ok().and_then(|f| f.path()) {
                Some(dir) => {
                    app.set_library(dir);
                    then(true);
                }
                None => then(false),
            }
        });
    }

    /// Use `dir` as the library from now on, and save the open document there.
    fn set_library(self: &Rc<Self>, dir: PathBuf) {
        if let Err(e) = std::fs::create_dir_all(&dir) {
            show_error(&self.window, "Could not use this folder", &e.to_string());
            return;
        }
        let mut settings = self.settings.borrow().clone();
        settings.library = Some(dir.clone());
        if let Err(e) = settings.save() {
            show_error(
                &self.window,
                "Could not remember the library folder",
                &format!("{e}\n\nIt is used until DesignApp is closed."),
            );
        }
        *self.settings.borrow_mut() = settings;
        self.session.borrow_mut().moved_to_library(&dir);
        self.save_now();
    }

    /// The first start: ask where the library should be.
    fn ask_for_library(self: &Rc<Self>, then: impl FnOnce() + 'static) {
        let suggested = settings::default_library();
        let detail = format!(
            "Every document saves itself in this folder while you work.\n\nSuggested: {}",
            suggested
                .as_deref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "(no home folder found)".to_string())
        );
        let app = self.clone();
        ask(
            &self.window,
            "Where should DesignApp keep your documents?",
            &detail,
            &["Use the suggested folder", "Choose another folder\u{2026}"],
            move |choice| match (choice, suggested) {
                (Some(0), Some(dir)) => {
                    app.set_library(dir);
                    then();
                }
                (Some(1), _) | (Some(0), None) => app.choose_library(move |_| then()),
                _ => then(),
            },
        );
    }

    /// Before replacing or closing the document: save it. If that fails, warn,
    /// and only continue if the user agrees to lose the changes.
    fn when_saved(self: &Rc<Self>, action: &str, then: impl FnOnce() + 'static) {
        // Make sure "saved" is still true on disk before relying on it.
        let library = self.library();
        self.session.borrow_mut().check_disk(library.as_deref());
        // The question below replaces the one the check might ask.
        self.asked_about_problem.set(true);
        if self.save_now() {
            then();
            return;
        }
        let problem = match self.session.borrow().state() {
            SaveState::Failed(p) => p.clone(),
            _ => SaveProblem::Disk("The changes could not be saved.".to_string()),
        };
        let changed_elsewhere = matches!(problem, SaveProblem::ChangedOnDisk(_));
        let (detail, middle) = if changed_elsewhere {
            (
                format!(
                    "{problem}\n\nIf you {action} now, the other program's version stays \
                     and DesignApp's version is lost."
                ),
                "Save DesignApp\u{2019}s version",
            )
        } else {
            (
                format!("{problem}\n\nIf you {action} now, these changes are lost."),
                "Choose another folder\u{2026}",
            )
        };
        let app = self.clone();
        ask(
            &self.window,
            "Your changes are not saved",
            &detail,
            &["Cancel", middle, "Lose the changes"],
            move |choice| match choice {
                Some(1) if changed_elsewhere => {
                    app.overwrite_changed_file();
                    if !app.session.borrow().has_unsaved_changes() {
                        then();
                    }
                }
                Some(1) => app.choose_library(|_| {}),
                Some(2) => then(),
                _ => {}
            },
        );
    }

    // --- File actions ------------------------------------------------------

    /// Put a different document into the window.
    fn install(self: &Rc<Self>, session: Session) {
        self.cancel_save_timer();
        *self.session.borrow_mut() = session;
        self.find_missing_fonts();
        self.asked_about_problem.set(false);
        self.tool.borrow_mut().clear();
        self.canvas.document_replaced();
        self.update_selection();
        self.refresh();
        if self.session.borrow().has_unsaved_changes() {
            self.save_now();
        }
    }

    fn new_document(self: &Rc<Self>) {
        let app = self.clone();
        self.when_saved("start a new document", move || {
            let library = app.library();
            app.install(Session::new(blank_document(), library.as_deref()));
        });
    }

    fn open(self: &Rc<Self>) {
        let app = self.clone();
        self.when_saved("open another document", move || {
            let library = app.library();
            let dialog = pdf_dialog("Open", library.as_deref());
            let app2 = app.clone();
            dialog.open(Some(&app.window), gio::Cancellable::NONE, move |result| {
                // An error here means the dialog was cancelled.
                if let Some(path) = result.ok().and_then(|f| f.path()) {
                    app2.open_path(&path);
                }
            });
        });
    }

    /// Open a file. Files from outside the library are copied into it; if another
    /// program changed the pages, ask first.
    fn open_path(self: &Rc<Self>, path: &Path) {
        let library = self.library();
        let opened = match session::open(path, library.as_deref()) {
            Ok(o) => o,
            Err(e) => {
                show_error(&self.window, "Could not open the file", &e.to_string());
                return;
            }
        };
        if !opened.changed_outside {
            self.install(opened.session);
            return;
        }
        let Opened { session, .. } = opened;
        let app = self.clone();
        ask(
            &self.window,
            "This file was changed in another program",
            "The pages of this PDF were changed after DesignApp saved it. \
             DesignApp can open the version it saved, but the changes made in \
             the other program will not be shown.",
            &["Do not open", "Open saved version"],
            move |choice| {
                if choice == Some(1) {
                    app.install(session);
                }
            },
        );
    }

    /// Ctrl+S: save now instead of in a moment.
    fn save(self: &Rc<Self>) {
        if !self.save_now() {
            self.fix_save_problem();
        }
    }

    /// Write a copy anywhere. The copy is a snapshot: later changes go only to
    /// the library document.
    fn save_copy(self: &Rc<Self>) {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let dialog = pdf_dialog("Save a copy", home.as_deref());
        let name = format!("{}.pdf", self.session.borrow().name());
        dialog.set_initial_name(Some(name.as_str()));
        let app = self.clone();
        dialog.save(Some(&self.window), gio::Cancellable::NONE, move |result| {
            let Some(mut path) = result.ok().and_then(|f| f.path()) else {
                return;
            };
            if path.extension().is_none() {
                path.set_extension("pdf");
                // The dialog did not ask about overwriting this name, so refuse here.
                if path.exists() {
                    show_error(
                        &app.window,
                        "Could not save the copy",
                        &format!("{} already exists. Please choose another name.", path.display()),
                    );
                    return;
                }
            }
            let is_own_file = app
                .session
                .borrow()
                .file()
                .is_some_and(|f| f.canonicalize().ok() == path.canonicalize().ok());
            if is_own_file {
                app.save();
                return;
            }
            let doc = app.session.borrow().doc.clone();
            if let Err(e) = save_to_path(&doc, &path) {
                show_error(&app.window, "Could not save the copy", &e.to_string());
            }
        });
    }

    /// The name was edited in the left panel.
    fn rename(self: &Rc<Self>, new_name: &str) {
        let library = self.library();
        let result = self.session.borrow_mut().rename(new_name, library.as_deref());
        match result {
            Ok(()) if self.session.borrow().has_unsaved_changes() => self.changed(),
            Ok(()) => self.refresh(),
            Err(e) => {
                self.refresh();
                show_error(&self.window, "Could not rename the document", &e.to_string());
            }
        }
    }

    // --- Pages -------------------------------------------------------------

    fn go_to_page(&self, page: i64) {
        if self.canvas.current_page() as i64 != page {
            self.tool.borrow_mut().clear();
        }
        self.canvas.show_page(page);
        self.update_selection();
        self.refresh();
    }

    fn step_page(&self, delta: i64) {
        self.go_to_page(self.canvas.current_page() as i64 + delta);
    }

    fn fit_page(&self) {
        self.canvas.fit_page();
        self.refresh();
    }

    /// Something done in the page list.
    fn page_event(self: &Rc<Self>, event: PageEvent) {
        match event {
            PageEvent::Select(index) => {
                if index != self.canvas.current_page() {
                    self.go_to_page(index as i64);
                }
            }
            PageEvent::Show(index) => self.go_to_page(index as i64),
            PageEvent::Move { from, to } => self.move_page(from, to),
            PageEvent::SelectObject { page, id, shift } => self.select_from_list(page, id, shift),
            PageEvent::Rename { id, name } => self.rename_object(id, &name),
            PageEvent::MoveLayers { ids, drop } => self.move_layers(&ids, drop),
            PageEvent::HoverObject(id) => {
                if self.hovered.replace(id) != id {
                    self.update_selection();
                }
            }
            PageEvent::Refresh => self.sync_page_list(),
        }
    }

    /// A layer was clicked: select its object (on its page, which becomes
    /// the current page). Shift adds or removes, at the same level only (a
    /// selection stays at one level of one page).
    fn select_from_list(&self, page: usize, id: document::model::Id, shift: bool) {
        if page != self.canvas.current_page() {
            self.switch_page(page);
        }
        {
            let session = self.session.borrow();
            let parent = document::edit::locate(&session.doc, id).map(|(p, _)| p);
            let mut tool = self.tool.borrow_mut();
            let same_level = tool
                .selection
                .ids
                .first()
                .and_then(|first| document::edit::locate(&session.doc, *first))
                .map(|(p, _)| p)
                == parent;
            if shift && same_level && !tool.selection.ids.is_empty() {
                if let Some(at) = tool.selection.ids.iter().position(|x| *x == id) {
                    tool.selection.ids.remove(at);
                } else {
                    tool.selection.ids.push(id);
                }
            } else {
                tool.selection.ids = vec![id];
            }
            // Working inside the group or frame it is in (Esc steps out).
            tool.selection.scope = match parent {
                Some(document::edit::Parent::Group(g)) => Some(g),
                _ => None,
            };
        }
        self.update_selection();
        self.refresh();
    }

    /// Layers were dragged to another place in the list (one undo step).
    /// They stay selected; their page becomes the current page.
    fn move_layers(self: &Rc<Self>, ids: &[document::model::Id], drop: editor::layers::Drop) {
        let done = {
            let session = &mut *self.session.borrow_mut();
            editor::layers::move_layers(&session.doc, ids, drop)
                .is_some_and(|command| session.history.execute(&mut session.doc, command).is_ok())
        };
        if !done {
            return;
        }
        let (page, parent) = {
            let session = self.session.borrow();
            let first = ids.first().copied();
            (
                first.and_then(|id| document::pages::page_of_object(&session.doc, id)),
                first.and_then(|id| document::edit::locate(&session.doc, id)).map(|(p, _)| p),
            )
        };
        if let Some(page) = page {
            self.canvas.set_current_page(page);
        }
        {
            let session = self.session.borrow();
            let mut tool = self.tool.borrow_mut();
            // Only the dragged objects that are still at the same level.
            tool.selection.ids = ids
                .iter()
                .copied()
                .filter(|id| document::edit::locate(&session.doc, *id).map(|(p, _)| p) == parent)
                .collect();
            tool.selection.scope = match parent {
                Some(document::edit::Parent::Group(g)) => Some(g),
                _ => None,
            };
        }
        self.changed();
        self.update_selection();
        self.refresh();
    }

    /// A layer was renamed (one undo step).
    fn rename_object(self: &Rc<Self>, id: document::model::Id, name: &str) {
        let done = {
            let session = &mut *self.session.borrow_mut();
            editor::layers::rename(&session.doc, id, name)
                .is_some_and(|command| session.history.execute(&mut session.doc, command).is_ok())
        };
        if done {
            self.changed();
        }
        self.sync_page_list();
        self.update_selection();
    }

    /// Run a page command as one undo step; then show page `then` (fitted).
    fn page_command(self: &Rc<Self>, make: impl FnOnce(&mut Document) -> Option<(document::edit::Command, usize)>) {
        let done = {
            let session = &mut *self.session.borrow_mut();
            make(&mut session.doc).and_then(|(command, then)| {
                session.history.execute(&mut session.doc, command).ok().map(|_| then)
            })
        };
        if let Some(then) = done {
            self.tool.borrow_mut().clear();
            // The new current page first, so the page list never shows the old one.
            self.go_to_page(then as i64);
            self.changed();
        }
    }

    /// A new empty page after the current one, with its size (Ctrl+Shift+N);
    /// or a copy of the current page with all its objects (Ctrl+Shift+D).
    fn add_page(self: &Rc<Self>, duplicate: bool) {
        let current = self.canvas.current_page();
        self.page_command(|doc| {
            if current >= doc.pages.len() {
                return None;
            }
            let page = if duplicate {
                document::pages::duplicate(doc, current)
            } else {
                document::pages::blank_like(doc, current)
            };
            Some((document::edit::Command::InsertPage { index: current + 1, page }, current + 1))
        });
    }

    /// Delete the current page with its objects (not the last page; Ctrl+Z
    /// brings it back).
    fn delete_page(self: &Rc<Self>) {
        let current = self.canvas.current_page();
        self.page_command(|doc| {
            let id = doc.pages.get(current)?.id;
            (doc.pages.len() > 1).then(|| {
                let then = current.min(doc.pages.len() - 2);
                (document::edit::Command::DeletePage { id }, then)
            })
        });
    }

    /// Move a page to another place in the list.
    fn move_page(self: &Rc<Self>, from: usize, to: usize) {
        self.page_command(|doc| {
            let id = doc.pages.get(from)?.id;
            (to < doc.pages.len() && to != from).then_some((document::edit::Command::MovePage { id, index: to }, to))
        });
    }

    /// Show and print pages as spreads, or each on its own (one undo step).
    /// The current page (or its new spread) is fitted to the window.
    fn toggle_facing_pages(self: &Rc<Self>) {
        let done = {
            let session = &mut *self.session.borrow_mut();
            let on = !session.doc.facing_pages;
            session
                .history
                .execute(&mut session.doc, document::edit::Command::SetFacingPages { on })
                .is_ok()
        };
        if done {
            self.canvas.fit_page();
            self.changed();
            self.update_selection();
        }
    }

    // --- Selecting, moving, undo -------------------------------------------

    /// Show the selection: blue boxes on the page, numbers in the status line.
    fn update_selection(&self) {
        let session = self.session.borrow();
        let tool = self.tool.borrow();
        let box_of = |b: editor::hit::Bounds| {
            [b.left.to_pt(), b.top.to_pt(), b.right.to_pt(), b.bottom.to_pt()]
        };
        let overlay = render::Overlay {
            // Several objects: one box around all of them, as if they were a group.
            selected: editor::hit::bounds_of_all(tool.selected(&session.doc).into_iter())
                .map(box_of)
                .into_iter()
                .collect(),
            selection_box: tool
                .selection_box()
                .map(|(a, b)| [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)]),
            guides: tool
                .guides()
                .iter()
                .map(|g| (g.vertical, g.at.to_pt(), g.from.to_pt(), g.to.to_pt()))
                .collect(),
            hover: self.hovered_bounds(&session.doc).map(box_of),
            preview: None,
            handles: tool
                .handles(&session.doc)
                .into_iter()
                .map(|(_, (x, y))| [x.to_pt(), y.to_pt()])
                .collect(),
            labels: Vec::new(),
            slides: self.current_slides(),
            dragging: tool.is_moving(),
            clip_content: self.settings.borrow().clip_content,
            aids: {
                let st = self.settings.borrow();
                render::AidsShown { margins: st.show_margins, bleed: st.show_bleed, guides: st.show_guides }
            },
            rulers: self.settings.borrow().show_rulers,
            guide_preview: self.guide_preview(&session.doc),
            pointer: self.pointer_at.get(),
            moving_guide: self.guide_drag.borrow().as_ref().and_then(|d| d.existing),
            ruler_top: 0.0,
            ruler_left: 0.0,
            ruler_colors: None,
            spacing: Vec::new(),
            // The diagonal guide a moving selection snapped onto, in red.
            slant_marks: tool
                .slant_guide()
                .and_then(|s| {
                    let page = session.doc.pages.get(self.canvas.current_page())?;
                    document::aids::clip_slant(&s, [0.0, 0.0, page.width.to_pt(), page.height.to_pt()])
                })
                .into_iter()
                .collect(),
            text_selection: Vec::new(),
            text_caret: None,
            text_underlines: Vec::new(),
            ui: Vec::new(),
        };
        let mut overlay = overlay;
        // Typing: the cursor or the selected text; no handles.
        if let Some(view) = self.editing.borrow().as_ref().and_then(|e| e.view(&session.doc)) {
            overlay.text_caret = view.caret;
            overlay.text_selection = view.selection.iter().map(|&(l, t, r, b)| [l, t, r, b]).collect();
            overlay.handles.clear();
            overlay.hover = None;
        }
        // Dragging an item of an auto layout frame: it floats under the mouse,
        // and a blue box shows where it will land.
        if let Some((floating, slot)) = tool.reordering(&session.doc) {
            overlay.preview = Some(floating.kind);
            overlay.hover = slot.map(box_of);
            overlay.handles.clear();
        }
        // Alt + hover: distances from the selection to the object under the
        // mouse, or to the page edges (lines in red, numbers in the unit).
        if tool.selection.ids.is_empty() {
            self.measure_locked.set(false);
        }
        let measuring = self.alt_down.get() || self.measure_locked.get();
        if measuring && self.draw.borrow().is_none() && !tool.is_moving() {
            let unit = session.doc.display_unit;
            let at = self.pointer_at.get().and_then(|(x, y)| self.canvas.page_point(x, y));
            if let (Some((sel, _)), Some(at)) = (tool.selection_bounds(&session.doc), at) {
                let inside = at.0 >= sel.left.to_pt()
                    && at.0 <= sel.right.to_pt()
                    && at.1 >= sel.top.to_pt()
                    && at.1 <= sel.bottom.to_pt();
                // The object under the mouse, or the page (which always counts as
                // around the selection, even when the selection sticks out).
                let other = if inside {
                    None
                } else {
                    let page = &session.doc.pages[self.canvas.current_page().min(session.doc.pages.len() - 1)];
                    let page_box = editor::hit::Bounds {
                        left: Length::default(),
                        top: Length::default(),
                        right: page.width,
                        bottom: page.height,
                    };
                    match self.hovered_bounds(&session.doc) {
                        Some(b) => {
                            let around = b.left <= sel.left
                                && b.top <= sel.top
                                && b.right >= sel.right
                                && b.bottom >= sel.bottom;
                            Some((b, around))
                        }
                        None => Some((page_box, true)),
                    }
                };
                if let Some((other, container)) = other {
                    overlay.hover = Some(box_of(other));
                    for d in editor::measure::distances(&sel, &other, container) {
                        let (at, from, to) = (d.at.to_pt(), d.from.to_pt(), d.to.to_pt());
                        overlay.guides.push((d.vertical, at, from, to));
                        let middle = (from + to) / 2.0;
                        let (x, y) = if d.vertical { (at, middle) } else { (middle, at) };
                        overlay.labels.push((x, y, unit.format(d.length())));
                    }
                }
            }
        }
        let mut drawing_text = None;
        if let Some(draw) = self.draw.borrow().as_ref() {
            overlay.hover = None;
            overlay.handles.clear();
            overlay.guides = draw
                .guides()
                .iter()
                .map(|g| (g.vertical, g.at.to_pt(), g.from.to_pt(), g.to.to_pt()))
                .collect();
            overlay.preview = draw.preview();
            if let Some(kind) = &overlay.preview {
                if let Some(b) = editor::hit::kind_bounds(kind) {
                    let unit = session.doc.display_unit;
                    let fmt_mm = |l: Length| format!("{} {}", unit.format(l), unit.name());
                    drawing_text = Some(format!(
                        "new   x {}   y {}   w {}   h {}",
                        fmt_mm(b.left),
                        fmt_mm(b.top),
                        fmt_mm(b.width()),
                        fmt_mm(b.height()),
                    ));
                }
            }
        }
        let unit = session.doc.display_unit;
        let fmt_mm = |l: Length| format!("{} {}", unit.format(l), unit.name());
        let text = if let Some(t) = drawing_text {
            t
        } else {
            match tool.selection_bounds(&session.doc) {
            Some((b, count)) => {
                let (x, y) = tool.reference.of(&b);
                format!(
                    "{}x {}   y {}   w {}   h {}",
                    if count > 1 { format!("{count} objects   ") } else { String::new() },
                    fmt_mm(x),
                    fmt_mm(y),
                    fmt_mm(b.width()),
                    fmt_mm(b.height()),
                )
            }
            None => String::new(),
        }
        };
        drop(tool);
        drop(session);
        self.selection_label.set_text(&text);
        self.refresh_panel();
        self.canvas.set_overlay(overlay);
        // The layers list marks the selection (and opens its page and groups);
        // while typing it waits for a pause (see `typed`).
        if self.list_timer.borrow().is_none() {
            self.sync_page_list();
        }
    }

    /// Show the selection's values in the properties panel.
    fn refresh_panel(&self) {
        let Some(panel) = self.panel.get() else { return };
        let session = self.session.borrow();
        let tool = self.tool.borrow();
        let ids = tool.selection.ids.clone();
        let props = props::read(&session.doc, &ids, tool.reference);
        let title = match ids.as_slice() {
            [] => "Nothing selected".to_string(),
            [id] => match session.doc.find_object(*id).map(|o| &o.kind) {
                Some(document::model::ObjectKind::Rect(_)) => "Rectangle".to_string(),
                Some(document::model::ObjectKind::Ellipse(_)) => "Ellipse".to_string(),
                Some(document::model::ObjectKind::Group(_)) => "Group".to_string(),
                Some(document::model::ObjectKind::Text(_)) => "Text".to_string(),
                Some(document::model::ObjectKind::Frame(f)) => {
                    if f.layout.is_some() { "Auto layout frame" } else { "Frame" }.to_string()
                }
                Some(document::model::ObjectKind::Path(p)) => {
                    if p.segments.iter().any(|s| matches!(s, document::model::Segment::Close)) {
                        "Shape".to_string()
                    } else {
                        "Line".to_string()
                    }
                }
                None => "Nothing selected".to_string(),
            },
            many => format!("{} objects", many.len()),
        };
        drop(tool);
        drop(session);
        let session = self.session.borrow();
        let unit = session.doc.display_unit;
        let page = editor::pagesize::info(&session.doc, self.canvas.current_page());
        drop(session);
        panel.show(&title, unit, props.as_ref(), page.as_ref());
        // Text frames: the text settings instead of fill, outline and corners.
        let info = self.text_info();
        let only_text = {
            let session = self.session.borrow();
            let ids = self.tool.borrow().selection.ids.clone();
            self.is_editing_text()
                || (!ids.is_empty()
                    && ids.iter().all(|id| {
                        matches!(session.doc.find_object(*id).map(|o| &o.kind), Some(document::model::ObjectKind::Text(_)))
                    }))
        };
        panel.set_shape_sections(!only_text);
        if let Some(tp) = self.text_panel.get() {
            tp.show(info.as_ref());
        }
    }

    /// A change in the page settings (nothing selected): one undo step.
    /// Returns false if the edit is not about pages.
    fn edit_page(self: &Rc<Self>, panel: &Panel, edit: &Edit) -> bool {
        use editor::pagesize::{self, SizeChange};
        let unit = self.session.borrow().doc.display_unit;
        let current = self.canvas.current_page();
        let anchor = self.tool.borrow().reference;
        let (command, field) = {
            let session = self.session.borrow();
            let doc = &session.doc;
            let target = |document: bool| if document { None } else { Some(current) };
            match edit {
                Edit::Text(field @ (Field::DocW | Field::DocH | Field::PageW | Field::PageH), text) => {
                    let document = matches!(field, Field::DocW | Field::DocH);
                    let change = parse_length(text, unit).ok().map(|l| match field {
                        Field::DocW | Field::PageW => SizeChange::Width(l),
                        _ => SizeChange::Height(l),
                    });
                    (change.and_then(|c| pagesize::command(doc, target(document), c, anchor)), Some(*field))
                }
                Edit::PagePreset { document, index } => {
                    (pagesize::command(doc, target(*document), SizeChange::Preset(*index), anchor), None)
                }
                Edit::PageSideways { document, sideways } => {
                    (pagesize::command(doc, target(*document), SizeChange::Sideways(*sideways), anchor), None)
                }
                Edit::PageReset => (pagesize::reset(doc, current, anchor), None),
                Edit::OwnAids(on) => (pagesize::own_aids(doc, current, *on), None),
                Edit::Text(field @ (Field::Margin { .. } | Field::Bleed(_)), text) => {
                    let linked = panel.sides_linked(*field);
                    let command = parse_length(text, unit).ok().and_then(|l| match *field {
                        Field::Margin { page, side } => {
                            pagesize::margin_command(doc, page.then_some(current), side, l, linked)
                        }
                        Field::Bleed(side) => pagesize::bleed_command(doc, side, l, linked),
                        _ => None,
                    });
                    (command, Some(*field))
                }
                Edit::Text(field @ Field::Grid { page, which }, text) => {
                    let count = text.trim().parse::<u32>().ok();
                    let gap = parse_length(text, unit).ok();
                    (pagesize::grid_command(doc, page.then_some(current), *which, count, gap), Some(*field))
                }
                Edit::FacingPages(on) => (
                    (*on != doc.facing_pages).then_some(document::edit::Command::SetFacingPages { on: *on }),
                    None,
                ),
                _ => return false,
            }
        };
        let done = command.is_some_and(|command| {
            let session = &mut *self.session.borrow_mut();
            session.history.execute(&mut session.doc, command).is_ok()
        });
        if done {
            if matches!(edit, Edit::FacingPages(_)) {
                self.canvas.fit_page();
            }
            self.changed();
        } else if let Some(field) = field {
            // Not understood, outside PDF's limits, or unchanged: show the value again.
            panel.revert(field);
        }
        self.canvas.queue_draw();
        self.update_selection();
        true
    }

    /// Something was typed or picked in the properties panel.
    fn edit_props(self: &Rc<Self>, edit: Edit) {
        let Some(panel) = self.panel.get() else { return };
        if self.edit_page(panel, &edit) {
            return;
        }
        let unit = self.session.borrow().doc.display_unit;
        let linked = panel.linked();
        let edited = match &edit {
            Edit::Text(field, _) => Some(*field),
            _ => None,
        };
        let edit_kind = if matches!(edit, Edit::WidthSizing(_)) { EditKind::Width } else { EditKind::Other };
        let change = match edit {
            Edit::Unit(new_unit) => {
                if new_unit != unit {
                    let done = {
                        let session = &mut *self.session.borrow_mut();
                        session
                            .history
                            .execute(&mut session.doc, document::edit::Command::SetUnit { unit: new_unit })
                            .is_ok()
                    };
                    if done {
                        self.changed();
                    }
                }
                self.update_selection();
                return;
            }
            Edit::Text(field, text) => {
                let length = || parse_length(&text, unit).ok();
                let color = || parse_hex_color(&text);
                let change = match field {
                    Field::X => length().map(Change::X),
                    Field::Y => length().map(Change::Y),
                    Field::W => length().map(|l| Change::W(l, linked)),
                    Field::H => length().map(|l| Change::H(l, linked)),
                    Field::WholeX => length().map(Change::WholeX),
                    Field::WholeY => length().map(Change::WholeY),
                    Field::WholeW => length().map(|l| Change::WholeW(l, linked)),
                    Field::WholeH => length().map(|l| Change::WholeH(l, linked)),
                    Field::Width => length().map(|l| {
                        if l.units() <= 0 {
                            Change::Outline(None)
                        } else {
                            Change::Width(l)
                        }
                    }),
                    Field::CornerSize => length().map(Change::CornerSize),
                    Field::FillHex => color().map(|c| Change::Fill(Some(c))),
                    Field::OutlineHex => color().map(|c| Change::Outline(Some(c))),
                    Field::Columns => text.trim().parse::<u32>().ok().filter(|n| *n > 0)
                        .map(|n| Change::Layout(LayoutChange::Columns(n))),
                    Field::PadTop => length().map(|l| Change::Layout(LayoutChange::Padding(0, l))),
                    Field::PadRight => length().map(|l| Change::Layout(LayoutChange::Padding(1, l))),
                    Field::PadBottom => length().map(|l| Change::Layout(LayoutChange::Padding(2, l))),
                    Field::PadLeft => length().map(|l| Change::Layout(LayoutChange::Padding(3, l))),
                    Field::DocW | Field::DocH | Field::PageW | Field::PageH => None, // see edit_page
                    Field::Margin { .. } | Field::Grid { .. } | Field::Bleed(_) => None, // see edit_page
                    Field::GapH | Field::GapV => {
                        // A column's main gap is the vertical one.
                        let column = self.selected_layout().is_some_and(|l| l.direction == document::model::Direction::Column);
                        let main = (field == Field::GapH) != column;
                        length().map(|l| Change::Layout(if main { LayoutChange::Gap(l) } else { LayoutChange::GapCross(l) }))
                    }
                };
                // Anything not understood simply cancels: the field shows its
                // value again.
                match change {
                    Some(c) => c,
                    None => {
                        panel.revert(field);
                        return;
                    }
                }
            }
            Edit::FillOn(on) => Change::Fill(on.then_some(document::model::Color { r: 217, g: 217, b: 217 })),
            Edit::FillColor(c) => Change::Fill(Some(c)),
            Edit::OutlineOn(on) => Change::Outline(on.then_some(document::model::Color { r: 0, g: 0, b: 0 })),
            Edit::OutlineColor(c) => Change::Outline(Some(c)),
            Edit::Corner(j) => Change::Corner(j),
            Edit::Direction(k) => Change::Layout(LayoutChange::Direction(match k {
                1 => document::model::Direction::Column,
                2 => document::model::Direction::Grid { columns: 2 },
                _ => document::model::Direction::Row,
            })),
            Edit::Wrap(w) => Change::Layout(LayoutChange::Wrap(w)),
            Edit::Align(k) => {
                let a = |v: u32| match v {
                    1 => document::model::ItemAlign::Center,
                    2 => document::model::ItemAlign::End,
                    _ => document::model::ItemAlign::Start,
                };
                Change::Layout(LayoutChange::Align(a(k % 3), a(k / 3)))
            }
            Edit::AutoGap(on) => Change::Layout(LayoutChange::AutoGap(on)),
            Edit::PagePreset { .. } | Edit::PageSideways { .. } | Edit::PageReset | Edit::FacingPages(_) | Edit::OwnAids(_) => {
                return; // see edit_page
            }
            Edit::WidthSizing(k) | Edit::HeightSizing(k) => {
                let s = match k {
                    1 => document::model::Sizing::Fixed,
                    2 => document::model::Sizing::Fill,
                    _ => document::model::Sizing::Hug,
                };
                Change::Layout(if matches!(edit_kind, EditKind::Width) {
                    LayoutChange::Width(s)
                } else {
                    LayoutChange::Height(s)
                })
            }
        };
        let result = {
            let session = &mut *self.session.borrow_mut();
            let tool = self.tool.borrow();
            let ids = tool.selection.ids.clone();
            props::apply(&mut session.doc, &mut session.history, &ids, tool.reference, change)
        };
        match result {
            Ok(true) => {
                self.changed();
                self.update_selection();
            }
            Ok(false) => self.update_selection(),
            Err(e) => {
                self.update_selection();
                show_error(&self.window, "Could not change that", &e.to_string());
            }
        }
        // Show the field's value in full right away (`8` becomes `#888888`,
        // `20+5` becomes `25`), even while the field still has the cursor.
        if let Some(field) = edited {
            panel.revert(field);
        }
    }

    /// The auto layout settings of the selected frame, if one is selected.
    fn selected_layout(&self) -> Option<document::model::Layout> {
        let session = self.session.borrow();
        let tool = self.tool.borrow();
        props::read(&session.doc, &tool.selection.ids, tool.reference).and_then(|p| p.layout)
    }

    /// Where each item of an auto layout frame on this page is (top-left, points).
    fn layout_item_positions(&self) -> std::collections::HashMap<document::model::Id, (f64, f64)> {
        fn walk(objects: &[document::model::Object], out: &mut std::collections::HashMap<document::model::Id, (f64, f64)>) {
            for o in objects {
                if let document::model::ObjectKind::Frame(f) = &o.kind {
                    if f.layout.is_some() {
                        for c in &f.children {
                            if let Some(b) = editor::hit::bounds(c) {
                                out.insert(c.id, (b.left.to_pt(), b.top.to_pt()));
                            }
                        }
                    }
                }
                walk(o.children(), out);
            }
        }
        let session = self.session.borrow();
        let mut out = std::collections::HashMap::new();
        if let Some(page) = session.doc.pages.get(self.canvas.current_page()) {
            walk(&page.objects, &mut out);
        }
        out
    }

    /// How far each sliding item still is from its place (it eases in).
    fn current_slides(&self) -> Vec<(document::model::Id, f64, f64)> {
        let now = std::time::Instant::now();
        let mut slides = self.slides.borrow_mut();
        slides.retain(|_, (_, start)| now.duration_since(*start) < SLIDE_TIME);
        slides
            .iter()
            .map(|(id, ((dx, dy), start))| {
                let t = now.duration_since(*start).as_secs_f64() / SLIDE_TIME.as_secs_f64();
                let left = (1.0 - t).powi(3); // fast at first, gentle at the end
                (*id, dx * left, dy * left)
            })
            .collect()
    }

    /// After the items of auto layout frames may have moved (while dragging
    /// one): let the moved ones slide from where they were seen.
    fn slide_moved_items(self: &Rc<Self>) {
        let now_positions = self.layout_item_positions();
        let still: std::collections::HashMap<_, _> =
            self.current_slides().into_iter().map(|(id, dx, dy)| (id, (dx, dy))).collect();
        let mut moved_any = false;
        {
            let before = self.layout_positions.borrow();
            let mut slides = self.slides.borrow_mut();
            for (id, (x, y)) in &now_positions {
                if let Some((ox, oy)) = before.get(id) {
                    if (ox - x).abs() > 0.01 || (oy - y).abs() > 0.01 {
                        let (rx, ry) = still.get(id).copied().unwrap_or((0.0, 0.0));
                        slides.insert(*id, ((ox + rx - x, oy + ry - y), std::time::Instant::now()));
                        moved_any = true;
                    }
                }
            }
        }
        *self.layout_positions.borrow_mut() = now_positions;
        if moved_any && !self.animating.replace(true) {
            let app = self.clone();
            self.canvas.add_tick_callback(move |_, _| {
                app.update_selection();
                if app.slides.borrow().is_empty() {
                    app.animating.set(false);
                    glib::ControlFlow::Break
                } else {
                    glib::ControlFlow::Continue
                }
            });
        }
    }

    // --- Rulers and guides -------------------------------------------------

    /// Over a ruler? Some(true) = the left ruler (it makes vertical guides),
    /// Some(false) = the top ruler (horizontal guides); None elsewhere (also
    /// the corner where they meet).
    fn ruler_at(&self, wx: f64, wy: f64) -> Option<bool> {
        if !self.settings.borrow().show_rulers {
            return None;
        }
        let r = render::RULER_PX;
        match (wx < r, wy < r) {
            (true, false) => Some(true),
            (false, true) => Some(false),
            _ => None,
        }
    }

    /// The window point as a position on page `page`.
    fn point_on_page(&self, wx: f64, wy: f64, page: usize) -> Option<(Length, Length)> {
        let (cx, cy) = self.canvas.canvas_point(wx, wy)?;
        let session = self.session.borrow();
        let (px, py) = *document::pages::canvas_positions(&session.doc).get(page)?;
        Some((cx - px, cy - py))
    }

    /// The guide under the mouse (if guides are shown), as (page, index, guide).
    fn guide_under(&self, wx: f64, wy: f64) -> Option<editor::guides::FoundGuide> {
        if !self.settings.borrow().show_guides || self.ruler_at(wx, wy).is_some() {
            return None;
        }
        let session = self.session.borrow();
        let (cx, cy) = self.canvas.canvas_point(wx, wy)?;
        let page = document::pages::nearest_page(&session.doc, cx, cy)?;
        let (px, py) = document::pages::canvas_positions(&session.doc)[page];
        let at = ((cx - px).to_pt(), (cy - py).to_pt());
        editor::guides::guide_at(&session.doc, page, at, self.canvas.px_to_pt(3.0))
    }

    /// A press on a ruler starts a new guide; a press on a guide (not
    /// locked) starts moving it. Returns true if so (nothing else happens).
    fn guide_press(&self, wx: f64, wy: f64) -> bool {
        if let Some(vertical) = self.ruler_at(wx, wy) {
            let page = self.canvas.current_page();
            *self.guide_drag.borrow_mut() = Some(GuideDrag {
                existing: None,
                vertical,
                spread: false,
                page,
                at: Length::from_units(0),
                over_ruler: true,
                slant: None,
                grab: (0.0, 0.0),
            });
            return true;
        }
        if self.settings.borrow().lock_guides || self.draw.borrow().is_some() {
            return false;
        }
        let Some(found) = self.guide_under(wx, wy) else { return false };
        // A diagonal guide is held at the point of its line under the mouse.
        let grab = match (found.guide.slant, self.point_on_page(wx, wy, found.page)) {
            (Some(s), Some((x, y))) => {
                let m = (x.to_pt(), y.to_pt());
                let held = document::aids::slant_nearest(&s, m);
                (held.0 - m.0, held.1 - m.1)
            }
            _ => (0.0, 0.0),
        };
        *self.guide_drag.borrow_mut() = Some(GuideDrag {
            existing: Some((found.page, found.index)),
            vertical: found.guide.vertical,
            spread: found.guide.spread,
            page: found.page,
            at: found.guide.at,
            over_ruler: false,
            slant: found.guide.slant,
            grab,
        });
        true
    }

    fn guide_dragging(&self) -> bool {
        self.guide_drag.borrow().is_some()
    }

    /// The guide follows the mouse: snapped to edges, margins, other guides
    /// and objects nearby, otherwise whole steps of the unit. It goes on the
    /// page nearest to the mouse (also a moved guide: dropped over another
    /// page it becomes that page's guide); Ctrl makes a new one a spread guide.
    fn guide_drag_to(&self, wx: f64, wy: f64, ctrl: bool) {
        let over_ruler = self.ruler_at(wx, wy).is_some();
        let Some(mut drag) = self.guide_drag.borrow_mut().take() else { return };
        {
            let session = self.session.borrow();
            if let Some((cx, cy)) = self.canvas.canvas_point(wx, wy) {
                drag.page = document::pages::nearest_page(&session.doc, cx, cy).unwrap_or(drag.page);
            }
        }
        if drag.existing.is_none() {
            drag.spread = ctrl;
        }
        if let (Some((x, y)), Some(slant)) = (self.point_on_page(wx, wy, drag.page), drag.slant) {
            // A diagonal guide moves parallel, through the held point, which
            // snaps like a point (also onto crossings).
            let held_x = Length::from_pt(x.to_pt() + drag.grab.0);
            let held_y = Length::from_pt(y.to_pt() + drag.grab.1);
            let aids = self.tool.borrow().aids;
            let session = self.session.borrow();
            let (hx, hy) = editor::guides::place_point(
                &session.doc,
                drag.page,
                held_x,
                held_y,
                self.snap_distance(),
                self.canvas.unit().step(),
                aids,
                drag.existing,
            );
            drag.slant = Some(document::model::Slant { x: hx, y: hy, ..slant });
        } else if let Some((x, y)) = self.point_on_page(wx, wy, drag.page) {
            let raw = if drag.vertical { x } else { y };
            let aids = self.tool.borrow().aids;
            let session = self.session.borrow();
            drag.at = editor::guides::place(
                &session.doc,
                drag.page,
                drag.vertical,
                raw,
                self.snap_distance(),
                self.canvas.unit().step(),
                aids,
                drag.existing,
            );
        }
        drag.over_ruler = over_ruler;
        *self.guide_drag.borrow_mut() = Some(drag);
        self.update_selection();
    }

    /// Let go: a new guide is placed (not over a ruler), a moved guide goes
    /// to its new place, or is deleted when dropped on a ruler. One undo step.
    fn guide_release(self: &Rc<Self>) {
        let Some(drag) = self.guide_drag.borrow_mut().take() else { return };
        let done = {
            let session = &mut *self.session.borrow_mut();
            let doc = &session.doc;
            let command = match (drag.existing, drag.over_ruler) {
                (None, true) => None,
                (None, false) => editor::guides::add(doc, drag.page, drag.guide()),
                (Some((page, index)), true) => editor::guides::removed(doc, page, index),
                (Some((page, index)), false) => editor::guides::replace(doc, page, index, drag.page, drag.guide()),
            };
            command.is_some_and(|c| session.history.execute(&mut session.doc, c).is_ok())
        };
        if done {
            self.changed();
        }
        self.update_selection();
    }

    /// Esc while placing or moving a guide: nothing changes.
    fn guide_cancel(&self) -> bool {
        let had = self.guide_drag.borrow_mut().take().is_some();
        if had {
            self.update_selection();
        }
        had
    }

    /// The guide being dragged, for drawing: in the current page's positions.
    fn guide_preview(&self, doc: &Document) -> Option<document::model::Guide> {
        let drag = self.guide_drag.borrow();
        let drag = drag.as_ref()?;
        if drag.over_ruler {
            return None;
        }
        let (dx, dy) = document::pages::offset_between(doc, drag.page, self.canvas.current_page().min(doc.pages.len() - 1));
        let mut g = drag.guide();
        match g.slant.as_mut() {
            Some(s) => {
                s.x = s.x + dx;
                s.y = s.y + dy;
            }
            None => g.at = g.at + if g.vertical { dx } else { dy },
        }
        Some(g)
    }

    /// Double-click on a guide: type its exact position (in the unit, from
    /// its page's top-left). The field opens once the click is over (a press
    /// on the canvas would take its keyboard away), with the value selected,
    /// ready for typing; Enter applies, Esc closes. Returns true if there was
    /// a guide.
    fn guide_edit(self: &Rc<Self>, wx: f64, wy: f64) -> bool {
        if self.settings.borrow().lock_guides {
            return false;
        }
        let Some(found) = self.guide_under(wx, wy) else { return false };
        let app = self.clone();
        glib::idle_add_local_once(move || app.open_guide_field(found, wx, wy));
        true
    }

    fn open_guide_field(self: &Rc<Self>, found: editor::guides::FoundGuide, wx: f64, wy: f64) {
        use document::model::Guide;
        let unit = self.canvas.unit();
        let g = found.guide;
        // Where the guide was double-clicked (on its page): the point a new
        // angle turns it around.
        let click = self.point_on_page(wx, wy, found.page).unwrap_or_default();
        let pivot = match g.slant {
            Some(s) => {
                let p = document::aids::slant_nearest(&s, (click.0.to_pt(), click.1.to_pt()));
                (Length::from_pt(p.0), Length::from_pt(p.1))
            }
            None if g.vertical => (g.at, click.1),
            None => (click.0, g.at),
        };
        let degrees = match g.slant {
            Some(s) => s.degrees(),
            None if g.vertical => 90.0,
            None => 0.0,
        };
        let angle_text = {
            let t = format!("{degrees:.3}");
            t.trim_end_matches('0').trim_end_matches('.').to_string()
        };
        let grid = gtk::Grid::builder().row_spacing(4).column_spacing(6).build();
        let label = |t: &str| gtk::Label::builder().label(t).xalign(0.0).build();
        let field = |t: String| gtk::Entry::builder().text(t).width_chars(9).build();
        // Straight: its position; diagonal: the point it runs through.
        let (first, second) = match g.slant {
            Some(s) => (field(unit.format(s.x)), Some(field(unit.format(s.y)))),
            None => (field(unit.format(g.at)), None),
        };
        let angle = field(angle_text.clone());
        let mut row = 0;
        grid.attach(&label(if second.is_some() { "X" } else { "Position" }), 0, row, 1, 1);
        grid.attach(&first, 1, row, 1, 1);
        grid.attach(&label(unit.name()), 2, row, 1, 1);
        if let Some(second) = &second {
            row += 1;
            grid.attach(&label("Y"), 0, row, 1, 1);
            grid.attach(second, 1, row, 1, 1);
            grid.attach(&label(unit.name()), 2, row, 1, 1);
        }
        row += 1;
        grid.attach(&label("Angle"), 0, row, 1, 1);
        grid.attach(&angle, 1, row, 1, 1);
        grid.attach(&label("\u{00B0}"), 2, row, 1, 1);
        grid.set_margin_top(4);
        grid.set_margin_bottom(4);
        grid.set_margin_start(4);
        grid.set_margin_end(4);
        let popover = gtk::Popover::builder().child(&grid).build();
        popover.set_parent(&self.canvas);
        popover.set_pointing_to(Some(&gdk::Rectangle::new(wx as i32, wy as i32, 1, 1)));
        let apply = {
            let (app, popover, first, second, angle) = (self.clone(), popover.clone(), first.clone(), second.clone(), angle.clone());
            Rc::new(move || {
                // Sums work like in the size fields (90+45, 360/7, ...).
                let new_angle = parse_length(&angle.text(), document::units::Unit::Mm).ok().map(|l| l.to_mm());
                let command = {
                    let session = app.session.borrow();
                    let doc = &session.doc;
                    match (g.slant, &second) {
                        // Diagonal: the point and the angle.
                        (Some(_), Some(second)) => {
                            let x = parse_length(&first.text(), unit).ok();
                            let y = parse_length(&second.text(), unit).ok();
                            match (x, y, new_angle) {
                                (Some(x), Some(y), Some(a)) => editor::guides::replace(
                                    doc, found.page, found.index, found.page, Guide::at_angle(x, y, a, g.spread),
                                ),
                                _ => None,
                            }
                        }
                        // Straight: a new angle turns it around the double-clicked
                        // point; otherwise the position (also onto another page).
                        _ => {
                            let at = parse_length(&first.text(), unit).ok();
                            let changed_angle = new_angle.filter(|a| (a - degrees).abs() > 1e-9);
                            match (at, changed_angle) {
                                (Some(at), Some(a)) => {
                                    let p = if g.vertical { (at, pivot.1) } else { (pivot.0, at) };
                                    editor::guides::replace(doc, found.page, found.index, found.page, Guide::at_angle(p.0, p.1, a, g.spread))
                                }
                                (Some(at), None) => editor::guides::set_position(doc, found.page, found.index, at),
                                _ => None,
                            }
                        }
                    }
                };
                let done = command.is_some_and(|c| {
                    let session = &mut *app.session.borrow_mut();
                    session.history.execute(&mut session.doc, c).is_ok()
                });
                if done {
                    app.changed();
                    app.update_selection();
                }
                popover.popdown();
            })
        };
        let mut fields = vec![first.clone(), angle.clone()];
        if let Some(second) = &second {
            fields.push(second.clone());
        }
        for entry in &fields {
            // Enter is caught directly, before anything else can take it.
            let keys = gtk::EventControllerKey::new();
            keys.set_propagation_phase(gtk::PropagationPhase::Capture);
            let (apply, popover) = (apply.clone(), popover.clone());
            keys.connect_key_pressed(move |_, key, _, _| match key {
                gdk::Key::Return | gdk::Key::KP_Enter => {
                    apply();
                    glib::Propagation::Stop
                }
                gdk::Key::Escape => {
                    popover.popdown();
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            });
            entry.add_controller(keys);
        }
        popover.connect_closed(|p| p.unparent());
        popover.popup();
        first.grab_focus();
        first.select_region(0, -1);
    }

    /// Give the current page a guide grid (replacing its previous grid), or
    /// remove it (None). One undo step.
    fn set_guide_grid(self: &Rc<Self>, grid: Option<document::model::GuideGrid>) {
        let page = self.canvas.current_page();
        let done = {
            let session = &mut *self.session.borrow_mut();
            editor::guides::set_grid(&session.doc, page, grid)
                .is_some_and(|c| session.history.execute(&mut session.doc, c).is_ok())
        };
        if done {
            self.changed();
            self.update_selection();
        }
    }

    /// Remove the current page's hand-made guides (one undo step).
    fn clear_guides(self: &Rc<Self>) {
        let page = self.canvas.current_page();
        let done = {
            let session = &mut *self.session.borrow_mut();
            editor::guides::clear(&session.doc, page)
                .is_some_and(|c| session.history.execute(&mut session.doc, c).is_ok())
        };
        if done {
            self.changed();
            self.update_selection();
        }
    }

    /// A ready-made guide grid in the current page's margins: halves,
    /// thirds, golden ratio (`pattern`), or `columns` columns with the page's
    /// column gap. It adapts to the page and replaces the previous grid.
    fn preset_guides(self: &Rc<Self>, pattern: Option<document::model::GridPattern>, columns: u32) {
        use document::model::{GridFit, GridPattern, GuideGrid};
        let pattern = pattern.unwrap_or_else(|| {
            let session = self.session.borrow();
            let page = self.canvas.current_page().min(session.doc.pages.len().saturating_sub(1));
            let gap = document::aids::grid_of(&session.doc, page).column_gap;
            GridPattern::Divide { columns, column_gap: gap, rows: 1, row_gap: Length::from_units(0) }
        });
        self.set_guide_grid(Some(GuideGrid { pattern, fit: GridFit::Margins }));
    }

    /// Page > Create guides: a guide grid of columns and rows (with gaps) in
    /// the margins or the page; it adapts and replaces the previous grid.
    fn create_guides_dialog(self: &Rc<Self>) {
        let unit = self.canvas.unit();
        let dialog = gtk::Window::builder()
            .title("Create guides")
            .transient_for(&self.window)
            .modal(true)
            .resizable(false)
            .build();
        let grid = gtk::Grid::builder()
            .row_spacing(6)
            .column_spacing(8)
            .margin_top(12)
            .margin_bottom(12)
            .margin_start(12)
            .margin_end(12)
            .build();
        let field = |text: &str| gtk::Entry::builder().text(text).width_chars(8).build();
        // Filled in with the page's grid (if it divides into columns/rows).
        let current = {
            let session = self.session.borrow();
            session.doc.pages.get(self.canvas.current_page()).and_then(|p| p.guide_grid)
        };
        let five = unit.format(document::units::Length::from_mm(5.0));
        let (c0, cg0, r0, rg0, fit0) = match current {
            Some(document::model::GuideGrid {
                pattern: document::model::GridPattern::Divide { columns, column_gap, rows, row_gap },
                fit,
            }) => (columns.to_string(), unit.format(column_gap), rows.to_string(), unit.format(row_gap), fit),
            _ => ("2".to_string(), five.clone(), "1".to_string(), five, document::model::GridFit::Margins),
        };
        let (cols, col_gap, rows, row_gap) = (field(&c0), field(&cg0), field(&r0), field(&rg0));
        let label = |t: &str| gtk::Label::builder().label(t).xalign(0.0).build();
        grid.attach(&label("Columns"), 0, 0, 1, 1);
        grid.attach(&cols, 1, 0, 1, 1);
        grid.attach(&label(&format!("Gap ({})", unit.name())), 2, 0, 1, 1);
        grid.attach(&col_gap, 3, 0, 1, 1);
        grid.attach(&label("Rows"), 0, 1, 1, 1);
        grid.attach(&rows, 1, 1, 1, 1);
        grid.attach(&label(&format!("Gap ({})", unit.name())), 2, 1, 1, 1);
        grid.attach(&row_gap, 3, 1, 1, 1);
        let fit = gtk::DropDown::from_strings(&["Margins", "Page"]);
        fit.set_selected(if fit0 == document::model::GridFit::Page { 1 } else { 0 });
        grid.attach(&label("Fit to"), 0, 2, 1, 1);
        grid.attach(&fit, 1, 2, 3, 1);
        let note = label("The grid adapts when the page size or margins change,\nand replaces this page's previous grid.");
        note.add_css_class("dim-label");
        grid.attach(&note, 0, 3, 4, 1);
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        buttons.set_halign(gtk::Align::End);
        let cancel = gtk::Button::with_label("Cancel");
        let create = gtk::Button::with_label("Create");
        create.add_css_class("suggested-action");
        buttons.append(&cancel);
        buttons.append(&create);
        grid.attach(&buttons, 0, 4, 4, 1);
        dialog.set_child(Some(&grid));
        {
            let d = dialog.clone();
            cancel.connect_clicked(move |_| d.close());
        }
        {
            let (app, d) = (self.clone(), dialog.clone());
            create.connect_clicked(move |_| {
                let window = app.window.clone();
                let count = |e: &gtk::Entry| e.text().trim().parse::<u32>().ok().filter(|n| (1..=1000).contains(n));
                let gap = |e: &gtk::Entry| parse_length(&e.text(), unit).ok().filter(|l| l.units() >= 0);
                let (Some(c), Some(cg), Some(r), Some(rg)) = (count(&cols), gap(&col_gap), count(&rows), gap(&row_gap)) else {
                    show_error(&window, "Could not create guides", "Columns and rows go from 1 to 1000; gaps cannot be negative.");
                    return;
                };
                let fit = if fit.selected() == 1 { document::model::GridFit::Page } else { document::model::GridFit::Margins };
                let pattern = document::model::GridPattern::Divide { columns: c, column_gap: cg, rows: r, row_gap: rg };
                app.set_guide_grid(Some(document::model::GuideGrid { pattern, fit }));
                d.close();
            });
        }
        dialog.present();
    }

    /// Things snap only to the layout aids that are shown.
    fn apply_aid_settings(&self) {
        let st = self.settings.borrow();
        let aids = editor::snap::AidSnap { margins: st.show_margins, bleed: st.show_bleed, guides: st.show_guides };
        self.tool.borrow_mut().aids = aids;
        if let Some(draw) = self.draw.borrow_mut().as_mut() {
            draw.aids = aids;
        }
    }

    /// Remember the snapping and reference point choices for next time.
    fn save_view_settings(&self) {
        let mut settings = self.settings.borrow().clone();
        {
            let tool = self.tool.borrow();
            settings.snapping = tool.snapping;
            settings.reference_point = tool.reference;
        }
        if let Err(e) = settings.save() {
            eprintln!("Could not save the settings: {e}");
        }
        *self.settings.borrow_mut() = settings;
    }

    /// Choose a tool: None = Select, or a shape to draw.
    fn set_tool(self: &Rc<Self>, shape: Option<Shape>) {
        if self.draw.borrow().as_ref().is_some_and(|d| d.is_drawing()) {
            return; // not in the middle of drawing
        }
        self.finish_text_edit();
        *self.draw.borrow_mut() = shape.map(DrawTool::new);
        self.apply_aid_settings();
        self.canvas
            .set_cursor_from_name(Some(match shape {
                Some(Shape::Text) => "text",
                Some(_) => "crosshair",
                None => "default",
            }));
        for (button, s) in self.tool_buttons.borrow().iter() {
            if (*s == shape) != button.is_active() {
                button.set_active(*s == shape);
            }
        }
        self.hovered.set(None);
        self.update_selection();
    }

    // --- Typing in text frames (Step 12d) --------------------------------

    /// Start typing in a text frame: the cursor at `index`, or all its text
    /// selected. The canvas takes the keyboard (with the input method, so
    /// dead keys and other keyboard layouts work).
    fn begin_text_edit(self: &Rc<Self>, id: document::model::Id, index: usize, select_all: bool) {
        let edit = {
            let session = self.session.borrow();
            editor::text_edit::TextEdit::new(&session.doc, id, index, select_all)
        };
        let Some(edit) = edit else { return };
        *self.editing.borrow_mut() = Some(edit);
        {
            let mut tool = self.tool.borrow_mut();
            tool.clear();
            tool.selection.ids = vec![id];
        }
        self.settle_on_page();
        self.canvas.set_focusable(true);
        self.canvas.grab_focus();
        self.im.focus_in();
        self.canvas.set_cursor_from_name(Some("text"));
        self.update_selection();
    }

    fn is_editing_text(&self) -> bool {
        self.editing.borrow().is_some()
    }

    /// Stop typing (Esc, a click elsewhere, another tool). The frame stays
    /// selected; a frame left without text is removed.
    fn finish_text_edit(self: &Rc<Self>) {
        let Some(edit) = self.editing.borrow_mut().take() else { return };
        self.im.focus_out();
        self.im.reset();
        let deleted = {
            let session = &mut *self.session.borrow_mut();
            edit.finish(&mut session.doc, &mut session.history)
        };
        if deleted {
            self.tool.borrow_mut().clear();
            self.changed();
        } else {
            self.sync_page_list();
        }
        self.canvas.set_cursor_from_name(Some("default"));
        self.update_selection();
    }

    /// Run a change on the text being edited; save and redraw if it changed.
    fn text_change(self: &Rc<Self>, f: impl FnOnce(&mut editor::text_edit::TextEdit, &mut Document, &mut document::history::History) -> bool) {
        let changed = {
            let mut editing = self.editing.borrow_mut();
            let Some(edit) = editing.as_mut() else { return };
            let session = &mut *self.session.borrow_mut();
            f(edit, &mut session.doc, &mut session.history)
        };
        if changed {
            self.typed();
        }
        self.update_selection();
    }

    /// Move the cursor (Shift: extend the selection).
    fn text_move(&self, how: document::text::CaretMove, extend: bool) {
        if let Some(edit) = self.editing.borrow_mut().as_mut() {
            edit.move_caret(&self.session.borrow().doc, how, extend);
        }
        self.update_selection();
    }

    /// A click (n = 1, 2, 3: place the cursor, select the word, the
    /// paragraph) inside the frame being edited.
    fn text_click(&self, wx: f64, wy: f64, n: i32, extend: bool) {
        let Some(at) = self.canvas.page_point(wx, wy) else { return };
        if let Some(edit) = self.editing.borrow_mut().as_mut() {
            let doc = &self.session.borrow().doc;
            match n {
                1 => edit.click(doc, at, extend),
                2 => edit.select_around(doc, at, false),
                3 => edit.select_around(doc, at, true),
                _ => edit.select_all(doc),
            }
        }
        self.canvas.grab_focus();
        self.update_selection();
    }

    /// Is a window point inside the frame being edited?
    fn in_edited_text(&self, wx: f64, wy: f64) -> bool {
        let Some(at) = self.canvas.page_point(wx, wy) else { return false };
        self.editing
            .borrow()
            .as_ref()
            .is_some_and(|e| e.contains(&self.session.borrow().doc, at, self.tolerance()))
    }

    /// Double-click on a text frame (not editing): start typing there.
    fn text_double_click(self: &Rc<Self>, wx: f64, wy: f64) -> bool {
        let Some(at) = self.canvas.page_point(wx, wy) else { return false };
        let found = {
            let session = self.session.borrow();
            editor::text_edit::text_frame_at(&session.doc, self.canvas.current_page(), at, self.tolerance())
        };
        let Some(id) = found else { return false };
        // Inside a group the first double-click selects the text frame (going
        // into the group); typing starts with the next click on it.
        if self.tool.borrow().selection.ids != [id] {
            return false;
        }
        self.begin_text_edit(id, 0, false);
        self.text_click(wx, wy, 1, false);
        true
    }

    /// Enter with one text frame selected: start typing, all text selected.
    fn edit_selected_text(self: &Rc<Self>) -> bool {
        let id = {
            let tool = self.tool.borrow();
            let session = self.session.borrow();
            match tool.selection.ids.as_slice() {
                [id] if matches!(session.doc.find_object(*id).map(|o| &o.kind), Some(document::model::ObjectKind::Text(_))) => Some(*id),
                _ => None,
            }
        };
        let Some(id) = id else { return false };
        self.begin_text_edit(id, 0, true);
        true
    }

    /// Ctrl+C / Ctrl+X while typing: the selected text, with its styles for
    /// this app and as plain text for others.
    fn text_copy(self: &Rc<Self>, cut: bool) {
        let data = self.editing.borrow().as_ref().and_then(|e| e.copy(&self.session.borrow().doc));
        let Some((plain, json)) = data else { return };
        let provider = gdk::ContentProvider::new_union(&[
            gdk::ContentProvider::for_bytes(editor::text_edit::TEXT_MIME, &glib::Bytes::from_owned(json.into_bytes())),
            gdk::ContentProvider::for_value(&plain.to_value()),
        ]);
        if let Err(e) = self.window.clipboard().set_content(Some(&provider)) {
            show_error(&self.window, "Could not copy", &e.to_string());
            return;
        }
        if cut {
            self.text_change(|e, doc, history| e.delete(doc, history, false));
        }
    }

    /// Ctrl+V while typing: our text with its styles, or plain text from
    /// another program in the style at the cursor.
    fn text_paste(self: &Rc<Self>) {
        let clipboard = self.window.clipboard();
        let app = self.clone();
        glib::MainContext::default().spawn_local(async move {
            if clipboard.formats().contain_mime_type(editor::text_edit::TEXT_MIME) {
                if let Ok((stream, _)) = clipboard.read_future(&[editor::text_edit::TEXT_MIME], glib::Priority::DEFAULT).await {
                    let memory = gio::MemoryOutputStream::new_resizable();
                    let flags = gio::OutputStreamSpliceFlags::CLOSE_SOURCE | gio::OutputStreamSpliceFlags::CLOSE_TARGET;
                    if memory.splice_future(&stream, flags, glib::Priority::DEFAULT).await.is_ok() {
                        let bytes = memory.steal_as_bytes();
                        if let Ok(json) = std::str::from_utf8(&bytes) {
                            let json = json.to_string();
                            app.text_change(move |e, doc, history| e.paste_story(doc, history, &json));
                            return;
                        }
                    }
                }
            }
            if let Ok(Some(text)) = clipboard.read_text_future().await {
                let text = text.to_string();
                app.text_change(move |e, doc, history| e.paste_text(doc, history, &text));
            }
        });
    }

    /// Ctrl+B bold, Ctrl+I italic, Ctrl+Shift+> / < size up / down by 1 pt:
    /// on the text being typed (its selection, or what is typed next) or on
    /// the selected text frames. False if there is no text to change.
    fn text_style_key(self: &Rc<Self>, key: gdk::Key) -> bool {
        use editor::text_style::{toggle_bold, toggle_italic, change_chars, CharChange};
        let ids = self.tool.borrow().selection.ids.clone();
        let changed = {
            let session = &mut *self.session.borrow_mut();
            let mut editing = self.editing.borrow_mut();
            let edit = editing.as_mut();
            if edit.is_none() && editor::text_style::text_frames(&session.doc, &ids).is_empty() {
                return false;
            }
            let (doc, history) = (&mut session.doc, &mut session.history);
            match key {
                gdk::Key::b | gdk::Key::B => toggle_bold(doc, history, &ids, edit),
                gdk::Key::i | gdk::Key::I => toggle_italic(doc, history, &ids, edit),
                gdk::Key::greater | gdk::Key::period => change_chars(doc, history, &ids, edit, &CharChange::SizeBy(Length::from_pt(1.0))),
                gdk::Key::less | gdk::Key::comma => change_chars(doc, history, &ids, edit, &CharChange::SizeBy(Length::from_pt(-1.0))),
                _ => return false,
            }
        };
        if changed {
            self.changed();
        }
        self.update_selection();
        true
    }

    /// Keys while typing in a text frame. Returns false for keys it leaves
    /// alone (typed characters arrive through the input method instead).
    fn text_key(self: &Rc<Self>, key: gdk::Key, ctrl: bool, shift: bool, alt: bool) -> bool {
        use document::text::CaretMove;
        if alt {
            return false;
        }
        if ctrl {
            if matches!(key, gdk::Key::b | gdk::Key::B | gdk::Key::i | gdk::Key::I)
                || (shift && matches!(key, gdk::Key::greater | gdk::Key::period | gdk::Key::less | gdk::Key::comma))
            {
                return self.text_style_key(key);
            }
            match key {
                gdk::Key::a | gdk::Key::A => {
                    if let Some(e) = self.editing.borrow_mut().as_mut() {
                        e.select_all(&self.session.borrow().doc);
                    }
                    self.update_selection();
                }
                gdk::Key::c | gdk::Key::C => self.text_copy(false),
                gdk::Key::x | gdk::Key::X => self.text_copy(true),
                gdk::Key::v | gdk::Key::V => self.text_paste(),
                gdk::Key::z | gdk::Key::Z => self.undo(shift),
                gdk::Key::Left | gdk::Key::KP_Left => self.text_move(CaretMove::WordLeft, shift),
                gdk::Key::Right | gdk::Key::KP_Right => self.text_move(CaretMove::WordRight, shift),
                gdk::Key::Home | gdk::Key::KP_Home => self.text_move(CaretMove::TextStart, shift),
                gdk::Key::End | gdk::Key::KP_End => self.text_move(CaretMove::TextEnd, shift),
                gdk::Key::BackSpace => self.text_change(|e, doc, h| e.backspace(doc, h, true)),
                gdk::Key::Delete | gdk::Key::KP_Delete => self.text_change(|e, doc, h| e.delete(doc, h, true)),
                _ => return false,
            }
            return true;
        }
        match key {
            gdk::Key::Escape => self.finish_text_edit(),
            gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter => {
                if shift {
                    self.text_change(|e, doc, h| e.line_break(doc, h));
                } else {
                    self.text_change(|e, doc, h| e.new_paragraph(doc, h));
                }
            }
            gdk::Key::BackSpace => self.text_change(|e, doc, h| e.backspace(doc, h, false)),
            gdk::Key::Delete | gdk::Key::KP_Delete => self.text_change(|e, doc, h| e.delete(doc, h, false)),
            gdk::Key::Left | gdk::Key::KP_Left => self.text_move(CaretMove::Left, shift),
            gdk::Key::Right | gdk::Key::KP_Right => self.text_move(CaretMove::Right, shift),
            gdk::Key::Up | gdk::Key::KP_Up => self.text_move(CaretMove::Up, shift),
            gdk::Key::Down | gdk::Key::KP_Down => self.text_move(CaretMove::Down, shift),
            gdk::Key::Home | gdk::Key::KP_Home => self.text_move(CaretMove::LineStart, shift),
            gdk::Key::End | gdk::Key::KP_End => self.text_move(CaretMove::LineEnd, shift),
            _ => return false,
        }
        true
    }

    // --- The text panel and fonts (Step 12e) --------------------------------

    /// Find the computer's fonts in the background (about a second), then fill
    /// the font list and bring back fonts the open document is missing.
    fn load_font_library(self: &Rc<Self>) {
        let app = self.clone();
        glib::MainContext::default().spawn_local(async move {
            let scanned = gio::spawn_blocking(|| {
                editor::font_library::FontLibrary::scan(&editor::font_library::system_font_dirs())
            })
            .await;
            let Ok(library) = scanned else { return };
            *app.font_library.borrow_mut() = Some(Rc::new(library));
            app.sync_font_list();
            app.find_missing_fonts();
            app.refresh_panel();
        });
    }

    /// Fonts the document's text uses but does not store: taken from this
    /// computer when installed here (they then show again).
    fn find_missing_fonts(self: &Rc<Self>) {
        let Some(library) = self.font_library.borrow().clone() else { return };
        {
            let session = &mut *self.session.borrow_mut();
            editor::text_fonts::find_missing(&mut session.doc, &library);
            document::layout::relayout(&mut session.doc);
        }
        self.canvas.queue_draw();
        self.sync_page_list();
    }

    /// The text settings for the panel, or None without text.
    fn text_info(&self) -> Option<text_panel::TextInfo> {
        let session = self.session.borrow();
        let ids = self.tool.borrow().selection.ids.clone();
        let editing = self.editing.borrow();
        let props = editor::text_style::read(&session.doc, &ids, editing.as_ref())?;
        let library = self.font_library.borrow().clone();
        let (family_label, styles, weight_range) = match (&props.family, &library) {
            (editor::text_style::Value::Same(f), Some(lib)) => {
                let label = if f == document::text::BUILTIN_FILE_FAMILY {
                    editor::text_fonts::BUILTIN_LABEL.to_string()
                } else {
                    f.clone()
                };
                let mut cache = self.font_styles.borrow_mut();
                let (styles, range) = cache
                    .entry(f.clone())
                    .or_insert_with(|| (editor::text_fonts::styles(lib, f), editor::text_fonts::weight_range(lib, f)))
                    .clone();
                (label, styles, range)
            }
            (editor::text_style::Value::Same(f), None) => (f.clone(), Vec::new(), None),
            _ => (String::new(), Vec::new(), None),
        };
        let note = props.family.same().and_then(|f| editor::text_fonts::note(&session.doc, f));
        Some(text_panel::TextInfo { props, family_label, styles, weight_range, note })
    }

    /// The font list in the panel: all families, the recently used first.
    fn sync_font_list(&self) {
        let (Some(tp), Some(lib)) = (self.text_panel.get(), self.font_library.borrow().clone()) else { return };
        let all = editor::text_fonts::families(&lib);
        let recent: Vec<editor::text_fonts::FamilyChoice> = self
            .settings
            .borrow()
            .recent_fonts
            .iter()
            .filter_map(|f| all.iter().find(|c| &c.family == f).cloned())
            .collect();
        tp.set_families(&all, &recent);
    }

    /// Something chosen or typed in the text panel.
    fn text_event(self: &Rc<Self>, event: text_panel::TextEvent) {
        use editor::text_style::{change_chars_joined, change_frames, change_paragraphs, CharChange, FrameChange, ParagraphChange};
        use text_panel::TextEvent;
        let ids = self.tool.borrow().selection.ids.clone();
        let library = self.font_library.borrow().clone();
        let current = self.text_info().map(|i| i.props);
        let (weight, italic) = current
            .as_ref()
            .map_or((400, false), |p| (p.weight.same().copied().unwrap_or(400), p.italic.same().copied().unwrap_or(false)));
        let family = current.as_ref().and_then(|p| p.family.same().cloned());
        // Characters, paragraphs, frames, or nothing (input not understood).
        enum What {
            Chars(CharChange, bool),
            Paragraphs(ParagraphChange),
            Frames(FrameChange),
            None,
        }
        let what = match &event {
            TextEvent::Family(f) => {
                if let Some(lib) = &library {
                    editor::text_fonts::add_to_document(&mut self.session.borrow_mut().doc, lib, f, weight, italic);
                }
                let mut settings = self.settings.borrow().clone();
                settings.recent_fonts.retain(|r| r != f);
                settings.recent_fonts.insert(0, f.clone());
                settings.recent_fonts.truncate(8);
                let _ = settings.save();
                *self.settings.borrow_mut() = settings;
                self.sync_font_list();
                What::Chars(CharChange::Family(f.clone()), false)
            }
            TextEvent::Style(s) => {
                if let (Some(lib), Some(f)) = (&library, &family) {
                    editor::text_fonts::add_to_document(&mut self.session.borrow_mut().doc, lib, f, s.weight, s.italic);
                }
                What::Chars(CharChange::Face { weight: s.weight, italic: s.italic }, false)
            }
            TextEvent::Weight(w) => {
                // A drag of the slider is one undo step.
                let join = self.weight_step.get().is_some() && self.weight_step.get() == self.session.borrow().history.latest_step();
                What::Chars(CharChange::Weight(w.round() as u16), join)
            }
            TextEvent::Size(t) => match editor::input::parse_length(t, Unit::Pt) {
                Ok(l) if l > Length::from_units(0) => What::Chars(CharChange::Size(l), false),
                _ => What::None,
            },
            TextEvent::LineSpacing(t) => text_panel::parse_line_spacing(t).map_or(What::None, |s| What::Paragraphs(ParagraphChange::Spacing(s))),
            TextEvent::Tracking(t) => text_panel::parse_tracking(t).map_or(What::None, |v| What::Chars(CharChange::Tracking(v), false)),
            TextEvent::Hex(t) => editor::input::parse_hex_color(t).map_or(What::None, |c| What::Chars(CharChange::Color(c), false)),
            TextEvent::Color(c) => What::Chars(CharChange::Color(*c), false),
            TextEvent::Align(a) => What::Paragraphs(ParagraphChange::Align(*a)),
            TextEvent::VAlign(v) => What::Frames(FrameChange::VAlign(*v)),
            TextEvent::Sizing(s) => What::Frames(FrameChange::Sizing(*s)),
            TextEvent::StoreWhole(on) => {
                if let Some(f) = &family {
                    editor::text_fonts::set_store_whole(&mut self.session.borrow_mut().doc, f, *on);
                }
                self.changed();
                What::None
            }
        };
        let changed = {
            let session = &mut *self.session.borrow_mut();
            let mut editing = self.editing.borrow_mut();
            let (doc, history) = (&mut session.doc, &mut session.history);
            let done = match &what {
                What::Chars(change, join) => change_chars_joined(doc, history, &ids, editing.as_mut(), change, *join),
                What::Paragraphs(change) => change_paragraphs(doc, history, &ids, editing.as_ref(), *change),
                What::Frames(change) => change_frames(doc, history, &ids, editing.as_ref(), *change),
                What::None => false,
            };
            if let Some(e) = editing.as_mut() {
                // Typing goes on after the change as a new undo step.
                e.break_burst();
            }
            if matches!(what, What::Chars(CharChange::Weight(_), _)) {
                self.weight_step.set(history.latest_step());
            } else {
                self.weight_step.set(None);
            }
            done
        };
        if changed {
            self.changed();
        }
        self.update_selection();
        // While typing, the keyboard goes back to the text.
        if self.is_editing_text() && !matches!(event, TextEvent::Weight(_)) {
            self.canvas.grab_focus();
        }
    }

    fn snap_distance(&self) -> Length {
        Length::from_pt(self.canvas.px_to_pt(SNAP_DISTANCE_PX)).max(Length::from_mm(SNAP_DISTANCE_MM))
    }

    /// Returns false if no drawing tool is chosen.
    fn draw_press(&self, wx: f64, wy: f64, keys: Keys) -> bool {
        if self.draw.borrow().is_none() {
            return false;
        }
        if let Some(page) = self.page_for_press(wx, wy, false) {
            self.switch_page(page);
        }
        let mut draw = self.draw.borrow_mut();
        let Some(tool) = draw.as_mut() else {
            return false;
        };
        tool.step = self.canvas.unit().step();
        if let Some(at) = self.canvas.page_point(wx, wy) {
            let session = self.session.borrow();
            tool.press(&session.doc, self.canvas.current_page(), at, self.snap_distance(), keys);
        }
        drop(draw);
        self.update_selection();
        true
    }

    fn draw_drag(&self, wx: f64, wy: f64, keys: Keys) {
        if let (Some(tool), Some(at)) = (self.draw.borrow_mut().as_mut(), self.canvas.page_point(wx, wy)) {
            let threshold = self.canvas.px_to_pt(DRAG_THRESHOLD_PX);
            tool.drag(at, threshold, self.snap_distance(), keys);
        }
        self.update_selection();
    }

    /// The new shape is made. Back to Select with it selected, unless Shift is
    /// held (then the tool stays for the next shape).
    fn draw_release(self: &Rc<Self>, keep_tool: bool) {
        let made = {
            let session = &mut *self.session.borrow_mut();
            self.draw
                .borrow_mut()
                .as_mut()
                .and_then(|t| t.release(&mut session.doc, &mut session.history))
        };
        if let Some(id) = made {
            {
                let mut tool = self.tool.borrow_mut();
                tool.clear();
                tool.selection.ids = vec![id];
            }
            self.settle_on_page();
            self.changed();
            let is_text = matches!(
                self.session.borrow().doc.find_object(id).map(|o| &o.kind),
                Some(document::model::ObjectKind::Text(_))
            );
            if is_text {
                // A new text frame: back to Select and type right away.
                self.set_tool(None);
                self.begin_text_edit(id, 0, false);
                return;
            }
            if !keep_tool {
                self.set_tool(None);
            } else {
                self.tool.borrow_mut().clear();
            }
        }
        self.update_selection();
    }

    /// The mouse moved (no button down): highlight what a click would select.
    fn hover(&self, wx: f64, wy: f64) {
        self.pointer_at.set(Some((wx, wy)));
        self.canvas.set_pointer(Some((wx, wy)));
        if self.draw.borrow().is_some() {
            return;
        }
        if self.is_editing_text() {
            let inside = self.in_edited_text(wx, wy);
            self.canvas.set_cursor_from_name(Some(if inside { "text" } else { "default" }));
            return;
        }
        // Over a handle: the resize pointer.
        let handle = self.canvas.page_point(wx, wy).and_then(|at| {
            let session = self.session.borrow();
            self.tool
                .borrow()
                .handle_at(&session.doc, at, self.tolerance() * 1.5)
        });
        let guide = if handle.is_none() && !self.settings.borrow().lock_guides {
            self.guide_under(wx, wy).map(|f| match (f.guide.slant, f.guide.vertical) {
                (Some(_), _) => "move",
                (None, true) => "col-resize",
                (None, false) => "row-resize",
            })
        } else {
            None
        };
        self.canvas
            .set_cursor_from_name(Some(guide.unwrap_or(handle.map_or("default", |h| h.cursor()))));
        let page = self.page_for_press(wx, wy, true);
        let found = self.canvas.page_point(wx, wy).zip(page).and_then(|(at, page)| {
            let session = self.session.borrow();
            let current = self.canvas.current_page();
            let (dx, dy) = document::pages::offset_between(&session.doc, current, page);
            let at = (at.0 + dx.to_pt(), at.1 + dy.to_pt());
            let tool = self.tool.borrow();
            if page == current {
                tool.hover(&session.doc, page, at, self.tolerance())
            } else {
                // On another page a click starts there, outside any group.
                editor::select::SelectTool::new().hover(&session.doc, page, at, self.tolerance())
            }
        });
        if self.hovered.replace(found) != found || self.alt_down.get() || self.measure_locked.get() {
            self.update_selection();
        }
    }

    fn unhover(&self) {
        self.pointer_at.set(None);
        self.canvas.set_pointer(None);
        if self.hovered.replace(None).is_some() || self.alt_down.get() || self.measure_locked.get() {
            self.update_selection();
        }
    }

    /// Alt pressed or released: show or hide the distances. Two quick taps
    /// (within 0.4 s, no other key between) lock or unlock them.
    fn set_alt(&self, down: bool) {
        let was = self.alt_down.replace(down);
        if down && !was {
            let now = std::time::Instant::now();
            let quick = self
                .last_alt_tap
                .get()
                .is_some_and(|t| now.duration_since(t) < Duration::from_millis(400));
            if quick {
                self.measure_locked.set(!self.measure_locked.get());
                self.last_alt_tap.set(None);
            } else {
                self.last_alt_tap.set(Some(now));
            }
        }
        if was != down {
            self.update_selection();
        }
    }

    /// The mouse moved: its event says whether Alt is really held. This catches
    /// a release that was reported as another key (Shift+Alt gives "Meta").
    fn alt_from_mouse(&self, held: bool) {
        if self.alt_down.get() != held {
            self.alt_down.set(held);
            self.update_selection();
        }
    }

    /// Any key other than Alt: the next Alt press starts a new double tap.
    fn other_key(&self) {
        self.last_alt_tap.set(None);
    }

    /// Distribute: equal gaps between three or more objects, once.
    fn distribute(self: &Rc<Self>, horizontal: bool) {
        let done = {
            let session = &mut *self.session.borrow_mut();
            let ids = self.tool.borrow().selection.ids.clone();
            editor::align::distribute(&session.doc, &ids, horizontal)
                .is_some_and(|command| session.history.execute(&mut session.doc, command).is_ok())
        };
        if done {
            self.changed();
            self.update_selection();
        }
    }

    /// The box of the object under the mouse, measured on the current page
    /// (it may be on another page).
    fn hovered_bounds(&self, doc: &Document) -> Option<editor::hit::Bounds> {
        let id = self.hovered.get()?;
        let b = editor::hit::bounds(doc.find_object(id)?)?;
        let page = document::pages::page_of_object(doc, id)?;
        let (dx, dy) = document::pages::offset_between(doc, page, self.canvas.current_page());
        Some(editor::hit::Bounds {
            left: b.left + dx,
            top: b.top + dy,
            right: b.right + dx,
            bottom: b.bottom + dy,
        })
    }

    /// The page a press at the window point (wx, wy) works on: the current
    /// page if the point is on its selection (box or handles); otherwise the
    /// nearest page, or the other page of its spread if only that page has
    /// something there (the right page's objects lie on top). With
    /// `with_objects` false, simply the nearest page.
    fn page_for_press(&self, wx: f64, wy: f64, with_objects: bool) -> Option<usize> {
        let session = self.session.borrow();
        let doc = &session.doc;
        let current = self.canvas.current_page();
        let (cx, cy) = self.canvas.canvas_point(wx, wy)?;
        let nearest = document::pages::nearest_page(doc, cx, cy)?;
        if !with_objects {
            return Some(nearest);
        }
        let tol = self.tolerance();
        let at = self.canvas.page_point(wx, wy)?;
        let tool = self.tool.borrow();
        if tool.handle_at(doc, at, tol * 1.5).is_some() {
            return Some(current);
        }
        if let Some((b, _)) = tool.selection_bounds(doc) {
            let inside = at.0 >= b.left.to_pt() - tol
                && at.0 <= b.right.to_pt() + tol
                && at.1 >= b.top.to_pt() - tol
                && at.1 <= b.bottom.to_pt() + tol;
            if inside {
                return Some(current);
            }
        }
        let mut candidates = vec![nearest];
        if let Some((other, _)) = document::pages::partner(doc, nearest) {
            candidates.push(other);
            if document::pages::side(doc, other) == document::pages::Side::Right {
                candidates.reverse();
            }
        }
        let hit = candidates.iter().copied().find(|&page| {
            let (dx, dy) = document::pages::offset_between(doc, current, page);
            let (x, y) = (at.0 + dx.to_pt(), at.1 + dy.to_pt());
            editor::hit::top_most(&doc.pages[page].objects, x, y, tol).is_some()
        });
        Some(hit.unwrap_or(nearest))
    }

    /// Work on another page: the selection (which stays on one page) is
    /// dropped; the picture does not move.
    fn switch_page(&self, page: usize) {
        if page != self.canvas.current_page() {
            self.tool.borrow_mut().clear();
            self.canvas.set_current_page(page);
            self.refresh();
        }
    }

    /// After a move or a new shape: if the selection's center now lies on
    /// another page, it goes there (part of the same undo step).
    fn settle_on_page(&self) {
        let moved = {
            let session = &mut *self.session.borrow_mut();
            let ids = self.tool.borrow().selection.ids.clone();
            let from = self.canvas.current_page();
            document::pages::move_to_page(&session.doc, from, &ids).and_then(|(command, to)| {
                session.history.execute_joined(&mut session.doc, command).ok().map(|_| to)
            })
        };
        if let Some(to) = moved {
            self.canvas.set_current_page(to);
            self.refresh();
        }
    }

    fn tolerance(&self) -> f64 {
        self.canvas.px_to_pt(HIT_TOLERANCE_PX)
    }

    fn press(&self, wx: f64, wy: f64, shift: bool, ctrl: bool) {
        if let Some(page) = self.page_for_press(wx, wy, true) {
            self.switch_page(page);
        }
        // Where the items of auto layout frames are now (for sliding them).
        *self.layout_positions.borrow_mut() = self.layout_item_positions();
        self.tool.borrow_mut().step = self.canvas.unit().step();
        self.hovered.set(None);
        let Some(at) = self.canvas.page_point(wx, wy) else {
            return;
        };
        let page = self.canvas.current_page();
        let tol = self.tolerance();
        let session = self.session.borrow();
        self.tool
            .borrow_mut()
            .press(&session.doc, page, at, tol, shift, ctrl);
        drop(session);
        self.update_selection();
    }

    /// Ctrl: no snapping, no rounding; Shift / Alt while resizing: keep the
    /// proportion / from the center.
    fn drag_to(self: &Rc<Self>, wx: f64, wy: f64, keys: Keys) {
        let Some(at) = self.canvas.page_point(wx, wy) else {
            return;
        };
        let page = self.canvas.current_page();
        let threshold = self.canvas.px_to_pt(DRAG_THRESHOLD_PX);
        let snap_distance = Length::from_pt(self.canvas.px_to_pt(SNAP_DISTANCE_PX))
            .max(Length::from_mm(SNAP_DISTANCE_MM));
        let moved = {
            let mut session = self.session.borrow_mut();
            self.tool
                .borrow_mut()
                .drag_with(&mut session.doc, page, at, threshold, snap_distance, keys)
        };
        if moved {
            if self.tool.borrow().reordering(&self.session.borrow().doc).is_some() {
                self.slide_moved_items();
            }
            // The document now differs from the file: the icon must not say
            // "saved". It is saved when the button is released.
            self.session.borrow_mut().mark_changed();
            self.canvas.queue_draw();
            self.refresh();
        }
        self.update_selection();
    }

    /// How fast the view should scroll for a mouse at (wx, wy), in window
    /// pixels per second: zero away from the edges, faster closer to and
    /// beyond an edge.
    fn edge_speed(&self, wx: f64, wy: f64) -> (f64, f64) {
        let (w, h) = self.canvas.canvas_size();
        let axis = |v: f64, size: f64| {
            let depth = if v < EDGE_ZONE_PX {
                -(EDGE_ZONE_PX - v)
            } else if v > size - EDGE_ZONE_PX {
                v - (size - EDGE_ZONE_PX)
            } else {
                0.0
            };
            if depth == 0.0 {
                return 0.0;
            }
            let t = (depth.abs() / EDGE_ZONE_PX).min(1.0);
            depth.signum() * (EDGE_SPEED_MIN + (EDGE_SPEED_MAX - EDGE_SPEED_MIN) * t * t)
        };
        (axis(wx, w), axis(wy, h))
    }

    /// While something is held (moved, resized, drawn, or a selection box):
    /// near the canvas edge the view scrolls by itself, and the held thing
    /// keeps following the mouse. Only while the button is held, so nothing
    /// moves by accident (two-finger scrolling stays off while holding).
    fn edge_scroll(self: &Rc<Self>, wx: f64, wy: f64, keys: Keys) {
        self.edge_pointer.set(Some((wx, wy, keys)));
        let holding = {
            let tool = self.tool.borrow();
            tool.is_moving()
                || tool.selection_box().is_some()
                || self.draw.borrow().as_ref().is_some_and(|d| d.is_drawing())
        };
        if !holding || self.edge_speed(wx, wy) == (0.0, 0.0) || self.edge_scrolling.replace(true) {
            return;
        }
        let app = self.clone();
        let last = Cell::new(None::<i64>);
        self.canvas.add_tick_callback(move |_, clock| {
            let now = clock.frame_time(); // microseconds
            let Some((wx, wy, keys)) = app.edge_pointer.get() else {
                app.edge_scrolling.set(false);
                return glib::ControlFlow::Break;
            };
            let (vx, vy) = app.edge_speed(wx, wy);
            if (vx, vy) == (0.0, 0.0) {
                app.edge_scrolling.set(false);
                return glib::ControlFlow::Break;
            }
            let dt = last.replace(Some(now)).map_or(0.0, |t| ((now - t) as f64 / 1e6).min(0.05));
            if let Some(v) = app.canvas.view() {
                app.canvas.move_view_to(v.left - vx * dt, v.top - vy * dt);
            }
            // The same window point is now somewhere else on the page.
            if app.draw.borrow().is_some() {
                app.draw_drag(wx, wy, keys);
            } else {
                app.drag_to(wx, wy, keys);
            }
            glib::ControlFlow::Continue
        });
    }

    fn release(self: &Rc<Self>) {
        let recorded = {
            let session = &mut *self.session.borrow_mut();
            self.tool
                .borrow_mut()
                .release_in(&mut session.doc, &mut session.history)
        };
        if recorded {
            self.settle_on_page();
            let memory = self.duplicate_memory.borrow_mut().take();
            self.changed();
            self.remember_move(memory);
        }
        self.update_selection();
    }

    /// The copies of the last Ctrl+D or Ctrl+V were just moved: remember by how much.
    fn remember_move(&self, memory: Option<(Vec<document::model::Id>, Length, Length)>) {
        let tool = self.tool.borrow();
        let Some((dx, dy)) = tool.last_move else { return };
        if let Some((ids, x, y)) = memory {
            if ids == tool.selection.ids {
                *self.duplicate_memory.borrow_mut() = Some((ids, x + dx, y + dy));
            }
        }
        if let Some(p) = self.paste_memory.borrow_mut().as_mut() {
            if p.ids == tool.selection.ids {
                p.moved = (p.moved.0 + dx, p.moved.1 + dy);
            }
        }
    }

    /// Ctrl+C: the selection onto the system clipboard (our JSON, and SVG for
    /// other programs). Returns false if nothing is selected.
    fn copy(&self) -> bool {
        let data = {
            let session = self.session.borrow();
            editor::clipboard::copy(&session.doc, &self.tool.borrow().selection.ids)
        };
        let Some((json, svg)) = data else { return false };
        // Something new on the clipboard: pasting starts at the original place again.
        self.paste_memory.borrow_mut().take();
        let provider = gdk::ContentProvider::new_union(&[
            gdk::ContentProvider::for_bytes(editor::clipboard::MIME, &glib::Bytes::from_owned(json.into_bytes())),
            gdk::ContentProvider::for_bytes(editor::clipboard::SVG_MIME, &glib::Bytes::from_owned(svg.into_bytes())),
        ]);
        if let Err(e) = self.window.clipboard().set_content(Some(&provider)) {
            show_error(&self.window, "Could not copy", &e.to_string());
            return false;
        }
        true
    }

    /// Ctrl+X: copy, then delete (one undo step).
    fn cut(self: &Rc<Self>) {
        if self.copy() {
            self.delete();
        }
    }

    /// Ctrl+V: read DesignApp objects from the clipboard and paste them.
    fn paste(self: &Rc<Self>) {
        let clipboard = self.window.clipboard();
        let app = self.clone();
        glib::MainContext::default().spawn_local(async move {
            let Ok((stream, _)) = clipboard
                .read_future(&[editor::clipboard::MIME], glib::Priority::DEFAULT)
                .await
            else {
                return; // nothing of ours on the clipboard
            };
            let memory = gio::MemoryOutputStream::new_resizable();
            let flags = gio::OutputStreamSpliceFlags::CLOSE_SOURCE | gio::OutputStreamSpliceFlags::CLOSE_TARGET;
            if memory.splice_future(&stream, flags, glib::Priority::DEFAULT).await.is_err() {
                return;
            }
            let bytes = memory.steal_as_bytes();
            let Ok(json) = std::str::from_utf8(&bytes) else { return };
            app.paste_json(json);
        });
    }

    fn paste_json(self: &Rc<Self>, json: &str) {
        let page = self.canvas.current_page();
        let visible = self.visible_area();
        // If the last pasted objects were moved, this paste repeats the move
        // (like Ctrl+D); a paste right after a paste keeps the last step.
        let zero = (Length::default(), Length::default());
        let (offset, step) = match self.paste_memory.borrow().as_ref() {
            Some(p) => {
                let step = if p.moved != zero { p.moved } else { p.last_step };
                ((p.applied.0 + step.0, p.applied.1 + step.1), step)
            }
            None => (zero, zero),
        };
        let pasted = {
            let session = &mut *self.session.borrow_mut();
            editor::clipboard::paste(&mut session.doc, page, json, visible, offset).and_then(|(command, ids)| {
                session.history.execute(&mut session.doc, command).ok().map(|()| ids)
            })
        };
        if let Some(ids) = pasted {
            *self.paste_memory.borrow_mut() = Some(PasteMemory {
                ids: ids.clone(),
                applied: offset,
                last_step: step,
                moved: zero,
            });
            {
                let mut tool = self.tool.borrow_mut();
                tool.clear();
                tool.selection.ids = ids;
            }
            self.changed();
            self.update_selection();
        }
    }

    /// The part of the page that is in view.
    fn visible_area(&self) -> Option<editor::hit::Bounds> {
        let view = self.canvas.view()?;
        let (w, h) = self.canvas.canvas_size();
        Some(editor::hit::Bounds::from_corners(view.to_page(0.0, 0.0), view.to_page(w, h)))
    }

    /// Ctrl+G: put the selection into a group; Ctrl+Shift+G: take groups apart.
    fn group(self: &Rc<Self>, apart: bool) {
        let ids = self.tool.borrow().selection.ids.clone();
        let result = {
            let session = &mut *self.session.borrow_mut();
            let made = if apart {
                editor::group::ungroup(&session.doc, &ids)
            } else {
                editor::group::group(&mut session.doc, &ids).map(|(c, g)| (c, vec![g]))
            };
            made.and_then(|(command, select)| {
                session.history.execute(&mut session.doc, command).ok().map(|()| select)
            })
        };
        if let Some(select) = result {
            {
                let mut tool = self.tool.borrow_mut();
                tool.selection.ids = select;
            }
            self.changed();
            self.update_selection();
        }
    }

    /// Shift+A: put the selection into a new auto layout frame.
    fn auto_layout(self: &Rc<Self>) {
        let ids = self.tool.borrow().selection.ids.clone();
        let step = self.canvas.unit().step();
        let made = {
            let session = &mut *self.session.borrow_mut();
            editor::autolayout::wrap(&mut session.doc, &ids, step).and_then(|(command, frame)| {
                session.history.execute(&mut session.doc, command).ok().map(|()| frame)
            })
        };
        if let Some(frame) = made {
            {
                let mut tool = self.tool.borrow_mut();
                tool.selection.ids = vec![frame];
            }
            self.changed();
            self.update_selection();
        }
    }

    /// Alt+A/D/W/S/H/V: align the selection (to the page if it is one object).
    fn align(self: &Rc<Self>, how: editor::align::Align) {
        let page = self.canvas.current_page();
        let done = {
            let session = &mut *self.session.borrow_mut();
            let ids = self.tool.borrow().selection.ids.clone();
            editor::align::align(&session.doc, page, &ids, how)
                .is_some_and(|command| session.history.execute(&mut session.doc, command).is_ok())
        };
        if done {
            self.changed();
            self.update_selection();
        }
    }

    /// Ctrl+D: a copy of the selection right above it. If the last copies were
    /// moved, the new ones are moved the same way (like Figma).
    fn duplicate(self: &Rc<Self>) {
        let ids = self.tool.borrow().selection.ids.clone();
        if ids.is_empty() {
            return;
        }
        let zero = Length::default();
        let offset = match self.duplicate_memory.borrow().as_ref() {
            Some((copies, x, y)) if *copies == ids => (*x, *y),
            _ => (zero, zero),
        };
        let made = {
            let session = &mut *self.session.borrow_mut();
            editor::clipboard::duplicate(&mut session.doc, &ids, offset).and_then(|(command, new)| {
                session.history.execute(&mut session.doc, command).ok().map(|()| new)
            })
        };
        if let Some(new_ids) = made {
            {
                let mut tool = self.tool.borrow_mut();
                tool.selection.ids = new_ids.clone();
                tool.last_move = None;
            }
            self.changed();
            *self.duplicate_memory.borrow_mut() = Some((new_ids, offset.0, offset.1));
            self.update_selection();
        }
    }

    fn double_click(self: &Rc<Self>, wx: f64, wy: f64) {
        if self.draw.borrow().is_none() && self.guide_edit(wx, wy) {
            return;
        }
        if self.draw.borrow().is_none() && self.text_double_click(wx, wy) {
            return;
        }
        let Some(at) = self.canvas.page_point(wx, wy) else {
            return;
        };
        let page = self.canvas.current_page();
        let tol = self.tolerance();
        let session = self.session.borrow();
        self.tool.borrow_mut().double_click(&session.doc, page, at, tol);
        drop(session);
        self.update_selection();
    }

    fn escape(self: &Rc<Self>) {
        if self.guide_cancel() {
            return;
        }
        // Drawing: stop drawing; a drawing tool without drawing: back to Select.
        let drawing = self.draw.borrow().as_ref().map(|d| d.is_drawing());
        match drawing {
            Some(true) => {
                if let Some(d) = self.draw.borrow_mut().as_mut() {
                    d.cancel();
                }
                self.update_selection();
                return;
            }
            Some(false) => {
                self.set_tool(None);
                return;
            }
            None => {}
        }
        let moved_back = {
            let mut session = self.session.borrow_mut();
            self.tool.borrow_mut().escape(&mut session.doc)
        };
        if moved_back {
            // Back to how it was; save so the file surely matches again.
            self.changed();
        }
        self.update_selection();
    }

    /// Arrow keys. Returns false if nothing is selected.
    fn nudge(self: &Rc<Self>, dx: Length, dy: Length) -> bool {
        let done = {
            let session = &mut *self.session.borrow_mut();
            self.tool
                .borrow_mut()
                .nudge(&mut session.doc, &mut session.history, dx, dy)
        };
        if done {
            let memory = self.duplicate_memory.borrow_mut().take();
            self.changed();
            self.remember_move(memory);
            self.update_selection();
        }
        done
    }

    fn delete(self: &Rc<Self>) -> bool {
        let done = {
            let session = &mut *self.session.borrow_mut();
            self.tool
                .borrow_mut()
                .delete(&mut session.doc, &mut session.history)
        };
        if done {
            self.changed();
            self.update_selection();
        }
        done
    }

    fn undo(self: &Rc<Self>, redo: bool) {
        if self.tool.borrow().is_moving() {
            return;
        }
        let result = {
            let session = &mut *self.session.borrow_mut();
            if redo {
                session.history.redo(&mut session.doc)
            } else {
                session.history.undo(&mut session.doc)
            }
        };
        match result {
            Ok(true) => {
                let gone = self
                    .editing
                    .borrow_mut()
                    .as_mut()
                    .is_some_and(|e| !e.refresh(&self.session.borrow().doc));
                if gone {
                    self.editing.borrow_mut().take();
                    self.im.focus_out();
                }
                self.tool
                    .borrow_mut()
                    .forget_missing(&self.session.borrow().doc);
                // The selection may now be on another page (an undone move
                // between pages): work on that page.
                let page = {
                    let session = self.session.borrow();
                    let first = self.tool.borrow().selection.ids.first().copied();
                    first.and_then(|id| document::pages::page_of_object(&session.doc, id))
                };
                if let Some(page) = page {
                    self.canvas.set_current_page(page);
                } else if self.canvas.current_page() >= self.canvas.page_count() {
                    // An added page was taken back: show the last page.
                    self.canvas.show_page(i64::MAX);
                }
                self.changed();
                self.update_selection();
            }
            Ok(false) => {}
            Err(e) => show_error(
                &self.window,
                "Could not undo",
                &format!("{e}\n\nThe undo history was cleared; the document is unchanged."),
            ),
        }
    }
}

/// A family's styles and weight range (a variable font's lightest and heaviest).
type FamilyStyles = (Vec<editor::text_fonts::StyleChoice>, Option<(f32, f32)>);

/// The width of the properties panel on the right (window pixels).
const RIGHT_PANEL_WIDTH: i32 = 300;

/// The keys that change how a shape is drawn.
fn keys_of(state: gdk::ModifierType) -> Keys {
    Keys {
        shift: state.contains(gdk::ModifierType::SHIFT_MASK),
        alt: state.contains(gdk::ModifierType::ALT_MASK),
        ctrl: state.contains(gdk::ModifierType::CONTROL_MASK),
    }
}


/// Register a menu action with a keyboard shortcut (none if `accel` is empty).
fn add_action(app: &gtk::Application, name: &str, accel: &str, f: impl Fn() + 'static) {
    let action = gio::SimpleAction::new(name, None);
    action.connect_activate(move |_, _| f());
    app.add_action(&action);
    if !accel.is_empty() {
        app.set_accels_for_action(&format!("app.{name}"), &[accel]);
    }
}

fn build_menu_bar() -> gio::Menu {
    let main_section = gio::Menu::new();
    main_section.append(Some("_New"), Some("app.new"));
    main_section.append(Some("_Open\u{2026}"), Some("app.open"));
    main_section.append(Some("_Save now"), Some("app.save"));
    main_section.append(Some("Save a _copy\u{2026}"), Some("app.save-copy"));

    let library_section = gio::Menu::new();
    library_section.append(Some("Choose _library folder\u{2026}"), Some("app.choose-library"));

    let quit_section = gio::Menu::new();
    quit_section.append(Some("_Quit"), Some("app.quit"));

    let file_menu = gio::Menu::new();
    file_menu.append_section(None, &main_section);
    file_menu.append_section(None, &library_section);
    file_menu.append_section(None, &quit_section);

    let edit_menu = gio::Menu::new();
    edit_menu.append(Some("_Undo  (Ctrl+Z)"), Some("app.undo"));
    edit_menu.append(Some("_Redo  (Ctrl+Shift+Z)"), Some("app.redo"));
    edit_menu.append(Some("Cu_t  (Ctrl+X)"), Some("app.cut"));
    edit_menu.append(Some("_Copy  (Ctrl+C)"), Some("app.copy"));
    edit_menu.append(Some("_Paste  (Ctrl+V)"), Some("app.paste"));
    edit_menu.append(Some("D_uplicate  (Ctrl+D)"), Some("app.duplicate"));
    edit_menu.append(Some("_Delete  (Delete)"), Some("app.delete"));

    let menubar = gio::Menu::new();
    menubar.append_submenu(Some("_File"), &file_menu);
    menubar.append_submenu(Some("_Edit"), &edit_menu);
    let align_menu = gio::Menu::new();
    align_menu.append(Some("Align left  (Alt+A)"), Some("app.align-left"));
    align_menu.append(Some("Align horizontal centers  (Alt+H)"), Some("app.align-hcenter"));
    align_menu.append(Some("Align right  (Alt+D)"), Some("app.align-right"));
    align_menu.append(Some("Align top  (Alt+W)"), Some("app.align-top"));
    align_menu.append(Some("Align vertical centers  (Alt+V)"), Some("app.align-vcenter"));
    align_menu.append(Some("Align bottom  (Alt+S)"), Some("app.align-bottom"));
    let group_menu = gio::Menu::new();
    group_menu.append(Some("_Group  (Ctrl+G)"), Some("app.group"));
    group_menu.append(Some("_Ungroup  (Ctrl+Shift+G)"), Some("app.ungroup"));
    group_menu.append(Some("Add _auto layout  (Shift+A)"), Some("app.auto-layout"));
    let distribute_menu = gio::Menu::new();
    distribute_menu.append(Some("Distribute horizontally  (Alt+Shift+H)"), Some("app.distribute-h"));
    distribute_menu.append(Some("Distribute vertically  (Alt+Shift+V)"), Some("app.distribute-v"));
    let object_menu = gio::Menu::new();
    object_menu.append_section(None, &group_menu);
    object_menu.append_section(Some("One object: to the page. Several: to each other."), &align_menu);
    object_menu.append_section(Some("Equal gaps (3 or more objects)"), &distribute_menu);
    menubar.append_submenu(Some("_Object"), &object_menu);
    let view_pages = gio::Menu::new();
    view_pages.append(Some("_Previous page"), Some("app.prev-page"));
    view_pages.append(Some("_Next page"), Some("app.next-page"));
    view_pages.append(Some("_First page"), Some("app.first-page"));
    view_pages.append(Some("_Last page"), Some("app.last-page"));
    let view_zoom = gio::Menu::new();
    view_zoom.append(Some("_Fit page"), Some("app.fit-page"));
    let view_snap = gio::Menu::new();
    view_snap.append(Some("_Snapping  (hold Ctrl to move freely)"), Some("app.snapping"));
    view_snap.append(Some("_Clip content to pages"), Some("app.clip-content"));
    let view_aids = gio::Menu::new();
    view_aids.append(Some("Show _rulers  (Ctrl+R)"), Some("app.show-rulers"));
    view_aids.append(Some("Show _margins"), Some("app.show-margins"));
    view_aids.append(Some("Show _bleed"), Some("app.show-bleed"));
    view_aids.append(Some("Show _guides  (Ctrl+;)"), Some("app.show-guides"));
    view_aids.append(Some("_Lock guides"), Some("app.lock-guides"));
    let view_menu = gio::Menu::new();
    view_menu.append_section(None, &view_pages);
    view_menu.append_section(None, &view_zoom);
    view_menu.append_section(None, &view_snap);
    view_menu.append_section(None, &view_aids);
    menubar.append_submenu(Some("_View"), &view_menu);
    let page_menu = gio::Menu::new();
    let page_actions = gio::Menu::new();
    page_actions.append(Some("_Add page after  (Ctrl+Shift+N)"), Some("app.page-add"));
    page_actions.append(Some("D_uplicate page  (Ctrl+Shift+D)"), Some("app.page-duplicate"));
    page_actions.append(Some("_Delete page"), Some("app.page-delete"));
    page_menu.append_section(None, &page_actions);
    let page_view = gio::Menu::new();
    page_view.append(Some("_Facing pages on/off"), Some("app.facing-pages"));
    page_menu.append_section(None, &page_view);
    let page_guides = gio::Menu::new();
    page_guides.append(Some("_Create guides\u{2026}"), Some("app.guides-create"));
    let presets = gio::Menu::new();
    presets.append(Some("Halves"), Some("app.guides-halves"));
    presets.append(Some("Thirds"), Some("app.guides-thirds"));
    presets.append(Some("Golden ratio"), Some("app.guides-golden"));
    presets.append(Some("6 columns"), Some("app.guides-6"));
    presets.append(Some("12 columns"), Some("app.guides-12"));
    page_guides.append_submenu(Some("Ready-made _guides (in the margins)"), &presets);
    page_guides.append(Some("Remove the guide grid"), Some("app.guides-clear-grid"));
    page_guides.append(Some("Clear hand-made guides on this page"), Some("app.guides-clear"));
    page_menu.append_section(None, &page_guides);
    menubar.append_submenu(Some("_Page"), &page_menu);
    menubar
}

// ---------------------------------------------------------------------------
// The window
// ---------------------------------------------------------------------------

/// Open the window, with the file at `path` or a new document.
pub fn run(path: Option<PathBuf>) {
    let app = gtk::Application::builder()
        .application_id("org.designapp.DesignApp")
        .build();
    app.connect_activate(move |app| build_ui(app, path.clone()));
    // Pass no command-line arguments on to GTK; our own commands are handled in main.rs.
    let _ = app.run_with_args(&["designapp"]);
}

/// The point that zoom should keep fixed: the mouse pointer, or the canvas center.
fn anchor(pointer: &Cell<Option<(f64, f64)>>, canvas: &Canvas) -> (f64, f64) {
    match pointer.get() {
        Some(p) => p,
        None => {
            let (w, h) = canvas.canvas_size();
            (w / 2.0, h / 2.0)
        }
    }
}

/// The left panel: the document's name and save icon on top, the pages below.
fn build_left_panel(
    name_label: &gtk::EditableLabel,
    save_icon: &gtk::Button,
    page_list: &gtk::ScrolledWindow,
) -> gtk::Box {
    name_label.set_hexpand(true);
    name_label.set_tooltip_text(Some("The document's name. Click to rename."));
    save_icon.add_css_class("flat");

    let header = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    header.set_margin_start(8);
    header.set_margin_end(4);
    header.set_margin_top(6);
    header.set_margin_bottom(6);
    header.append(name_label);
    header.append(save_icon);

    let pages_title = gtk::Label::builder()
        .label("Pages")
        .xalign(0.0)
        .margin_start(8)
        .margin_top(6)
        .margin_bottom(2)
        .build();
    pages_title.add_css_class("dim-label");


    let panel = gtk::Box::new(gtk::Orientation::Vertical, 0);
    panel.set_size_request(PANEL_WIDTH, -1);
    // The name field stretches inside the panel; the panel itself must not
    // stretch along with it (it would take half the window).
    panel.set_hexpand(false);
    panel.append(&header);
    panel.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    panel.append(&pages_title);
    panel.append(page_list);
    panel
}

fn build_ui(gtk_app: &gtk::Application, path: Option<PathBuf>) {
    let settings = Settings::load();
    let session = Rc::new(RefCell::new(Session::new(
        blank_document(),
        settings.library.as_deref(),
    )));
    let canvas = Canvas::new(session.clone());
    canvas.set_hexpand(true);
    canvas.set_vexpand(true);

    let name_label = gtk::EditableLabel::new("");
    let save_icon = gtk::Button::with_label("");
    // The page list reports to the app, which exists only later.
    let app_slot: Rc<std::cell::OnceCell<std::rc::Weak<App>>> = Rc::default();
    let page_list = {
        let slot = app_slot.clone();
        PageList::new(Rc::new(move |event| {
            // After the click is finished (the list may be rebuilt).
            let slot = slot.clone();
            glib::idle_add_local_once(move || {
                if let Some(app) = slot.get().and_then(|w| w.upgrade()) {
                    app.page_event(event);
                }
            });
        }))
    };
    let panel = build_left_panel(&name_label, &save_icon, &page_list.scroller);

    let status = gtk::Label::builder()
        .label("x        -        y        -    zoom -")
        .xalign(0.0)
        .margin_start(8)
        .margin_top(4)
        .margin_bottom(4)
        .build();
    status.add_css_class("monospace");

    let middle = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    middle.append(&panel);
    middle.append(&gtk::Separator::new(gtk::Orientation::Vertical));
    middle.append(&canvas);

    let layout = gtk::Box::new(gtk::Orientation::Vertical, 0);
    layout.append(&gtk::PopoverMenuBar::from_model(Some(&build_menu_bar())));
    let toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    toolbar.set_margin_start(6);
    toolbar.set_margin_top(2);
    toolbar.set_margin_bottom(2);
    layout.append(&toolbar);
    layout.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    layout.append(&middle);
    let selection_label = gtk::Label::builder()
        .xalign(1.0)
        .hexpand(true)
        .margin_end(8)
        .build();
    selection_label.add_css_class("monospace");
    let status_row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    status_row.append(&status);
    status_row.append(&selection_label);
    layout.append(&status_row);

    let window = gtk::ApplicationWindow::builder()
        .application(gtk_app)
        .title("DesignApp")
        .default_width(1100)
        .default_height(750)
        .child(&layout)
        .build();

    let app = Rc::new(App {
        window: window.clone(),
        canvas: canvas.clone(),
        session,
        settings: RefCell::new(settings),
        save_timer: RefCell::new(None),
        asked_about_problem: Cell::new(false),
        closing_anyway: Cell::new(false),
        name_label: name_label.clone(),
        save_icon: save_icon.clone(),
        page_list: page_list.clone(),
        status_line: RefCell::new(None),
        tool: RefCell::new(SelectTool::new()),
        selection_label: selection_label.clone(),
        hovered: Cell::new(None),
        draw: RefCell::new(None),
        editing: RefCell::new(None),
        im: gtk::IMMulticontext::new(),
        text_dragging: Cell::new(false),
        list_timer: RefCell::new(None),
        font_library: RefCell::new(None),
        text_panel: std::cell::OnceCell::new(),
        font_styles: RefCell::new(std::collections::HashMap::new()),
        weight_step: Cell::new(None),
        tool_buttons: RefCell::new(Vec::new()),
        panel: std::cell::OnceCell::new(),
        duplicate_memory: RefCell::new(None),
        paste_memory: RefCell::new(None),
        alt_down: Cell::new(false),
        measure_locked: Cell::new(false),
        last_alt_tap: Cell::new(None),
        slides: RefCell::new(Default::default()),
        layout_positions: RefCell::new(Default::default()),
        animating: Cell::new(false),
        edge_pointer: Cell::new(None),
        guide_drag: RefCell::new(None),
        edge_scrolling: Cell::new(false),
        pointer_at: Cell::new(None),
    });

    // The properties panel on the right.
    {
        let a = app.clone();
        let on_edit: Rc<dyn Fn(Edit)> = Rc::new(move |e| a.edit_props(e));
        let p = Panel::new(on_edit);
        middle.append(&gtk::Separator::new(gtk::Orientation::Vertical));
        // The panel scrolls when it is taller than the window (text settings,
        // the open font list).
        // One fixed width whatever is shown, so the canvas (and the view)
        // never jumps when the selection changes.
        let scroller = gtk::ScrolledWindow::builder()
            // External: no scrollbar, and the panel's width never depends
            // on what it shows.
            .hscrollbar_policy(gtk::PolicyType::External)
            .propagate_natural_width(false)
            .width_request(RIGHT_PANEL_WIDTH)
            .hexpand(false)
            .child(&p.root)
            .build();
        middle.append(&scroller);
        let a = app.clone();
        let tp = text_panel::TextPanel::new(Rc::new(move |e| a.text_event(e)));
        p.add_text_section(&tp.root);
        tp.show(None);
        let _ = app.panel.set(p);
        let _ = app.text_panel.set(tp);
        app.load_font_library();
    }

    {
        let mut tool = app.tool.borrow_mut();
        let settings = app.settings.borrow();
        tool.snapping = settings.snapping;
        tool.reference = settings.reference_point;
    }
    app.apply_aid_settings();

    // View > Snapping: a check box in the menu.
    {
        let initial = app.tool.borrow().snapping;
        let action = gio::SimpleAction::new_stateful("snapping", None, &initial.to_variant());
        let a = app.clone();
        action.connect_activate(move |action, _| {
            let on = !action.state().and_then(|v| v.get::<bool>()).unwrap_or(true);
            action.set_state(&on.to_variant());
            a.tool.borrow_mut().snapping = on;
            a.save_view_settings();
        });
        gtk_app.add_action(&action);
    }
    // Show margins / bleed / guides, lock guides: switches, remembered.
    for (name, accel, get, set) in [
        ("show-margins", "", (|s: &Settings| s.show_margins) as fn(&Settings) -> bool, (|s: &mut Settings, on| s.show_margins = on) as fn(&mut Settings, bool)),
        ("show-bleed", "", |s: &Settings| s.show_bleed, |s: &mut Settings, on| s.show_bleed = on),
        ("show-guides", "<Control>semicolon", |s: &Settings| s.show_guides, |s: &mut Settings, on| s.show_guides = on),
        ("lock-guides", "", |s: &Settings| s.lock_guides, |s: &mut Settings, on| s.lock_guides = on),
        ("show-rulers", "<Control>r", |s: &Settings| s.show_rulers, |s: &mut Settings, on| s.show_rulers = on),
    ] {
        let initial = get(&app.settings.borrow());
        let action = gio::SimpleAction::new_stateful(name, None, &initial.to_variant());
        let a = app.clone();
        action.connect_activate(move |action, _| {
            let on = !action.state().and_then(|v| v.get::<bool>()).unwrap_or(false);
            action.set_state(&on.to_variant());
            set(&mut a.settings.borrow_mut(), on);
            a.save_view_settings();
            a.apply_aid_settings();
            a.update_selection();
            a.canvas.queue_draw();
        });
        gtk_app.add_action(&action);
        if !accel.is_empty() {
            gtk_app.set_accels_for_action(&format!("app.{name}"), &[accel]);
        }
    }
    {
        let initial = app.settings.borrow().clip_content;
        let action = gio::SimpleAction::new_stateful("clip-content", None, &initial.to_variant());
        let a = app.clone();
        action.connect_activate(move |action, _| {
            let on = !action.state().and_then(|v| v.get::<bool>()).unwrap_or(false);
            action.set_state(&on.to_variant());
            a.settings.borrow_mut().clip_content = on;
            a.save_view_settings();
            a.update_selection();
            a.canvas.queue_draw();
        });
        gtk_app.add_action(&action);
    }

    // The reference point: a 3 x 3 grid of small buttons in the status line.
    {
        let grid = gtk::Grid::new();
        grid.set_valign(gtk::Align::Center);
        grid.set_margin_end(8);
        grid.set_tooltip_text(Some(
            "Reference point: which point of the selection the x and y numbers \
             show, and which point lands on whole millimetres when you drag.",
        ));
        // Drawn as characters (□ and ■), so they show in every theme.
        let current = app.tool.borrow().reference;
        let buttons: Rc<RefCell<Vec<(gtk::Button, RefPoint)>>> = Rc::new(RefCell::new(Vec::new()));
        let mark = |b: &gtk::Button, chosen: bool| {
            b.set_label(if chosen { "\u{25A0}" } else { "\u{25A1}" });
        };
        for (i, point) in RefPoint::ALL.into_iter().enumerate() {
            let button = gtk::Button::new();
            button.add_css_class("flat");
            button.set_has_frame(false);
            button.set_tooltip_text(Some(&format!("Reference point: {}", point.name())));
            mark(&button, point == current);
            let a = app.clone();
            let all = buttons.clone();
            button.connect_clicked(move |_| {
                a.tool.borrow_mut().reference = point;
                for (b, p) in all.borrow().iter() {
                    mark(b, *p == point);
                }
                a.save_view_settings();
                a.update_selection();
            });
            grid.attach(&button, (i % 3) as i32, (i / 3) as i32, 1, 1);
            buttons.borrow_mut().push((button, point));
        }
        status_row.append(&grid);
    }

    // The toolbar: Select, Rectangle, Ellipse, Line (keys V, R, O, L).
    {
        let mut first: Option<gtk::ToggleButton> = None;
        for (label, tip, shape) in [
            ("\u{2196} Select", "Select and move (V)", None),
            ("\u{25AD} Rectangle", "Draw a rectangle (R)", Some(Shape::Rectangle)),
            ("\u{25EF} Ellipse", "Draw an ellipse (O)", Some(Shape::Ellipse)),
            ("\u{2571} Line", "Draw a line (L)", Some(Shape::Line)),
            ("T Text", "Add text (T): click for a line that grows, drag for a width", Some(Shape::Text)),
        ] {
            let button = gtk::ToggleButton::with_label(label);
            button.set_tooltip_text(Some(tip));
            button.add_css_class("flat");
            if let Some(f) = &first {
                button.set_group(Some(f));
            } else {
                first = Some(button.clone());
            }
            button.set_active(shape.is_none());
            let a = app.clone();
            button.connect_toggled(move |b| {
                if b.is_active() {
                    a.set_tool(shape);
                }
            });
            toolbar.append(&button);
            app.tool_buttons.borrow_mut().push((button, shape));
        }
    }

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
                Some((mx, my, unit)) => status.set_text(&format!(
                    "x {mx:>8} {unit}   y {my:>8} {unit}   zoom {zoom:.0}%   {page}"
                )),
                None => status.set_text(&format!(
                    "x        -        y        -    zoom {zoom:.0}%   {page}"
                )),
            }
        })
    };
    *app.status_line.borrow_mut() = Some(update_status.clone());

    // Renaming: when editing the name ends, use the new text.
    {
        let app = app.clone();
        name_label.connect_notify_local(Some("editing"), move |label, _| {
            if !label.is_editing() {
                let text = label.text();
                if text != app.session.borrow().name() {
                    app.rename(&text);
                }
            }
        });
    }
    {
        let app = app.clone();
        save_icon.connect_clicked(move |_| app.fix_save_problem());
    }
    let _ = app_slot.set(Rc::downgrade(&app));

    // Mouse position.
    let motion = gtk::EventControllerMotion::new();
    {
        let pointer = pointer.clone();
        let update = update_status.clone();
        let a = app.clone();
        motion.connect_motion(move |controller, x, y| {
            pointer.set(Some((x, y)));
            update();
            a.alt_from_mouse(
                controller
                    .current_event_state()
                    .contains(gdk::ModifierType::ALT_MASK),
            );
            a.hover(x, y);
        });
    }
    {
        let pointer = pointer.clone();
        let update = update_status.clone();
        let a = app.clone();
        motion.connect_leave(move |_| {
            pointer.set(None);
            update();
            a.unhover();
        });
    }
    canvas.add_controller(motion);

    // True while the left button holds or drags something (selecting, moving,
    // drawing). Scrolling and pinching are ignored then: on a touchpad a second
    // finger or the palm can count as a two-finger scroll and move the page
    // under the held object.
    let holding: Rc<Cell<bool>> = Rc::new(Cell::new(false));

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
        let holding = holding.clone();
        pinch.connect_scale_changed(move |gesture, scale| {
            if holding.get() {
                return;
            }
            let step = scale / last.get();
            last.set(scale);
            if !step.is_finite() || step <= 0.0 {
                return;
            }
            let (px, py) = gesture
                .bounding_box_center()
                .unwrap_or_else(|| anchor(&pointer, &canvas));
            canvas.zoom_at(step.powf(PINCH_SPEED), px, py);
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
        let holding = holding.clone();
        scroll.connect_scroll(move |ctrl, dx, dy| {
            if holding.get() {
                return glib::Propagation::Stop;
            }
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
                let factor = (-dy * k).exp();
                let (px, py) = anchor(&pointer, &canvas);
                canvas.zoom_at(factor, px, py);
            } else if let Some(v) = canvas.view() {
                let speed = if wheel {
                    WHEEL_PAN_STEP
                } else {
                    TOUCHPAD_PAN_SPEED
                };
                canvas.move_view_to(v.left - dx * speed, v.top - dy * speed);
            }
            update();
            glib::Propagation::Stop
        });
    }
    canvas.add_controller(scroll);

    // Middle-button drag, or Space + left-button drag, pans.
    // A left-button drag (without Space) selects and moves objects.
    let drag = gtk::GestureDrag::builder().button(0).build();
    let drag_origin: Rc<Cell<(f64, f64)>> = Rc::new(Cell::new((0.0, 0.0)));
    let drag_start: Rc<Cell<(f64, f64)>> = Rc::new(Cell::new((0.0, 0.0)));
    let selecting = holding.clone();
    {
        let a = app.clone();
        let origin = drag_origin.clone();
        let start = drag_start.clone();
        let space = space_down.clone();
        let selecting = selecting.clone();
        drag.connect_drag_begin(move |gesture, x, y| {
            // Clicking the page finishes typing in a panel field (it then
            // applies), and a layer rename in progress.
            gtk::prelude::GtkWindowExt::set_focus(&a.window, gtk::Widget::NONE);
            a.page_list.finish_rename();
            if let Some(v) = a.canvas.view() {
                origin.set((v.left, v.top));
            }
            start.set((x, y));
            let select = gesture.current_button() == 1 && !space.get();
            selecting.set(select);
            // Typing: a press inside the frame works on its text (the click
            // handler places the cursor; dragging selects); outside, typing ends.
            if select && a.is_editing_text() {
                if a.in_edited_text(x, y) {
                    a.text_dragging.set(true);
                    a.canvas.grab_focus();
                    return;
                }
                a.finish_text_edit();
            }
            if select {
                let state = gesture.current_event_state();
                // A ruler or a guide: place or move a guide.
                if a.guide_press(x, y) {
                    return;
                }
                if !a.draw_press(x, y, keys_of(state)) {
                    a.press(
                        x,
                        y,
                        state.contains(gdk::ModifierType::SHIFT_MASK),
                        state.contains(gdk::ModifierType::CONTROL_MASK),
                    );
                }
            }
        });
    }
    {
        let a = app.clone();
        let origin = drag_origin.clone();
        let start = drag_start.clone();
        let space = space_down.clone();
        let selecting = selecting.clone();
        let update = update_status.clone();
        drag.connect_drag_update(move |gesture, dx, dy| {
            if a.text_dragging.get() {
                let (sx, sy) = start.get();
                if let (Some(at), Some(edit)) = (a.canvas.page_point(sx + dx, sy + dy), a.editing.borrow_mut().as_mut()) {
                    edit.click(&a.session.borrow().doc, at, true);
                }
                a.update_selection();
                return;
            }
            if selecting.get() {
                let (sx, sy) = start.get();
                let state = gesture.current_event_state();
                a.canvas.set_pointer(Some((sx + dx, sy + dy)));
                if a.guide_dragging() {
                    a.pointer_at.set(Some((sx + dx, sy + dy)));
                    a.guide_drag_to(sx + dx, sy + dy, state.contains(gdk::ModifierType::CONTROL_MASK));
                    return;
                }
                if a.draw.borrow().is_some() {
                    a.draw_drag(sx + dx, sy + dy, keys_of(state));
                } else {
                    a.drag_to(sx + dx, sy + dy, keys_of(state));
                }
                a.edge_scroll(sx + dx, sy + dy, keys_of(state));
                return;
            }
            let button = gesture.current_button();
            if button == 2 || (button == 1 && space.get()) {
                let (ox, oy) = origin.get();
                a.canvas.move_view_to(ox + dx, oy + dy);
                update();
            }
        });
    }
    {
        let a = app.clone();
        let selecting = selecting.clone();
        drag.connect_drag_end(move |gesture, _, _| {
            a.edge_pointer.set(None);
            if a.text_dragging.replace(false) {
                selecting.set(false);
                return;
            }
            if selecting.replace(false) {
                if a.guide_dragging() {
                    a.guide_release();
                } else if a.draw.borrow().is_some() {
                    let shift = gesture
                        .current_event_state()
                        .contains(gdk::ModifierType::SHIFT_MASK);
                    a.draw_release(shift);
                } else {
                    a.release();
                }
            }
        });
    }
    canvas.add_controller(drag);

    // Double-click enters a group.
    let clicks = gtk::GestureClick::builder().button(1).build();
    {
        let a = app.clone();
        clicks.connect_pressed(move |gesture, n_press, x, y| {
            if a.is_editing_text() && a.in_edited_text(x, y) {
                let shift = gesture.current_event_state().contains(gdk::ModifierType::SHIFT_MASK);
                a.text_click(x, y, n_press, shift);
                return;
            }
            if n_press == 2 {
                a.double_click(x, y);
            } else if n_press >= 3 {
                // The click after a double-click that went into a group:
                // typing starts in the text frame it selected.
                a.text_double_click(x, y);
            }
        });
    }
    canvas.add_controller(clicks);

    // File menu and its keyboard shortcuts.
    {
        let a = app.clone();
        add_action(gtk_app, "new", "<Control>n", move || a.new_document());
    }
    {
        let a = app.clone();
        add_action(gtk_app, "open", "<Control>o", move || a.open());
    }
    {
        let a = app.clone();
        add_action(gtk_app, "save", "<Control>s", move || a.save());
    }
    {
        let a = app.clone();
        add_action(gtk_app, "save-copy", "<Control><Shift>s", move || a.save_copy());
    }
    {
        let a = app.clone();
        add_action(gtk_app, "choose-library", "", move || a.choose_library(|_| {}));
    }
    {
        let window = window.clone();
        add_action(gtk_app, "quit", "<Control>q", move || window.close());
    }

    // Edit menu (the keys are handled with the page keys below, so they do
    // not take Ctrl+Z or Delete away from text fields).
    {
        let a = app.clone();
        add_action(gtk_app, "undo", "", move || a.undo(false));
    }
    {
        let a = app.clone();
        add_action(gtk_app, "redo", "", move || a.undo(true));
    }
    {
        let a = app.clone();
        add_action(gtk_app, "delete", "", move || {
            a.delete();
        });
    }
    {
        let a = app.clone();
        add_action(gtk_app, "cut", "", move || a.cut());
    }
    {
        let a = app.clone();
        add_action(gtk_app, "copy", "", move || {
            a.copy();
        });
    }
    {
        let a = app.clone();
        add_action(gtk_app, "paste", "", move || a.paste());
    }
    {
        let a = app.clone();
        add_action(gtk_app, "duplicate", "", move || a.duplicate());
    }
    {
        let a = app.clone();
        add_action(gtk_app, "group", "", move || a.group(false));
    }
    {
        let a = app.clone();
        add_action(gtk_app, "distribute-h", "", move || a.distribute(true));
    }
    {
        let a = app.clone();
        add_action(gtk_app, "distribute-v", "", move || a.distribute(false));
    }
    {
        let a = app.clone();
        add_action(gtk_app, "ungroup", "", move || a.group(true));
    }
    {
        let a = app.clone();
        add_action(gtk_app, "auto-layout", "", move || a.auto_layout());
    }
    for (name, how) in [
        ("align-left", editor::align::Align::Left),
        ("align-hcenter", editor::align::Align::HCenter),
        ("align-right", editor::align::Align::Right),
        ("align-top", editor::align::Align::Top),
        ("align-vcenter", editor::align::Align::VCenter),
        ("align-bottom", editor::align::Align::Bottom),
    ] {
        let a = app.clone();
        add_action(gtk_app, name, "", move || a.align(how));
    }

    // View menu: moving between pages, and fitting the page.
    {
        let a = app.clone();
        add_action(gtk_app, "prev-page", "", move || a.step_page(-1));
    }
    {
        let a = app.clone();
        add_action(gtk_app, "next-page", "", move || a.step_page(1));
    }
    {
        let a = app.clone();
        add_action(gtk_app, "first-page", "", move || a.go_to_page(0));
    }
    {
        let a = app.clone();
        add_action(gtk_app, "last-page", "", move || a.go_to_page(i64::MAX));
    }
    {
        let a = app.clone();
        add_action(gtk_app, "fit-page", "<Control>0", move || a.fit_page());
    }
    {
        let a = app.clone();
        add_action(gtk_app, "facing-pages", "", move || a.toggle_facing_pages());
    }
    {
        let a = app.clone();
        add_action(gtk_app, "page-add", "<Control><Shift>n", move || a.add_page(false));
    }
    {
        let a = app.clone();
        add_action(gtk_app, "guides-create", "", move || a.create_guides_dialog());
    }
    for (name, preset) in [
        ("guides-halves", Some(document::model::GridPattern::Halves)),
        ("guides-thirds", Some(document::model::GridPattern::Thirds)),
        ("guides-golden", Some(document::model::GridPattern::Golden)),
        ("guides-6", None),
        ("guides-12", None),
    ] {
        let a = app.clone();
        let columns = if name == "guides-6" { 6 } else { 12 };
        add_action(gtk_app, name, "", move || a.preset_guides(preset, columns));
    }
    {
        let a = app.clone();
        add_action(gtk_app, "guides-clear-grid", "", move || a.set_guide_grid(None));
    }
    {
        let a = app.clone();
        add_action(gtk_app, "guides-clear", "", move || a.clear_guides());
    }

    {
        let a = app.clone();
        add_action(gtk_app, "page-duplicate", "<Control><Shift>d", move || a.add_page(true));
    }
    {
        let a = app.clone();
        add_action(gtk_app, "page-delete", "", move || a.delete_page());
    }

    // Keyboard for the page view: Space (for Space + drag), 0 fits the page,
    // Page Up/Down and Home/End change pages. These keys are looked at before
    // any other part of the window, except while typing (for example the name),
    // where they keep their normal text meaning.
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    {
        let a = app.clone();
        let space = space_down.clone();
        keys.connect_key_pressed(move |_, key, _, state| {
            let focus = gtk::prelude::GtkWindowExt::focus(&a.window);
            let typing = focus.as_ref().is_some_and(|w| w.is::<gtk::Editable>());
            let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
            let shift = state.contains(gdk::ModifierType::SHIFT_MASK);
            let alt = state.contains(gdk::ModifierType::ALT_MASK);
            // Ctrl+Z in a panel field: the first press only drops what was
            // typed; the next one leaves the field and undoes the last change.
            let in_panel = focus
                .as_ref()
                .zip(a.panel.get())
                .is_some_and(|(w, p)| p.contains(w));
            if typing && in_panel && ctrl && !alt && matches!(key, gdk::Key::z | gdk::Key::Z) {
                if let Some(p) = a.panel.get() {
                    if !shift && p.revert_focused() {
                        return glib::Propagation::Stop;
                    }
                    p.revert_all();
                }
                gtk::prelude::GtkWindowExt::set_focus(&a.window, gtk::Widget::NONE);
                a.undo(shift);
                return glib::Propagation::Stop;
            }
            if typing {
                return glib::Propagation::Proceed;
            }
            // Typing in a text frame: its keys first; characters come through
            // the input method on the canvas.
            if a.is_editing_text() {
                return if a.text_key(key, ctrl, shift, alt) {
                    glib::Propagation::Stop
                } else {
                    glib::Propagation::Proceed
                };
            }

            if matches!(key, gdk::Key::Alt_L | gdk::Key::Alt_R) {
                a.set_alt(true);
                return glib::Propagation::Proceed;
            }
            a.other_key();
            // Distribute (equal gaps, once): Alt+Shift+H / Alt+Shift+V, and
            // also Ctrl+Alt+H / Ctrl+Alt+V (sources disagree on Figma's keys).
            if alt && (shift != ctrl) && matches!(key, gdk::Key::h | gdk::Key::H | gdk::Key::v | gdk::Key::V) {
                a.distribute(matches!(key, gdk::Key::h | gdk::Key::H));
                return glib::Propagation::Stop;
            }
            // Alignment (Figma's keys): Alt+A left, Alt+D right, Alt+W top,
            // Alt+S bottom, Alt+H horizontal centers, Alt+V vertical centers.
            if alt && !ctrl && !shift {
                use editor::align::Align;
                let how = match key {
                    gdk::Key::a | gdk::Key::A => Some(Align::Left),
                    gdk::Key::d | gdk::Key::D => Some(Align::Right),
                    gdk::Key::w | gdk::Key::W => Some(Align::Top),
                    gdk::Key::s | gdk::Key::S => Some(Align::Bottom),
                    gdk::Key::h | gdk::Key::H => Some(Align::HCenter),
                    gdk::Key::v | gdk::Key::V => Some(Align::VCenter),
                    _ => None,
                };
                if let Some(how) = how {
                    a.align(how);
                    return glib::Propagation::Stop;
                }
            }
            // Shift+A: auto layout.
            if shift && !ctrl && !alt && matches!(key, gdk::Key::a | gdk::Key::A) {
                a.auto_layout();
                return glib::Propagation::Stop;
            }
            // Group / ungroup.
            if ctrl && !alt && matches!(key, gdk::Key::g | gdk::Key::G) {
                a.group(shift);
                return glib::Propagation::Stop;
            }
            // Text styles on selected text frames: Ctrl+B, Ctrl+I, Ctrl+Shift+> / <.
            if ctrl && !alt {
                let style_key = (!shift && matches!(key, gdk::Key::b | gdk::Key::B | gdk::Key::i | gdk::Key::I))
                    || (shift && matches!(key, gdk::Key::greater | gdk::Key::period | gdk::Key::less | gdk::Key::comma));
                if style_key && a.text_style_key(key) {
                    return glib::Propagation::Stop;
                }
            }
            // Clipboard and duplicate (text fields keep their own copy and paste).
            if ctrl && !alt && !shift {
                match key {
                    gdk::Key::c | gdk::Key::C => {
                        a.copy();
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::x | gdk::Key::X => {
                        a.cut();
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::v | gdk::Key::V => {
                        a.paste();
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::d | gdk::Key::D => {
                        a.duplicate();
                        return glib::Propagation::Stop;
                    }
                    _ => {}
                }
            }
            // Undo / redo: Ctrl+Z, Ctrl+Shift+Z.
            if ctrl && !alt && matches!(key, gdk::Key::z | gdk::Key::Z) {
                a.undo(shift);
                return glib::Propagation::Stop;
            }
            // Arrow keys move the selection: 1 mm, with Shift 10 mm.
            if !alt {
                // Ctrl: 1/10, Shift: 10 times, plain: 1 step of the document's
                // unit (0.1 / 1 / 10 mm, pt; 0.01 / 0.1 / 1 in).
                let (fine, normal, big) = a.canvas.unit().nudges();
                let step = if ctrl {
                    fine
                } else if shift {
                    big
                } else {
                    normal
                };
                let zero = Length::from_units(0);
                let moved = match key {
                    gdk::Key::Left | gdk::Key::KP_Left => Some(a.nudge(-step, zero)),
                    gdk::Key::Right | gdk::Key::KP_Right => Some(a.nudge(step, zero)),
                    gdk::Key::Up | gdk::Key::KP_Up => Some(a.nudge(zero, -step)),
                    gdk::Key::Down | gdk::Key::KP_Down => Some(a.nudge(zero, step)),
                    _ => None,
                };
                if moved == Some(true) {
                    return glib::Propagation::Stop;
                }
            }
            if ctrl || alt || shift {
                return glib::Propagation::Proceed;
            }
            match key {
                gdk::Key::v | gdk::Key::V => a.set_tool(None),
                gdk::Key::r | gdk::Key::R => a.set_tool(Some(Shape::Rectangle)),
                gdk::Key::o | gdk::Key::O => a.set_tool(Some(Shape::Ellipse)),
                gdk::Key::l | gdk::Key::L => a.set_tool(Some(Shape::Line)),
                gdk::Key::t | gdk::Key::T => a.set_tool(Some(Shape::Text)),
                gdk::Key::Return | gdk::Key::KP_Enter if a.edit_selected_text() => {}
                gdk::Key::Escape => a.escape(),
                gdk::Key::Delete | gdk::Key::KP_Delete | gdk::Key::BackSpace
                    if gtk::prelude::GtkWindowExt::focus(&a.window).is_some_and(|w| a.page_list.contains(&w)) =>
                {
                    a.delete_page();
                }
                gdk::Key::Delete | gdk::Key::KP_Delete | gdk::Key::BackSpace => {
                    if !a.delete() {
                        return glib::Propagation::Proceed;
                    }
                }
                gdk::Key::space => space.set(true),
                gdk::Key::_0 | gdk::Key::KP_0 => a.fit_page(),
                gdk::Key::Page_Up | gdk::Key::KP_Page_Up => a.step_page(-1),
                gdk::Key::Page_Down | gdk::Key::KP_Page_Down => a.step_page(1),
                gdk::Key::Home | gdk::Key::KP_Home => a.go_to_page(0),
                gdk::Key::End | gdk::Key::KP_End => a.go_to_page(i64::MAX),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
    }
    {
        let space = space_down.clone();
        let a = app.clone();
        keys.connect_key_released(move |_, key, _, _| {
            if key == gdk::Key::space {
                space.set(false);
            }
            if matches!(key, gdk::Key::Alt_L | gdk::Key::Alt_R | gdk::Key::Meta_L | gdk::Key::Meta_R) {
                a.set_alt(false);
            }
        });
    }
    window.add_controller(keys);

    // Typed characters (while typing in a text frame) come through the input
    // method on the canvas, which has the keyboard while typing: dead keys,
    // Compose and other keyboard layouts work.
    {
        let text_keys = gtk::EventControllerKey::new();
        text_keys.set_im_context(Some(&app.im));
        app.im.set_client_widget(Some(&app.canvas));
        let a = app.clone();
        app.im.connect_commit(move |_, typed| {
            let typed: String = typed.chars().filter(|c| !c.is_control()).collect();
            if a.is_editing_text() && !typed.is_empty() {
                a.text_change(move |e, doc, h| e.insert(doc, h, &typed));
            }
        });
        app.canvas.add_controller(text_keys);
    }

    // Closing the window (X button, Ctrl+Q): save first; warn only if that fails.
    {
        let a = app.clone();
        window.connect_close_request(move |window| {
            if a.closing_anyway.get() {
                return glib::Propagation::Proceed;
            }
            // when_saved either closes right away (all saved) or asks first.
            let a2 = a.clone();
            let window = window.clone();
            a.when_saved("close DesignApp", move || {
                a2.closing_anyway.set(true);
                window.close();
            });
            glib::Propagation::Stop
        });
    }

    // Every few seconds: is the saved file still there and unchanged?
    {
        let a = app.clone();
        glib::timeout_add_local(DISK_CHECK_INTERVAL, move || {
            a.check_disk();
            glib::ControlFlow::Continue
        });
    }

    window.present();
    app.refresh();

    // First start: ask for the library folder, then open the file (if any).
    let open_file = {
        let a = app.clone();
        move || {
            if let Some(path) = path {
                a.open_path(&path);
            }
        }
    };
    if app.library().is_none() {
        app.ask_for_library(open_file);
    } else {
        open_file();
    }
}
