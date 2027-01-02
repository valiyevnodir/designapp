//! Working on the canvas in the new window (Step 13a-2): selecting, moving,
//! resizing, snapping, drawing, Alt distances, edge scrolling, keys, undo and
//! auto-save. All the rules live in the shared `editor` library (the same the
//! GTK app uses); this file only passes the mouse and keys in and shows the
//! result. Rulers and guides come with the toolbar (13b), typing with 13a-3.

use crate::App;
use document::model::{Id, ObjectKind};
use document::units::Length;
use editor::draw::{DrawTool, Keys, Shape};
use editor::session::SaveState;
use render::View;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use winit::cursor::CursorIcon;
use winit::keyboard::{Key, NamedKey, PhysicalKey};

/// A click this close (window pixels) to a shape's outline still hits it.
const HIT_TOLERANCE_PX: f64 = 4.0;
/// The mouse must move this far (window pixels) before a click becomes a drag.
const DRAG_THRESHOLD_PX: f64 = 3.0;
/// Snapping catches lines this close: whichever is larger, window pixels or mm.
const SNAP_DISTANCE_PX: f64 = 6.0;
const SNAP_DISTANCE_MM: f64 = 1.0;
/// Edge scrolling while holding something near the canvas edge (as in the GTK app).
const EDGE_ZONE_PX: f64 = 56.0;
const EDGE_SPEED_MIN: f64 = 60.0;
const EDGE_SPEED_MAX: f64 = 1800.0;
/// Auto-save waits this long after the last change; a failed save retries.
pub const SAVE_DELAY: Duration = Duration::from_secs(1);
/// How often a save in the background is looked at.
const SAVE_LOOK: Duration = Duration::from_millis(100);
const RETRY_DELAY: Duration = Duration::from_secs(5);
/// How often the saved file is checked (still there, unchanged).
pub const DISK_CHECK_INTERVAL: Duration = Duration::from_secs(2);
/// Two clicks this close in time and place are a double-click.
const DOUBLE_CLICK_TIME: Duration = Duration::from_millis(400);
const DOUBLE_CLICK_PX: f64 = 4.0;
/// Items making room in an auto layout frame slide there in this long.
const SLIDE_TIME: Duration = Duration::from_millis(150);

/// What a held mouse button is doing.
#[derive(Debug, Clone, Copy)]
pub enum Held {
    /// The Select tool (moving, resizing, a selection box).
    Select,
    /// A drawing tool.
    Draw,
    /// Moving the view (middle button, or Space + left button).
    Pan { start: (f64, f64), view: View },
    /// Placing a guide from a ruler, or moving one.
    Guide,
    /// Dragging a gap between objects, or a frame's padding.
    Gap,
    /// Moving or scaling a picture inside its shape (after a double-click).
    Picture,
    /// Dragging an item of the canvas by its name.
    Item,
}

/// The canvas state of the window.
#[derive(Default)]
pub struct CanvasState {
    /// A tidy-up of the library file running in the background (Step 15d-1).
    pub tidy: Option<std::thread::JoinHandle<editor::session::TidyDone>>,
    pub tool: editor::select::SelectTool,
    pub draw: Option<DrawTool>,
    pub hovered: Option<Id>,
    pub held: Option<Held>,
    /// A picture being moved or scaled inside its shape (double-click).
    pub adjust: Option<crate::image_adjust::Adjust>,
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub space: bool,
    /// Alt distances locked on (two quick Alt taps).
    pub measure_locked: bool,
    last_alt_tap: Option<Instant>,
    /// The last left press (time, place, how many in a row).
    pub(crate) last_click: Option<(Instant, (f64, f64), u32)>,
    /// The copies of the last Ctrl+D and how far they were moved since.
    pub(crate) duplicate_memory: Option<(Vec<Id>, Length, Length)>,
    pub item_drag: Option<crate::items::ItemDrag>,
    /// What the selection box being dragged selects, on the whole canvas.
    pub boxed: Option<editor::area::Boxed>,
    /// A selection across pages and canvases.
    pub wide: crate::across::Wide,
    /// A click on the empty canvas let go of everything, also the item and
    /// page being worked in (`App::nothing_selected`).
    pub nothing: bool,
    /// The item itself is selected (its name or row was clicked), not just
    /// something on it: Delete, copying and Ctrl+D mean the whole canvas.
    pub item_selected: bool,
    /// The copied canvases, and their number on the clipboard.
    pub copied_item: Option<(u64, Vec<document::items::Item>)>,
    /// The object of ANOTHER item under the mouse: its box on the canvas.
    pub hover_elsewhere: Option<editor::hit::Bounds>,
    /// The last paste (a repeated paste after a move repeats the move).
    pub paste_memory: Option<crate::clipboard::PasteMemory>,
    /// Auto layout items sliding to their new place.
    layout_positions: HashMap<Id, (f64, f64)>,
    slides: HashMap<Id, ((f64, f64), Instant)>,
    /// Edge scrolling: when the view last moved by itself.
    edge_last: Option<Instant>,
    /// When to save next (None: nothing waiting).
    pub save_at: Option<Instant>,
    /// The view moved: when to draw it once more, exactly.
    pub still_at: Option<Instant>,
    /// The window title shown now (only sent again when it changes).
    title: String,
    pub next_disk_check: Option<Instant>,
    /// A gap being dragged, and the gap under the mouse.
    pub gap: Option<crate::spacing::GapDrag>,
    hot_gap: Option<usize>,
    /// A text frame whose mark was clicked: the next press says where its
    /// text goes on (Step 22).
    pub linking: Option<Id>,
    /// The mouse moved during a drag and nothing followed it yet.
    pub moved_since: bool,
    /// The selected linked frame before this drag.
    pub frame_before: Option<editor::flow::FrameBefore>,
}

/// The letter a key stands for in shortcuts: the Latin letter it types, or,
/// in another alphabet (Russian, ...), the letter at its place on an English
/// keyboard, so Ctrl+Z, V, R and the others work in every layout.
pub fn shortcut_letter(key: &Key<&str>, physical: PhysicalKey) -> Option<char> {
    // The backslash key, whatever it types with Shift or in this layout
    // (Ctrl+\ and Shift+\ hide the panels).
    if physical == PhysicalKey::Code(winit::keyboard::KeyCode::Backslash) {
        return Some('\\');
    }
    // The slash key, also where it types something else (Russian: ".").
    if physical == PhysicalKey::Code(winit::keyboard::KeyCode::Slash) {
        return Some('/');
    }
    // The number keys by their place (Shift+0 types ")" on many layouts,
    // AZERTY types "à" without Shift).
    if let PhysicalKey::Code(code) = physical {
        if let Some(d) = code.to_string().strip_prefix("Digit").and_then(|d| d.chars().next()) {
            return Some(d);
        }
    }
    if let Key::Character(c) = key {
        if let Some(ch) = c.chars().next().filter(char::is_ascii) {
            return Some(ch.to_ascii_lowercase());
        }
    }
    let PhysicalKey::Code(code) = physical else { return None };
    let name = code.to_string();
    match name.as_str() {
        "Period" => Some('.'),
        "Semicolon" => Some(';'),
        "Backslash" => Some('\\'),
        "Comma" => Some(','),
        "Slash" => Some('/'),
        "Equal" => Some('='),
        "Minus" => Some('-'),
        _ => name
            .strip_prefix("Key")
            .or_else(|| name.strip_prefix("Digit"))
            .filter(|rest| rest.len() == 1)
            .and_then(|rest| rest.chars().next())
            .map(|c| c.to_ascii_lowercase()),
    }
}

impl App {
    /// The mouse is at window point (x, y): on the canvas it is below the toolbar.
    pub fn set_mouse(&mut self, x: f64, y: f64) {
        self.mouse = (x, y);
        let (ox, oy) = self.canvas_origin();
        self.pointer = (x - ox, y - oy);
    }

    pub fn tolerance(&self) -> f64 {
        self.px_to_pt(HIT_TOLERANCE_PX)
    }

    pub fn px_to_pt(&self, px: f64) -> f64 {
        self.viewport.view(&self.session.doc).map_or(px, |v| px / v.scale)
    }

    pub fn snap_distance(&self) -> Length {
        Length::from_pt(self.px_to_pt(SNAP_DISTANCE_PX)).max(Length::from_mm(SNAP_DISTANCE_MM))
    }

    fn keys(&self) -> Keys {
        Keys { shift: self.canvas.shift, alt: self.canvas.alt, ctrl: self.canvas.ctrl }
    }

    pub fn page_point(&self, wx: f64, wy: f64) -> Option<(f64, f64)> {
        self.viewport.page_point(&self.session.doc, wx, wy)
    }

    pub fn set_cursor(&self, icon: CursorIcon) {
        if let Some(w) = self.window() {
            w.set_cursor(icon.into());
        }
    }

    /// The turning pointer for the selected shape's corner `handle`, drawn
    /// round that corner as it lies on the page (a turned shape's corner may
    /// point elsewhere).
    pub fn rotate_cursor(&self, handle: editor::select::Handle) -> Option<winit::cursor::CustomCursor> {
        let doc = &self.session.doc;
        let i = match handle {
            editor::select::Handle::TopLeft => 0,
            editor::select::Handle::TopRight => 1,
            editor::select::Handle::BottomRight => 2,
            _ => 3,
        };
        // Several objects: the upright box around them.
        let [o] = self.canvas.tool.selected(doc)[..] else { return self.rotate_cursors.get(i).cloned() };
        let corners = editor::rotate::own_corners(o)?;
        let (mx, my) = (corners.iter().map(|c| c.0).sum::<f64>() / 4.0, corners.iter().map(|c| c.1).sum::<f64>() / 4.0);
        let (dx, dy) = (corners[i].0 - mx, corners[i].1 - my);
        let quadrant = match (dx >= 0.0, dy >= 0.0) {
            (false, false) => 0,
            (true, false) => 1,
            (true, true) => 2,
            (false, true) => 3,
        };
        self.rotate_cursors.get(quadrant).cloned()
    }

    /// Snapping to the layout aids that are shown (margins, bleed, guides).
    pub fn apply_aid_settings(&mut self) {
        let st = &self.settings;
        let aids = editor::snap::AidSnap { margins: st.show_margins, bleed: st.show_bleed, guides: st.show_guides };
        self.canvas.tool.aids = aids;
        self.canvas.tool.snapping = st.snapping;
        self.canvas.tool.reference = st.reference_point;
        // Room above a page for its canvas's name, below the ruler.
        self.viewport.above = if st.show_rulers { 22.0 } else { 4.0 };
        if let Some(d) = self.canvas.draw.as_mut() {
            d.aids = aids;
        }
        self.text_grows_from();
    }

    /// Texts that grow by themselves keep the grid's chosen point still.
    pub fn text_grows_from(&mut self) {
        let r = self.canvas.tool.reference;
        self.session.history.grow.from = (r.column() as u8, r.row() as u8);
    }

    // --- Changes and saving ------------------------------------------------

    /// The document changed: show it and save it shortly.
    pub fn changed(&mut self) {
        // (A selection across pages: the real document changes afterwards.)
        if self.canvas.wide.inside {
            self.session.history.at_edge = false;
            return;
        }
        self.canvas.duplicate_memory = None;
        self.session.mark_changed();
        // Pages a shorter text no longer needs are gone.
        let pages = self.session.doc.pages.len();
        if self.viewport.page >= pages && pages > 0 {
            self.viewport.page = pages - 1;
            self.canvas.tool.forget_missing(&self.session.doc);
        }
        self.canvas.save_at = Some(Instant::now() + SAVE_DELAY);
        if std::mem::take(&mut self.session.history.at_edge) {
            self.toast(&ui::tr!("canvas-ends"));
        }
        self.update_overlay();
    }

    /// Timers: auto-save and the check of the saved file. Returns when to wake next.
    pub fn run_timers(&mut self) -> Option<Instant> {
        let now = Instant::now();
        // A document that arrived with changes to save (a picture opened as
        // a document, a recovered file) is saved like a changed one.
        if self.canvas.save_at.is_none() && !self.session.is_saving() && matches!(self.session.state(), SaveState::Pending) {
            self.canvas.save_at = Some(now + SAVE_DELAY);
        }
        if std::mem::take(&mut self.session.history_lost) {
            self.toast(&ui::tr!("history-lost"));
        }
        // A save made in the background has ended.
        if self.session.is_saving() && self.session.take_saved() {
            render::give_back_memory();
            // Not taken over: written whole now (it says so if it fails).
            if self.canvas.save_at.is_none() && self.session.has_unsaved_changes() {
                self.save_now();
            }
            self.update_title();
            self.redraw();
        }
        // Never in the middle of a drag: asked again shortly. (Left in the past,
        // the time would wake the program without a pause.)
        // (A slider or label of the panel being dragged is one too.)
        let held = self.canvas.held.is_some() || self.right_holding();
        if held && self.canvas.save_at.is_some_and(|t| t <= now) {
            self.canvas.save_at = Some(now + SAVE_LOOK);
        }
        if self.canvas.save_at.is_some_and(|t| t <= now) && !held {
            let library = self.settings.library.clone();
            if self.session.is_saving() {
                self.canvas.save_at = Some(now + SAVE_LOOK);
            } else if self.session.save_in_background(library.as_deref()) {
                self.canvas.save_at = None;
            } else {
                self.save_now();
            }
        }
        let saving = self.session.is_saving().then_some(now + SAVE_LOOK);
        if self.canvas.next_disk_check.is_none_or(|t| t <= now) {
            let library = self.settings.library.clone();
            if self.session.check_disk(library.as_deref()) {
                self.save_now();
            }
            self.canvas.next_disk_check = Some(now + DISK_CHECK_INTERVAL);
            self.update_title();
            // The window may have gone to another screen (Wayland tells no one).
            self.update_monitor();
            // Fast memory use follows the memory free right now.
            if self.memory == editor::memory::MemoryMode::Fast {
                self.apply_memory();
            }
        }
        // The view came to rest: drawn once more, exactly.
        if self.canvas.still_at.is_some_and(|t| t <= now) {
            self.canvas.still_at = None;
            self.redraw();
        }
        let blink = self.blink();
        // A tooltip comes due: draw it.
        if let Some((_, since)) = self.widget_state.hot {
            if since.elapsed() >= ui::TOOLTIP_DELAY && !self.tip_shown {
                self.tip_shown = true;
                self.update_overlay();
            }
        }
        let tip = self.widgets.tooltip_due(&self.widget_state);
        let spring = self.panel_timers();
        let tidy = self.tidy_timer(now);
        let toast = self.toast_timer(now);
        [self.canvas.save_at, self.canvas.still_at, self.canvas.next_disk_check, blink, tip, spring, tidy, toast, saving].into_iter().flatten().min()
    }

    /// Tidying up the library file (the whole file written anew without the
    /// parts later saves replaced) once they add up: started in the
    /// background when everything is saved, used when it finishes. Returns
    /// when to look again while one runs.
    fn tidy_timer(&mut self, now: Instant) -> Option<Instant> {
        if self.canvas.tidy.as_ref().is_some_and(|t| t.is_finished()) {
            if let Some(Ok(done)) = self.canvas.tidy.take().map(|t| t.join()) {
                self.session.finish_tidy(done);
                render::give_back_memory();
            }
        }
        if self.canvas.tidy.is_none() && self.canvas.held.is_none() {
            if let Some(job) = self.session.tidy_job() {
                self.canvas.tidy = std::thread::Builder::new().name("tidy".into()).spawn(move || job.run()).ok();
            }
        }
        self.canvas.tidy.as_ref().map(|_| now + Duration::from_millis(250))
    }

    /// The document is being closed (quit, New, Open): a running tidy-up is
    /// finished, then the file is written anew if a tenth of it is replaced
    /// parts, or it carries pictures no shape uses (kept until now for undo).
    pub fn tidy_on_close(&mut self) {
        if let Some(Ok(done)) = self.canvas.tidy.take().map(|t| t.join()) {
            self.session.finish_tidy(done);
        }
        self.session.tidy_now();
    }

    /// Save now (Ctrl+S, the timer, closing). Problems are shown in the title
    /// (dialogs come with 13e) and retried.
    pub fn save_now(&mut self) {
        self.canvas.save_at = None;
        let library = self.settings.library.clone();
        let waiting = self.session.pictures_in_memory();
        let state = self.session.save_now(library.as_deref()).clone();
        if self.session.pictures_in_memory() < waiting {
            render::give_back_memory();
        }
        if let SaveState::Failed(problem) = &state {
            eprintln!("Not saved: {problem}");
            self.canvas.save_at = Some(Instant::now() + RETRY_DELAY);
        }
        self.update_title();
        // A new problem is explained (once).
        self.after_save();
        // The save icon changes.
        self.redraw();
    }

    /// The window title: name, save state, and the selection's numbers (the
    /// status line comes with 13b).
    pub fn update_title(&mut self) {
        let title = format!("{} \u{2014} DesignApp (new window)", self.session.name());
        if title != self.canvas.title {
            if let Some(w) = self.window() {
                w.set_title(&title);
            }
            self.canvas.title = title;
        }
    }

    // --- What is shown over the pages ---------------------------------------

    /// Selection boxes, handles, snap lines, the shape being drawn, Alt
    /// distances: the same overlay as in the GTK app (no rulers yet).
    pub fn update_overlay(&mut self) {
        if self.canvas.wide.inside {
            return;
        }
        if self.wide_now() {
            self.across(|app| app.make_overlay());
            let boxes = self.wide_boxes();
            self.overlay.selected.extend(boxes.iter().map(|b| [b.left.to_pt(), b.top.to_pt(), b.right.to_pt(), b.bottom.to_pt()]));
            return;
        }
        self.make_overlay();
    }

    fn make_overlay(&mut self) {
        let doc = &self.session.doc;
        let tool = &self.canvas.tool;
        let box_of = |b: editor::hit::Bounds| [b.left.to_pt(), b.top.to_pt(), b.right.to_pt(), b.bottom.to_pt()];
        let st = &self.settings;
        let unit = doc.unit();
        let gap_of = |g: &editor::snap::EqualGap| (box_of(g.area), unit.format(g.size));
        let mut overlay = render::Overlay {
            equal_gaps: tool.equal_gaps().iter().map(gap_of).collect(),
            selected: editor::hit::bounds_of_all(tool.selected(doc).into_iter()).map(box_of).into_iter().collect(),
            selection_box: tool.selection_box().map(|(a, b)| [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)]),
            guides: tool.guides().iter().map(|g| (g.vertical, g.at.to_pt(), g.from.to_pt(), g.to.to_pt())).collect(),
            hover: self.hovered_bounds().map(box_of),
            handles: tool.handles(doc).into_iter().map(|(_, (x, y))| [x.to_pt(), y.to_pt()]).collect(),
            slides: self.current_slides(),
            dragging: tool.is_moving(),
            clip_content: st.clip_content,
            aids: render::AidsShown { margins: st.show_margins, bleed: st.show_bleed, guides: st.show_guides },
            rulers: st.show_rulers,
            ruler_top: crate::bars::TOOLBAR_H,
            ruler_left: self.left_width(),
            ruler_colors: Some((self.theme.bar, self.theme.dim)),
            guide_preview: self.guide_preview(),
            canvas_guide_preview: self.canvas_guide_preview(),
            moving_canvas_guide: self.moving_canvas_guide(),
            nothing_current: self.nothing_selected(),
            marked_guide: self.marked_guides().0,
            marked_canvas_guide: self.marked_guides().1,
            moving_guide: self.moving_guide(),
            slant_marks: tool
                .slant_guide()
                .and_then(|s| {
                    let page = doc.pages.get(self.viewport.page)?;
                    document::aids::clip_slant(&s, [0.0, 0.0, page.width.to_pt(), page.height.to_pt()])
                })
                .into_iter()
                .collect(),
            ..render::Overlay::default()
        };
        // An item dragged by its name: what it lines up with.
        if let (Some(drag), Some((x, y))) = (&self.canvas.item_drag, document::pages::canvas_positions(doc).get(self.viewport.page)) {
            let (x, y) = (x.to_pt(), y.to_pt());
            overlay.guides = drag.lines.iter().map(|g| {
                let (at, along) = if g.vertical { (x, y) } else { (y, x) };
                (g.vertical, g.at.to_pt() - at, g.from.to_pt() - along, g.to.to_pt() - along)
            }).collect();
            overlay.equal_gaps = drag.gaps.iter().map(|g| {
                let [l, t, r, b] = box_of(g.area);
                ([l - x, t - y, r - x, b - y], unit.format(g.size))
            }).collect();
        }
        // The selection box: what it selects on other pages and canvases.
        if let (Some(boxed), Some((x, y))) = (&self.canvas.boxed, document::pages::canvas_positions(doc).get(self.viewport.page)) {
            if tool.selection.ids.is_empty() {
                let moved = |b: editor::hit::Bounds| box_of(editor::hit::Bounds { left: b.left - *x, right: b.right - *x, top: b.top - *y, bottom: b.bottom - *y });
                overlay.selected = editor::area::shown(doc, &boxed.clone().with(doc, &self.canvas.wide.before)).into_iter().map(moved).collect();
            }
        }
        // ONE turned object: its blue box and handles turn with it.
        if let Some(corners) = tool.turned_box(doc) {
            overlay.selected.clear();
            overlay.turned_selected.push(corners);
            overlay.handle_angle = tool.handle_angle(doc);
        }
        if let (Some(b), None) = (self.canvas.hover_elsewhere, overlay.hover) {
            if let Some((x, y)) = document::pages::canvas_positions(doc).get(self.viewport.page) {
                overlay.hover = Some(box_of(editor::hit::Bounds { left: b.left - *x, right: b.right - *x, top: b.top - *y, bottom: b.bottom - *y }));
            }
        }
        if let Some(corners) = self.hovered_turned() {
            overlay.hover = None;
            overlay.turned_hover = Some(corners);
        }
        // Resizing with the proportion kept (Shift, or W/H linked): a red
        // diagonal over the selection, from the fixed corner to the dragged one.
        if let (Some(handle), Some((b, _))) = (tool.resize_handle(), tool.selection_bounds(doc)) {
            let turned = tool.turned_box(doc);
            if let (Some(c), true) = (turned, self.canvas.shift || self.right_linked() || tool.ratio_snapped()) {
                // A turned shape: from its fixed corner to the dragged one,
                // along its own box (corners: top-left, top-right,
                // bottom-right, bottom-left).
                let (mx, my) = handle.moves();
                let corner = |right: bool, bottom: bool| c[match (right, bottom) { (false, false) => 0, (true, false) => 1, (true, true) => 2, (false, true) => 3 }];
                let from = corner(mx < 0, my < 0);
                let to = corner(mx >= 0, my >= 0);
                overlay.slant_marks.push((from, to));
            } else if self.canvas.shift || self.right_linked() || tool.ratio_snapped() {
                let (mx, my) = handle.moves();
                let (l, t, r, bo) = (b.left.to_pt(), b.top.to_pt(), b.right.to_pt(), b.bottom.to_pt());
                // A side handle: the diagonal from the top-left (or top-right) corner.
                let x_from = if mx > 0 { l } else if mx < 0 { r } else { l };
                let x_to = if mx > 0 { r } else if mx < 0 { l } else { r };
                let y_from = if my > 0 { t } else if my < 0 { bo } else { t };
                let y_to = if my > 0 { bo } else if my < 0 { t } else { bo };
                overlay.slant_marks.push(((x_from, y_from), (x_to, y_to)));
            }
        }
        // Dragging an item of an auto layout frame: it floats, a blue box
        // shows where it will land.
        if let Some((floating, slot)) = tool.reordering(doc) {
            overlay.preview = Some(floating.kind);
            overlay.hover = slot.map(box_of);
            overlay.turned_hover = None;
            overlay.handles.clear();
        }
        // Alt (held, or locked by two taps): distances from the selection.
        if tool.selection.ids.is_empty() {
            self.canvas.measure_locked = false;
        }
        let measuring = self.canvas.alt || self.canvas.measure_locked;
        if measuring && self.canvas.draw.is_none() && !tool.is_moving() {
            let unit = doc.unit();
            let at = self.page_point(self.pointer.0, self.pointer.1);
            if let (Some((sel, _)), Some(at), Some(page)) = (tool.selection_bounds(doc), at, doc.pages.get(self.viewport.page)) {
                let inside = at.0 >= sel.left.to_pt() && at.0 <= sel.right.to_pt() && at.1 >= sel.top.to_pt() && at.1 <= sel.bottom.to_pt();
                let page_box = editor::hit::Bounds { left: Length::default(), top: Length::default(), right: page.width, bottom: page.height };
                let other = if inside {
                    None
                } else if doc.item.loose {
                    // A loose object: to another one, or the canvas there.
                    self.hovered_bounds().or_else(|| self.canvas_under_mouse(false)).map(|b| (b, false))
                } else {
                    match self.hovered_bounds() {
                        Some(b) => Some((b, b.left <= sel.left && b.top <= sel.top && b.right >= sel.right && b.bottom >= sel.bottom)),
                        // Another canvas under the mouse: to that one.
                        None => Some(match (self.canvas_under_mouse(false), document::pages::canvas_positions(doc).get(self.viewport.page)) {
                            (Some(b), Some(&(x, y))) => (editor::hit::Bounds { left: b.left - x, right: b.right - x, top: b.top - y, bottom: b.bottom - y }, false),
                            _ => (page_box, true),
                        }),
                    }
                };
                if let Some((other, container)) = other {
                    overlay.hover = Some(box_of(other));
            overlay.turned_hover = None;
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
        // Alt with a canvas selected (its name, or just one of its pages and
        // nothing on it): the space to the canvas (or loose
        // object) under the mouse.
        if measuring && self.canvas.draw.is_none() && self.measures_from_item() && self.canvas.item_drag.is_none() {
            let origin = document::pages::canvas_positions(doc).get(self.viewport.page).copied();
            if let (Some(own), Some(other), Some((x, y))) = (document::items::active_area(doc), self.canvas_under_mouse(true), origin) {
                let here = |b: editor::hit::Bounds| editor::hit::Bounds { left: b.left - x, right: b.right - x, top: b.top - y, bottom: b.bottom - y };
                overlay.hover = Some(box_of(here(other)));
                let mouse = self.page_point(self.pointer.0, self.pointer.1);
                let (a, b) = (here(own), here(other));
                for d in editor::measure::distances(&a, &b, false) {
                    // The line is where the mouse is: books are long, and
                    // their middle is mostly out of sight.
                    let d = mouse.map_or(d, |m| d.near(&a, &b, m));
                    let (at, from, to) = (d.at.to_pt(), d.from.to_pt(), d.to.to_pt());
                    overlay.guides.push((d.vertical, at, from, to));
                    let middle = (from + to) / 2.0;
                    overlay.labels.push(if d.vertical { (at, middle, unit.format(d.length())) } else { (middle, at, unit.format(d.length())) });
                }
            }
        }
        if let Some(draw) = &self.canvas.draw {
            overlay.hover = None;
            overlay.turned_hover = None;
            overlay.handles.clear();
            overlay.guides = draw.guides().iter().map(|g| (g.vertical, g.at.to_pt(), g.from.to_pt(), g.to.to_pt())).collect();
            overlay.equal_gaps = draw.equal_gaps().iter().map(gap_of).collect();
            overlay.preview = draw.preview();
        }
        self.spacing_overlay(&mut overlay);
        self.typing_overlay(&mut overlay);
        self.link_overlay(&mut overlay);
        if self.canvas.adjust.is_some() {
            self.adjust_overlay(&mut overlay);
        }
        // (The toolbar is built in `draw`, for every picture.)
        overlay.ui = std::mem::take(&mut self.overlay.ui);
        self.overlay = overlay;
        self.update_title();
        self.redraw();
    }

    /// The box of the object under the mouse, measured on the current page.
    /// The hovered object's turned box (corners, points), when it is turned.
    fn hovered_turned(&self) -> Option<[(f64, f64); 4]> {
        let doc = &self.session.doc;
        let id = self.canvas.hovered?;
        let o = doc.find_object(id)?;
        // Only for turned objects.
        editor::rotate::own(o)?;
        let page = document::pages::page_of_object(doc, id)?;
        let (dx, dy) = document::pages::offset_between(doc, page, self.viewport.page);
        let pt = Length::from_units(1).to_pt();
        Some(editor::rotate::own_corners(o)?.map(|(x, y)| (x * pt + dx.to_pt(), y * pt + dy.to_pt())))
    }

    fn hovered_bounds(&self) -> Option<editor::hit::Bounds> {
        let doc = &self.session.doc;
        let id = self.canvas.hovered?;
        let b = editor::hit::bounds(doc.find_object(id)?)?;
        let page = document::pages::page_of_object(doc, id)?;
        let (dx, dy) = document::pages::offset_between(doc, page, self.viewport.page);
        Some(editor::hit::Bounds { left: b.left + dx, top: b.top + dy, right: b.right + dx, bottom: b.bottom + dy })
    }

    // --- Sliding items of auto layout frames ---------------------------------

    fn layout_item_positions(&self) -> HashMap<Id, (f64, f64)> {
        fn walk(objects: &[document::model::Object], out: &mut HashMap<Id, (f64, f64)>) {
            for o in objects {
                if let ObjectKind::Frame(f) = &o.kind {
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
        let mut out = HashMap::new();
        if let Some(page) = self.session.doc.pages.get(self.viewport.page) {
            walk(&page.objects, &mut out);
        }
        out
    }

    /// The sliding items' current shifts (for the overlay).
    pub fn canvas_slides(&self) -> Vec<(Id, f64, f64)> {
        self.current_slides()
    }

    fn current_slides(&self) -> Vec<(Id, f64, f64)> {
        let now = Instant::now();
        self.canvas
            .slides
            .iter()
            .filter(|(_, (_, start))| now.duration_since(*start) < SLIDE_TIME)
            .map(|(id, ((dx, dy), start))| {
                let t = now.duration_since(*start).as_secs_f64() / SLIDE_TIME.as_secs_f64();
                let left = (1.0 - t).powi(3);
                (*id, dx * left, dy * left)
            })
            .collect()
    }

    fn slide_moved_items(&mut self) {
        let now_positions = self.layout_item_positions();
        let still: HashMap<Id, (f64, f64)> = self.current_slides().into_iter().map(|(id, dx, dy)| (id, (dx, dy))).collect();
        for (id, (x, y)) in &now_positions {
            if let Some((ox, oy)) = self.canvas.layout_positions.get(id) {
                if (ox - x).abs() > 0.01 || (oy - y).abs() > 0.01 {
                    let (rx, ry) = still.get(id).copied().unwrap_or((0.0, 0.0));
                    self.canvas.slides.insert(*id, ((ox + rx - x, oy + ry - y), Instant::now()));
                }
            }
        }
        self.canvas.layout_positions = now_positions;
    }

    /// Something still moves by itself (sliding items, edge scrolling).
    pub fn animating(&mut self) -> bool {
        let now = Instant::now();
        self.canvas.slides.retain(|_, (_, start)| now.duration_since(*start) < SLIDE_TIME);
        !self.canvas.slides.is_empty() || self.canvas.edge_last.is_some()
    }

    // --- Pages ---------------------------------------------------------------

    /// The page a press works on (as in the GTK app): the current one if the
    /// point is on its selection, else the nearest page or its spread partner
    /// with something there.
    pub(crate) fn page_for_press(&self, wx: f64, wy: f64) -> Option<usize> {
        let doc = &self.session.doc;
        let current = self.viewport.page;
        let (cx, cy) = self.viewport.canvas_view(doc)?.to_page(wx, wy);
        let nearest = document::pages::nearest_page(doc, cx, cy)?;
        let tol = self.tolerance();
        let at = self.page_point(wx, wy)?;
        let tool = &self.canvas.tool;
        if tool.handle_at(doc, at, tol * 1.5).is_some() {
            return Some(current);
        }
        if let Some((b, _)) = tool.selection_bounds(doc) {
            if at.0 >= b.left.to_pt() - tol && at.0 <= b.right.to_pt() + tol && at.1 >= b.top.to_pt() - tol && at.1 <= b.bottom.to_pt() + tol {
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
            editor::hit::top_most(&doc.pages[page].objects, at.0 + dx.to_pt(), at.1 + dy.to_pt(), tol).is_some()
        });
        Some(hit.unwrap_or(nearest))
    }

    /// Before pasting or placing: where new things go. The current page (the
    /// one last clicked or chosen) keeps them whenever any part of it is in
    /// view; only when it is out of view does the page in the middle of the
    /// view take its place (a copy on a page out of view would be hidden
    /// under the pages in view). Returns the part of that page in view.
    pub fn paste_area(&mut self) -> Option<editor::hit::Bounds> {
        // Loose objects have the whole canvas.
        if self.session.doc.item.loose {
            return self.visible_area();
        }
        if let Some(area) = self.page_part_in_view() {
            return Some(area);
        }
        let doc = &self.session.doc;
        let view = self.viewport.canvas_view(doc)?;
        let (cx, cy) = view.to_page(self.viewport.width / 2.0, self.viewport.height / 2.0);
        if let Some(page) = document::pages::nearest_page(doc, cx, cy) {
            self.switch_page(page);
        }
        self.page_part_in_view()
    }

    /// The part of the current page that is in view (page positions).
    fn page_part_in_view(&self) -> Option<editor::hit::Bounds> {
        let v = self.visible_area()?;
        let page = self.session.doc.pages.get(self.viewport.page)?;
        let zero = Length::default();
        let b = editor::hit::Bounds { left: v.left.max(zero), top: v.top.max(zero), right: v.right.min(page.width), bottom: v.bottom.min(page.height) };
        (b.left < b.right && b.top < b.bottom).then_some(b)
    }

    pub fn switch_page(&mut self, page: usize) {
        if page != self.viewport.page {
            self.canvas.tool.clear();
            self.viewport.set_page(&self.session.doc, page);
        }
    }

    /// After a move or a new shape: if the selection's center now lies on
    /// another page, it goes there (part of the same undo step).
    fn settle_on_page(&mut self) {
        if self.canvas.wide.inside {
            self.canvas.wide.dropped = true;
            return;
        }
        let ids = self.canvas.tool.selection.ids.clone();
        let from = self.viewport.page;
        let session = &mut self.session;
        let moved = document::pages::move_to_page(&session.doc, from, &ids)
            .and_then(|(command, to)| session.history.execute_joined(&mut session.doc, command).ok().map(|_| to));
        match moved {
            Some(to) => self.viewport.set_page(&self.session.doc, to),
            None => self.settle_on_item(),
        }
    }

    // --- The mouse -------------------------------------------------------------

    /// How many clicks in a row this press is.
    pub fn count_click(&mut self, (wx, wy): (f64, f64)) -> u32 {
        let now = Instant::now();
        let count = match self.canvas.last_click {
            Some((t, (x, y), n)) if now.duration_since(t) < DOUBLE_CLICK_TIME && (x - wx).hypot(y - wy) < DOUBLE_CLICK_PX => n + 1,
            _ => 1,
        };
        self.canvas.last_click = Some((now, (wx, wy), count));
        count
    }

    /// The left button went down (or the middle one: `pan`).
    pub fn press(&mut self, pan: bool) {
        self.pages.focused = false;
        let (wx, wy) = self.pointer;
        let item = self.whole_item_selected();
        if !pan && !self.canvas.space {
            self.canvas.item_selected = false;
            self.guides.selected = None;
        }
        if pan || self.canvas.space {
            if let Some(view) = self.viewport.view(&self.session.doc) {
                self.canvas.held = Some(Held::Pan { start: (wx, wy), view });
                self.set_cursor(CursorIcon::Grabbing);
            }
            return;
        }
        // Double-clicks: two presses close in time and place.
        let count = self.count_click((wx, wy));
        // A text frame's link mark, or where its text goes on.
        if self.canvas.draw.is_none() && self.canvas.adjust.is_none() && self.link_press() {
            return;
        }
        // Typing: a press in the frame works on its text; elsewhere typing ends.
        if self.is_editing_text() {
            let tol = self.tolerance();
            match self.page_point(wx, wy) {
                Some(at) if self.in_edited_text(at, tol) => {
                    let extend = self.canvas.shift;
                    self.text_click(at, count, extend);
                    return;
                }
                _ => self.finish_text_edit(),
            }
        }
        // Adjusting a picture inside its shape: a press on it moves or
        // scales it; elsewhere adjusting ends.
        if self.canvas.adjust.is_some() && self.canvas.draw.is_none() {
            if let Some(at) = self.page_point(wx, wy) {
                if self.adjust_press(at) {
                    self.update_overlay();
                    return;
                }
            }
        }
        // Rulers and guides: a double-click on a guide opens its position
        // box; a press on a ruler or a guide places or moves one.
        if count == 2 && self.canvas.draw.is_none() && self.guide_edit(wx, wy) {
            return;
        }
        if self.item_name_press(wx, wy, item) {
            return;
        }
        if self.guide_press(wx, wy) {
            self.canvas.held = Some(Held::Guide);
            self.update_overlay();
            return;
        }
        let step = self.session.doc.unit().step();
        self.canvas.wide.before.clear();
        if self.wide_press(wx, wy, count, item) {
            return;
        }
        self.enter_item_at(wx, wy);
        if self.canvas.draw.is_some() {
            self.canvas.nothing = false;
            if let Some(page) = self.page_for_press(wx, wy) {
                self.switch_page(page);
            }
            let (Some(at), keys, snap) = (self.page_point(wx, wy), self.keys(), self.snap_distance()) else { return };
            let page = self.viewport.page;
            if let Some(draw) = self.canvas.draw.as_mut() {
                draw.step = step;
                draw.press(&self.session.doc, page, at, snap, keys);
            }
            self.canvas.held = Some(Held::Draw);
            self.update_overlay();
            return;
        }
        if let Some(page) = self.page_for_press(wx, wy) {
            self.switch_page(page);
        }
        self.canvas.layout_positions = self.layout_item_positions();
        self.canvas.tool.step = step;
        self.canvas.hovered = None;
        let Some(at) = self.page_point(wx, wy) else { return };
        let (page, tol) = (self.viewport.page, self.tolerance());
        // Double-click: typing in an already selected text frame, otherwise
        // into a group or frame; the click after one that went into a group
        // starts typing in the text frame it selected.
        // A gap between selected objects (or a frame's padding): drag it.
        // Just outside a corner of one selected shape: turn it.
        if count == 1 && self.canvas.tool.press_rotate(&self.session.doc, page, at, self.px_to_pt(1.0)) {
            self.canvas.held = Some(Held::Select);
        self.canvas.frame_before = self.frame_before();
            self.update_overlay();
            return;
        }
        if count == 1 && !self.canvas.shift && self.canvas.tool.handle_at(&self.session.doc, at, tol * 1.5).is_none() && self.gap_press(at) {
            return;
        }
        // A double-click on a selected shape with a picture: move or scale
        // the picture inside it (the only way to, like Figma).
        if count == 2 && self.adjust_double_click(at) {
            return;
        }
        if count >= 2 && self.text_double_click(at, tol) {
            return;
        }
        if count == 2 {
            self.canvas.tool.double_click(&self.session.doc, page, at, tol);
        } else {
            let (shift, ctrl) = (self.canvas.shift, self.canvas.ctrl);
            self.canvas.tool.press(&self.session.doc, page, at, tol, shift, ctrl);
        }
        self.note_empty_press(wx, wy);
        self.canvas.held = Some(Held::Select);
        self.canvas.frame_before = self.frame_before();
        self.update_overlay();
    }

    /// The mouse moved (with or without a button held).
    /// The last movement of a drag, when it still waits (see `moved_since`).
    pub fn catch_up(&mut self) {
        self.right_catch_up();
        if std::mem::take(&mut self.canvas.moved_since) {
            self.moved();
        }
    }

    pub fn moved(&mut self) {
        if self.canvas.wide.dragging && self.wide_now() {
            return self.across(|app| app.moved());
        }
        let (wx, wy) = self.pointer;
        if self.typing.dragging {
            if let Some(at) = self.page_point(wx, wy) {
                self.text_drag(at);
            }
            return;
        }
        match self.canvas.held {
            Some(Held::Pan { start, view }) => {
                // The page follows the mouse from where it was at the press.
                let doc = &self.session.doc;
                if let Some(now) = self.viewport.view(doc) {
                    let (left, top) = (view.left + wx - start.0, view.top + wy - start.1);
                    self.viewport.scroll_by(doc, left - now.left, top - now.top);
                }
                self.redraw();
            }
            Some(Held::Select) => {
                self.drag_to(wx, wy);
                self.start_edge_scroll();
            }
            Some(Held::Draw) => {
                self.draw_drag(wx, wy);
                self.start_edge_scroll();
            }
            Some(Held::Item) => self.item_drag_to(wx, wy),
            Some(Held::Guide) => self.guide_drag_to(wx, wy),
            Some(Held::Picture) => {
                if let Some(at) = self.page_point(wx, wy) {
                    self.adjust_drag(at);
                }
            }
            Some(Held::Gap) => {
                if let Some(at) = self.page_point(wx, wy) {
                    self.gap_drag(at);
                }
            }
            None => self.hover(wx, wy),
        }
    }

    fn drag_to(&mut self, wx: f64, wy: f64) {
        let Some(at) = self.page_point(wx, wy) else { return };
        let (page, threshold, snap, mut keys) = (self.viewport.page, self.px_to_pt(DRAG_THRESHOLD_PX), self.snap_distance(), self.keys());
        // With width and height linked in the panel, handles keep the
        // proportion like Shift does.
        if self.right_linked() && self.canvas.tool.resize_handle().is_some() {
            keys.shift = true;
        }
        let moved = self.canvas.tool.drag_with(&mut self.session.doc, page, at, threshold, snap, keys);
        self.box_on_canvas();
        if moved {
            if self.canvas.tool.reordering(&self.session.doc).is_some() {
                self.slide_moved_items();
            }
            self.session.mark_changed();
        }
        self.update_overlay();
    }

    fn draw_drag(&mut self, wx: f64, wy: f64) {
        let Some(at) = self.page_point(wx, wy) else { return };
        let (threshold, snap, keys) = (self.px_to_pt(DRAG_THRESHOLD_PX), self.snap_distance(), self.keys());
        if let Some(draw) = self.canvas.draw.as_mut() {
            draw.drag(at, threshold, snap, keys);
        }
        self.update_overlay();
    }

    /// The button was let go.
    pub fn release(&mut self) {
        if self.canvas.wide.dragging && self.wide_now() {
            self.across(|app| app.release());
            return;
        }
        self.typing.dragging = false;
        let held = self.canvas.held.take();
        self.canvas.edge_last = None;
        match held {
            Some(Held::Pan { .. }) => self.set_cursor(CursorIcon::Default),
            Some(Held::Draw) => self.draw_release(),
            Some(Held::Item) => self.item_drag_end(false),
            Some(Held::Guide) => self.guide_release(),
            Some(Held::Gap) => self.gap_release(),
            Some(Held::Picture) => self.adjust_release(),
            Some(Held::Select) => {
                let boxed = self.canvas.boxed.take();
                let session = &mut self.session;
                let recorded = self.canvas.tool.release_in(&mut session.doc, &mut session.history);
                let before = self.canvas.frame_before.take();
                if recorded {
                    if let Some(before) = before {
                        self.follow_frame(&before);
                    }
                    self.settle_on_page();
                    let memory = self.canvas.duplicate_memory.take();
                    self.changed();
                    self.remember_move(memory);
                    // Alt+drag made copies: Ctrl+D repeats that step.
                    if let Some(copied) = self.canvas.tool.duplicated.take() {
                        self.canvas.duplicate_memory = Some(copied);
                    }
                }
                if let Some(boxed) = boxed {
                    self.select_boxed(boxed);
                }
                self.update_overlay();
            }
            None => {}
        }
    }

    /// A new shape is made: back to Select with it selected (Shift keeps the tool).
    fn draw_release(&mut self) {
        let session = &mut self.session;
        let made = self.canvas.draw.as_mut().and_then(|t| t.release(&mut session.doc, &mut session.history));
        if let Some(id) = made {
            self.canvas.tool.clear();
            self.canvas.tool.selection.ids = vec![id];
            self.settle_on_page();
            self.changed();
            let text = matches!(self.session.doc.find_object(id).map(|o| &o.kind), Some(ObjectKind::Text(_)));
            let from = self.canvas.linking;
            self.stop_linking();
            if let (Some(from), true) = (from, text) {
                self.set_tool(None);
                self.link_drawn(from, id);
                self.update_overlay();
                return;
            }
            if text {
                // A new text frame: back to Select and type right away.
                self.set_tool(None);
                self.begin_text_edit(id, 0, false);
                return;
            }
            if !self.canvas.shift {
                self.set_tool(None);
            }
        }
        self.update_overlay();
    }

    /// Delete the selected objects (one undo step).
    pub fn delete_selection(&mut self) {
        if self.wide_now() {
            return self.across(|app| app.delete_selection());
        }
        let session = &mut self.session;
        if self.canvas.tool.delete(&mut session.doc, &mut session.history) {
            self.changed();
        }
        self.update_overlay();
    }

    /// Ctrl+N / Ctrl+O / Ctrl+Shift+S are handled by the file flows (dialogs.rs).
    /// The copies of the last Ctrl+D were just moved: remember by how much.
    fn remember_move(&mut self, memory: Option<(Vec<Id>, Length, Length)>) {
        let Some((dx, dy)) = self.canvas.tool.last_move else { return };
        if let Some(p) = self.canvas.paste_memory.as_mut() {
            if p.ids == self.canvas.tool.selection.ids {
                p.moved = (p.moved.0 + dx, p.moved.1 + dy);
            }
        }
        if let Some((ids, x, y)) = memory {
            if ids == self.canvas.tool.selection.ids {
                self.canvas.duplicate_memory = Some((ids, x + dx, y + dy));
            }
        }
    }

    /// The mouse moved without a button: what a click would select, and the pointer.
    fn hover(&mut self, wx: f64, wy: f64) {
        if self.wide_hover(wx, wy) {
            return;
        }
        if self.canvas.adjust.is_some() {
            let cursor = self.page_point(wx, wy).and_then(|at| self.adjust_cursor(at));
            self.set_cursor(cursor.unwrap_or(CursorIcon::Default));
            return;
        }
        if self.canvas.draw.is_none() && self.link_hover(wx, wy) {
            return;
        }
        if self.is_editing_text() {
            let inside = self.page_point(wx, wy).is_some_and(|at| self.in_edited_text(at, self.tolerance()));
            self.set_cursor(if inside { CursorIcon::Text } else { CursorIcon::Default });
            return;
        }
        if self.ruler_at(wx, wy).is_some() {
            self.set_cursor(CursorIcon::Default);
            if self.canvas.hovered.take().is_some() {
                self.update_overlay();
            }
            return;
        }
        if let Some(draw) = &self.canvas.draw {
            // Back from the toolbar: the drawing tool's own pointer.
            self.set_cursor(if draw.shape == Shape::Text { CursorIcon::Text } else { CursorIcon::Crosshair });
            if self.canvas.alt || self.canvas.measure_locked {
                self.update_overlay();
            }
            return;
        }
        let doc = &self.session.doc;
        let handle = self.page_point(wx, wy).and_then(|at| self.canvas.tool.handle_at(doc, at, self.tolerance() * 1.5));
        // A selection's handle wins over a gap, a gap over a guide under it.
        let spacing = if handle.is_none() { self.selection_spacing() } else { None };
        let gap = spacing.as_ref().zip(self.page_point(wx, wy)).and_then(|(sp, at)| self.spacing_gap_at(sp, at));
        let rotate = if handle.is_none() && gap.is_none() {
            self.page_point(wx, wy).and_then(|at| self.canvas.tool.rotate_zone_at(doc, at, self.px_to_pt(1.0))).and_then(|h| self.rotate_cursor(h))
        } else {
            None
        };
        let icon = match (handle, gap, &spacing) {
            (Some(h), _, _) => self.canvas.tool.handle_cursor(doc, h).parse().unwrap_or_default(),
            (None, Some(i), Some(sp)) => Self::gap_cursor(sp, i),
            _ => self.guide_hover_cursor(wx, wy).unwrap_or(CursorIcon::Default),
        };
        match (rotate, self.window()) {
            (Some(c), Some(w)) => w.set_cursor(c.into()),
            _ => self.set_cursor(icon),
        }
        if gap != self.canvas.hot_gap {
            self.canvas.hot_gap = gap;
            self.update_overlay();
        }
        if gap.is_some() {
            return;
        }
        let doc = &self.session.doc;
        let current = self.viewport.page;
        let found = self.page_point(wx, wy).zip(self.page_for_press(wx, wy)).and_then(|(at, page)| {
            let (dx, dy) = document::pages::offset_between(doc, current, page);
            let at = (at.0 + dx.to_pt(), at.1 + dy.to_pt());
            if page == current {
                self.canvas.tool.hover(doc, page, at, self.tolerance())
            } else {
                editor::select::SelectTool::new().hover(doc, page, at, self.tolerance())
            }
        });
        let elsewhere = self.other_item_at(wx, wy).and_then(|(_, _, b)| b);
        let found = if elsewhere.is_some() { None } else { found };
        if self.canvas.hovered != found || self.canvas.hover_elsewhere != elsewhere || self.canvas.alt || self.canvas.measure_locked {
            self.canvas.hover_elsewhere = elsewhere;
            self.canvas.hovered = found;
            self.update_overlay();
        }
    }

    /// The mouse left the window.
    pub fn unhover(&mut self) {
        if self.canvas.hover_elsewhere.take().is_some() | self.canvas.hovered.take().is_some() {
            self.update_overlay();
        }
    }

    // --- Edge scrolling --------------------------------------------------------

    fn edge_speed(&self) -> (f64, f64) {
        let (wx, wy) = self.pointer;
        let axis = |v: f64, size: f64| {
            let depth = if v < EDGE_ZONE_PX {
                -(EDGE_ZONE_PX - v)
            } else if v > size - EDGE_ZONE_PX {
                v - (size - EDGE_ZONE_PX)
            } else {
                return 0.0;
            };
            let t = (depth.abs() / EDGE_ZONE_PX).min(1.0);
            depth.signum() * (EDGE_SPEED_MIN + (EDGE_SPEED_MAX - EDGE_SPEED_MIN) * t * t)
        };
        (axis(wx, self.viewport.width), axis(wy, self.viewport.height))
    }

    fn start_edge_scroll(&mut self) {
        if self.canvas.edge_last.is_none() && self.edge_speed() != (0.0, 0.0) {
            self.canvas.edge_last = Some(Instant::now());
            self.redraw();
        }
    }

    /// One frame of edge scrolling (called while drawing frames): the view
    /// moves, and the held thing follows the mouse.
    pub fn edge_scroll_step(&mut self) {
        let Some(last) = self.canvas.edge_last else { return };
        let (vx, vy) = self.edge_speed();
        if (vx, vy) == (0.0, 0.0) || matches!(self.canvas.held, None | Some(Held::Pan { .. } | Held::Guide | Held::Gap | Held::Item)) {
            self.canvas.edge_last = None;
            return;
        }
        let now = Instant::now();
        let dt = now.duration_since(last).as_secs_f64().min(0.05);
        self.canvas.edge_last = Some(now);
        self.viewport.scroll_by(&self.session.doc, -vx * dt, -vy * dt);
        let (wx, wy) = self.pointer;
        match self.canvas.held {
            Some(Held::Draw) => self.draw_drag(wx, wy),
            _ => self.drag_to(wx, wy),
        }
    }

    // --- Tools and keys ----------------------------------------------------------

    /// Choose a tool: None = Select, or a shape to draw.
    pub fn set_tool(&mut self, shape: Option<Shape>) {
        if self.canvas.draw.as_ref().is_some_and(|d| d.is_drawing()) {
            return;
        }
        self.finish_text_edit();
        self.stop_linking();
        self.canvas.draw = shape.map(DrawTool::new);
        self.apply_aid_settings();
        self.set_cursor(match shape {
            Some(Shape::Text) => CursorIcon::Text,
            Some(_) => CursorIcon::Crosshair,
            None => CursorIcon::Default,
        });
        self.canvas.hovered = None;
        self.update_overlay();
    }

    /// Alt pressed or released: show or hide the distances; two quick taps lock them.
    pub fn set_alt(&mut self, down: bool) {
        let was = self.canvas.alt;
        self.canvas.alt = down;
        if down && !was {
            let now = Instant::now();
            if self.canvas.last_alt_tap.is_some_and(|t| now.duration_since(t) < Duration::from_millis(400)) {
                self.canvas.measure_locked = !self.canvas.measure_locked;
                self.canvas.last_alt_tap = None;
            } else {
                self.canvas.last_alt_tap = Some(now);
            }
        }
        if was != down {
            self.update_overlay();
        }
    }

    /// A key was pressed. Returns false for keys it leaves alone.
    pub fn key(&mut self, key: Key<&str>, letter: Option<char>) -> bool {
        if self.is_editing_text() {
            return self.text_key(key, letter);
        }
        let (ctrl, shift, alt) = (self.canvas.ctrl, self.canvas.shift, self.canvas.alt);
        // With a selection across pages: lining up, distributing, moving
        // with the arrows, hiding and locking work on all of it.
        let arrow = matches!(key, Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowRight | NamedKey::ArrowUp | NamedKey::ArrowDown));
        let lines = alt && matches!(letter, Some('a' | 'd' | 'w' | 's' | 'h' | 'v'));
        if (arrow || lines || (ctrl && shift && matches!(letter, Some('h' | 'l')))) && self.wide_now() {
            return self.across(|app| app.key(key, letter));
        }
        if !matches!(key, Key::Named(NamedKey::Alt)) {
            self.canvas.last_alt_tap = None;
        }
        // Distribute: Alt+Shift+H / V, also Ctrl+Alt+H / V.
        if alt && shift != ctrl && matches!(letter, Some('h' | 'v')) {
            let ids = self.canvas.tool.selection.ids.clone();
            let session = &mut self.session;
            let done = editor::align::distribute(&session.doc, &ids, letter == Some('h'))
                .is_some_and(|c| session.history.execute(&mut session.doc, c).is_ok());
            if done {
                self.changed();
            }
            return true;
        }
        // Alignment: Alt + A / D / W / S / H / V.
        if alt && !ctrl && !shift {
            use editor::align::Align;
            let how = match letter {
                Some('a') => Align::Left,
                Some('d') => Align::Right,
                Some('w') => Align::Top,
                Some('s') => Align::Bottom,
                Some('h') => Align::HCenter,
                Some('v') => Align::VCenter,
                _ => return matches!(key, Key::Named(NamedKey::Alt)),
            };
            let (page, ids) = (self.viewport.page, self.canvas.tool.selection.ids.clone());
            let session = &mut self.session;
            if editor::align::align(&session.doc, page, &ids, how).is_some_and(|c| session.history.execute(&mut session.doc, c).is_ok()) {
                self.changed();
            }
            return true;
        }
        if shift && !ctrl && !alt && letter == Some('a') {
            self.auto_layout();
            return true;
        }
        // Ctrl+Shift+H / Ctrl+Shift+L: hide/show, lock/unlock (Figma).
        if shift && ctrl && !alt && matches!(letter, Some('h' | 'l')) && !self.canvas.tool.selection.ids.is_empty() {
            let switch = if letter == Some('h') { editor::layers::Switch::Hidden } else { editor::layers::Switch::Locked };
            let ids = self.canvas.tool.selection.ids.clone();
            self.toggle_layers(&ids, switch);
            return true;
        }
        // Shift+H / Shift+V: flip the selection (Figma).
        if shift && !ctrl && !alt && matches!(letter, Some('h' | 'v')) && !self.canvas.tool.selection.ids.is_empty() {
            self.flip_selection(letter == Some('h'));
            return true;
        }
        // Ctrl+\ or Shift+\ (as in Figma): hide or show the side panels.
        if !alt && (ctrl != shift) && letter == Some('\\') {
            self.toggle_panels();
            return true;
        }
        if shift && !ctrl && !alt && letter == Some('r') {
            self.toggle_rulers_and_guides();
            return true;
        }
        // Actual size: Shift+0 (Figma) or Ctrl+1 (InDesign).
        if !alt && ((shift && !ctrl && letter == Some('0')) || (ctrl && !shift && letter == Some('1'))) {
            self.zoom_to(100.0);
            return true;
        }
        // Ctrl+0 fits the page, like 0.
        if ctrl && !shift && !alt && letter == Some('0') {
            self.fit_view();
            self.update_overlay();
            return true;
        }
        if ctrl && !alt {
            match letter {
                Some('g') => self.group(shift),
                Some('d') if !shift => self.duplicate(),
                Some('e') if !shift => self.toggle_story_editor(),
                Some('z') => self.undo(shift),
                Some('s') if !shift => self.save_or_explain(),
                Some('s') if shift => self.save_copy(),
                Some('e') if shift => self.open_export(),
                Some('p') if !shift => self.print(),
                Some('n') if !shift => self.new_document(),
                Some('o') if !shift => self.open_document(),
                Some('k') if shift => self.place_image(),
                Some('b' | 'i') if !shift => self.text_style_key(letter == Some('b')),
                Some('>' | '.') if shift => self.text_size_key(true),
                Some('<' | ',') if shift => self.text_size_key(false),
                Some(';') if !shift => self.toggle_guides(),
                Some('a') if !shift => self.select_all(),
                Some('n') if shift => self.add_page(false),
                Some('d') if shift => self.add_page(true),
                Some('c') if !shift => {
                    self.copy_selection();
                }
                Some('x') if !shift => self.cut_selection(),
                Some('v') if !shift => self.paste_clipboard(),
                Some('q') if !shift => self.quit_requested = true,
                Some('=' | '+') => self.zoom_step(true),
                Some('-') => self.zoom_step(false),
                _ => {}
            }
            if matches!(letter, Some('g' | 'd' | 'e' | 'z' | 's' | 'b' | 'i' | ';' | '\\' | 'a' | 'c' | 'x' | 'v' | 'q' | '=' | '+' | '-' | 'n' | 'o')) || (shift && matches!(letter, Some('n' | 'k'))) {
                return true;
            }
        }
        // Arrow keys: 1 step of the unit; Ctrl 1/10, Shift 10 steps.
        if !alt {
            let (fine, normal, big) = self.session.doc.unit().nudges();
            let step = if ctrl { fine } else if shift { big } else { normal };
            let zero = Length::from_units(0);
            let delta = match key {
                Key::Named(NamedKey::ArrowLeft) => Some((-step, zero)),
                Key::Named(NamedKey::ArrowRight) => Some((step, zero)),
                Key::Named(NamedKey::ArrowUp) => Some((zero, -step)),
                Key::Named(NamedKey::ArrowDown) => Some((zero, step)),
                _ => None,
            };
            if let Some((dx, dy)) = delta {
                let before = self.frame_before();
                let session = &mut self.session;
                if self.canvas.tool.nudge(&mut session.doc, &mut session.history, dx, dy) {
                    if let Some(before) = before {
                        self.follow_frame(&before);
                    }
                    let memory = self.canvas.duplicate_memory.take();
                    self.changed();
                    self.remember_move(memory);
                }
                return true;
            }
        }
        if ctrl || alt || shift {
            return false;
        }
        let doc = &self.session.doc;
        let last = doc.pages.len().saturating_sub(1);
        // Enter or Esc ends adjusting a picture (the selection stays).
        if self.canvas.adjust.is_some() && matches!(key, Key::Named(NamedKey::Escape | NamedKey::Enter)) {
            self.end_adjust();
            return true;
        }
        match key {
            Key::Named(NamedKey::Escape) => self.escape(),
            Key::Named(NamedKey::Enter) => {
                self.edit_selected_text();
            }
            // In the page list, Delete deletes the current page.
            Key::Named(NamedKey::Delete | NamedKey::Backspace) if self.guides.selected.is_some() => self.delete_selected_guide(),
            Key::Named(NamedKey::Delete | NamedKey::Backspace) if self.whole_item_selected() => self.delete_item(),
            Key::Named(NamedKey::Delete | NamedKey::Backspace) if self.pages.focused => self.delete_page(),
            Key::Named(NamedKey::Delete | NamedKey::Backspace) => self.delete_selection(),
            Key::Character(" ") => self.canvas.space = true,
            Key::Named(NamedKey::PageDown) => self.viewport.go_to_page(doc, self.viewport.page + 1),
            Key::Named(NamedKey::PageUp) => self.viewport.go_to_page(doc, self.viewport.page.saturating_sub(1)),
            Key::Named(NamedKey::Home) => self.viewport.go_to_page(doc, 0),
            Key::Named(NamedKey::End) => self.viewport.go_to_page(doc, last),
            _ => match letter {
                Some('0') => self.fit_view(),
                // + and - zoom (Figma), also with Ctrl.
                Some('=' | '+') if !alt => self.zoom_step(true),
                Some('-') if !alt => self.zoom_step(false),
                Some('v') => self.set_tool(None),
                Some('r') => self.set_tool(Some(Shape::Rectangle)),
                Some('o') => self.set_tool(Some(Shape::Ellipse)),
                Some('l') => self.set_tool(Some(Shape::Line)),
                Some('t') => self.set_tool(Some(Shape::Text)),
                _ => return false,
            },
        }
        self.update_overlay();
        true
    }

    /// Ctrl+A: one selected group or frame = everything inside it; a page
    /// (nothing selected, or the page list in use) = everything on it;
    /// otherwise everything at the level being worked in.
    fn select_all(&mut self) {
        let doc = &self.session.doc;
        let page = self.viewport.page.min(doc.pages.len().saturating_sub(1));
        let tool = &mut self.canvas.tool;
        if self.pages.focused {
            tool.selection.scope = None;
        }
        if let [id] = tool.selection.ids[..] {
            if let Some(o) = doc.find_object(id).filter(|o| !o.children().is_empty()) {
                tool.selection.scope = Some(id);
                tool.selection.ids = o.children().iter().filter(|c| !c.locked && !c.hidden).map(|c| c.id).collect();
                self.update_overlay();
                return;
            }
        }
        let objects = match tool.selection.scope.and_then(|s| doc.find_object(s)) {
            Some(group) => group.children(),
            None => doc.pages.get(page).map_or(&[][..], |p| &p.objects),
        };
        // Not what is locked or hidden (Figma).
        tool.selection.ids = objects.iter().filter(|o| !o.locked && !o.hidden).map(|o| o.id).collect();
        self.update_overlay();
    }

    fn escape(&mut self) {
        self.canvas.wide.before.clear();
        if self.canvas.linking.is_none() && self.canvas.draw.is_none() && self.wide_escape() {
            return;
        }
        self.canvas.boxed = None;
        if self.canvas.linking.is_some() {
            self.stop_linking();
            self.canvas.draw = None;
            self.canvas.held = None;
            self.canvas.hovered = None;
            self.set_cursor(CursorIcon::Default);
            return;
        }
        if self.gap_cancel() {
            return;
        }
        if self.panel_cancel() {
            return;
        }
        if self.canvas.item_drag.is_some() {
            self.item_drag_end(true);
            self.canvas.held = None;
            return;
        }
        if self.guide_cancel() {
            self.canvas.held = None;
            return;
        }
        match self.canvas.draw.as_ref().map(|d| d.is_drawing()) {
            Some(true) => {
                if let Some(d) = self.canvas.draw.as_mut() {
                    d.cancel();
                }
                self.canvas.held = None;
            }
            Some(false) => self.set_tool(None),
            None => {
                // Nothing to cancel while a master is edited: back to the pages.
                if self.canvas.tool.selection.ids.is_empty() && self.canvas.held.is_none() && self.session.doc.editing.is_some() {
                    self.end_master_edit();
                    return;
                }
                if self.canvas.tool.escape(&mut self.session.doc) {
                    self.changed();
                }
                self.canvas.held = None;
            }
        }
    }

    fn group(&mut self, apart: bool) {
        if self.wide_now() {
            // (Canvases are not put into groups.)
            if self.split_selection().0.is_empty() {
                self.across(|app| app.group(apart));
            }
            return;
        }
        let ids = self.canvas.tool.selection.ids.clone();
        let session = &mut self.session;
        let made = if apart {
            editor::group::ungroup(&session.doc, &ids)
        } else {
            editor::group::group(&mut session.doc, &ids).map(|(c, g)| (c, vec![g]))
        };
        if let Some(select) = made.and_then(|(c, s)| session.history.execute(&mut session.doc, c).ok().map(|()| s)) {
            self.canvas.tool.selection.ids = select;
            self.changed();
        }
    }

    pub fn auto_layout(&mut self) {
        if self.wide_now() {
            // (Canvases are not put into groups.)
            if self.split_selection().0.is_empty() {
                self.across(|app| app.auto_layout());
            }
            return;
        }
        let ids = self.canvas.tool.selection.ids.clone();
        let step = self.session.doc.unit().step();
        let session = &mut self.session;
        let made = editor::autolayout::wrap(&mut session.doc, &ids, step)
            .and_then(|(c, frame)| session.history.execute(&mut session.doc, c).ok().map(|()| frame));
        if let Some(frame) = made {
            self.canvas.tool.selection.ids = vec![frame];
            self.changed();
        }
    }

    /// Ctrl+D: a copy right above; if the last copies were moved, the new
    /// ones move the same way (like Figma).
    fn duplicate(&mut self) {
        if self.wide_now() {
            return self.across(|app| app.duplicate());
        }
        if self.whole_item_selected() {
            self.duplicate_item();
            return;
        }
        let ids = self.canvas.tool.selection.ids.clone();
        if ids.is_empty() {
            return;
        }
        let zero = Length::default();
        let offset = match &self.canvas.duplicate_memory {
            Some((copies, x, y)) if *copies == ids => (*x, *y),
            _ => (zero, zero),
        };
        let session = &mut self.session;
        let made = editor::clipboard::duplicate(&mut session.doc, &ids, offset)
            .and_then(|(c, new)| session.history.execute(&mut session.doc, c).ok().map(|()| new));
        if let Some(new_ids) = made {
            self.canvas.tool.selection.ids = new_ids.clone();
            self.canvas.tool.last_move = None;
            self.changed();
            self.canvas.duplicate_memory = Some((new_ids, offset.0, offset.1));
        }
    }

    /// Ctrl+B / Ctrl+I on the selected text frames.
    fn text_style_key(&mut self, bold: bool) {
        if self.wide_now() {
            return self.across(|app| app.text_style_key(bold));
        }
        let ids = self.canvas.tool.selection.ids.clone();
        let session = &mut self.session;
        let (doc, history) = (&mut session.doc, &mut session.history);
        let done = if bold {
            editor::text_style::toggle_bold(doc, history, &ids, None)
        } else {
            editor::text_style::toggle_italic(doc, history, &ids, None)
        };
        if done {
            self.changed();
        }
    }

    /// Ctrl+Shift+> / < on the selected text frames: all their text 1 pt
    /// bigger or smaller.
    fn text_size_key(&mut self, bigger: bool) {
        if self.wide_now() {
            return self.across(|app| app.text_size_key(bigger));
        }
        let ids = self.canvas.tool.selection.ids.clone();
        let change = editor::text_style::CharChange::SizeBy(document::units::Length::from_pt(if bigger { 1.0 } else { -1.0 }));
        let session = &mut self.session;
        if editor::text_style::change_chars(&mut session.doc, &mut session.history, &ids, None, &change) {
            self.changed();
        }
    }

    pub fn undo(&mut self, redo: bool) {
        if self.canvas.tool.is_moving() {
            return;
        }
        self.canvas.tool.forget_whole_angle();
        self.change_state(|app| {
            let session = &mut app.session;
            if redo { session.history.redo(&mut session.doc) } else { session.history.undo(&mut session.doc) }
        });
    }

    /// Something that puts the document in another state as a whole (undo,
    /// redo, going to another version); the window follows it.
    pub fn change_state(&mut self, change: impl FnOnce(&mut App) -> Result<bool, document::edit::EditError>) {
        let before = (self.session.doc.place, self.session.doc.item.id);
        let view = self.viewport.canvas_view(&self.session.doc);
        match change(self) {
            Ok(true) => {
                // The change was in another item: the window goes there.
                if (self.session.doc.place, self.session.doc.item.id) != before {
                    self.viewport.user_view = view;
                    self.arrived_in_item(self.viewport.page);
                }
                let gone = self.typing.edit.as_mut().is_some_and(|e| !e.refresh(&self.session.doc));
                if gone {
                    self.typing.edit = None;
                    self.typing.preedit = None;
                }
                let wide = self.canvas.wide.on;
                if wide {
                    let ids = std::mem::take(&mut self.canvas.tool.selection.ids);
                    self.select_anywhere(ids, None);
                } else {
                    self.canvas.tool.forget_missing(&self.session.doc);
                }
                self.stop_linking();
                if let Some(e) = &self.typing.edit {
                    self.canvas.tool.selection.ids = vec![e.shown];
                }
                // The selection may now be on another page (an undone move).
                let doc = &self.session.doc;
                let page = self.canvas.tool.selection.ids.first().filter(|_| !wide).and_then(|id| document::pages::page_of_object(doc, *id));
                match page {
                    Some(p) => self.viewport.set_page(doc, p),
                    None if self.viewport.page >= doc.pages.len() => self.viewport.go_to_page(doc, usize::MAX),
                    None => {}
                }
                self.changed();
                if self.is_editing_text() {
                    self.show_caret();
                }
            }
            Ok(false) => {}
            Err(e) => eprintln!("Could not undo: {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::keyboard::KeyCode;

    #[test]
    fn shortcuts_work_in_every_layout() {
        // English: the letter typed.
        assert_eq!(shortcut_letter(&Key::Character("z"), PhysicalKey::Code(KeyCode::KeyZ)), Some('z'));
        // French AZERTY: the letter typed, not the key's place.
        assert_eq!(shortcut_letter(&Key::Character("w"), PhysicalKey::Code(KeyCode::KeyZ)), Some('w'));
        // Russian: the key's place on an English keyboard.
        assert_eq!(shortcut_letter(&Key::Character("я"), PhysicalKey::Code(KeyCode::KeyZ)), Some('z'));
        assert_eq!(shortcut_letter(&Key::Character("ю"), PhysicalKey::Code(KeyCode::Period)), Some('.'));
        // Russian: the slash key types "." but Ctrl+/ still searches.
        assert_eq!(shortcut_letter(&Key::Character("."), PhysicalKey::Code(KeyCode::Slash)), Some('/'));
        assert_eq!(shortcut_letter(&Key::Character("0"), PhysicalKey::Code(KeyCode::Digit0)), Some('0'));
    }
}

impl CanvasState {
    /// Another document came into the window: forget what belonged to the old one.
    pub fn document_replaced(&mut self) {
        self.tool.clear();
        self.duplicate_memory = None;
        self.paste_memory = None;
        self.held = None;
        self.hovered = None;
        self.gap = None;
        self.hot_gap = None;
        self.linking = None;
    }
}
