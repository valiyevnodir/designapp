//! DesignApp (built in Step 13, which replaced the earlier GTK window): pure
//! Rust, winit for the window and input, our own widgets, the renderer's
//! pixels shown through the graphics card when the computer has a real one,
//! otherwise through shared memory (`DESIGNAPP_CPU=1` forces that). Run:
//! `cargo run -p designapp -- [file.pdf]`; the command-line tools are in `cli.rs`.

mod access;
mod across;
mod bars;
mod canvas;
mod cli;
mod clipboard;
mod gpu;
mod guides;
mod image_adjust;
mod image_panel;
mod images;
mod history_panel;
mod items;
mod dialogs;
mod drop;
mod export;
mod flow_panel;
mod focus;
mod layout_panel;
mod line_panel;
mod links;
mod main_menu;
mod masters_panel;
mod page_panel;
mod pages_panel;
mod print;
mod tab_ruler;
mod find_bar;
mod right_panel;
mod spacing;
mod text_panel;
mod story_panel;
mod text;
mod zoom;

use editor::session::{self, Session};
use editor::settings::Settings;
use render::{Overlay, Renderer, Viewport};
use softbuffer::{Context, Surface};
use std::error::Error;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::Arc;
use winit::application::ApplicationHandler;
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, OwnedDisplayHandle};
use winit::keyboard::Key;
use winit::window::{Window, WindowAttributes, WindowId};

/// Pinch zoom strength. Higher = faster (owner: 1.8 is right).
const PINCH_SPEED: f64 = 1.8;
/// Ctrl + two-finger zoom: per window pixel of finger movement.
const TOUCHPAD_ZOOM_SPEED: f64 = 0.003;
/// Two-finger scrolling: window pixels moved per pixel of finger movement
/// (owner: 1 was too slow).
const TOUCHPAD_PAN_SPEED: f64 = 2.0;
/// The renderer draws into a picture rounded up to this many real pixels, so
/// resizing the window does not make it start over at every step.
const SIZE_STEP: u32 = 256;
/// Window pixels per mouse wheel notch.
const WHEEL_PAN_STEP: f64 = 60.0;
/// Ctrl + mouse wheel zoom per notch (0.1 is about 10 %).
const WHEEL_ZOOM_STEP: f64 = 0.1;

struct App {
    session: Session,
    viewport: Viewport,
    renderer: Renderer,
    overlay: Overlay,
    window: Option<Arc<dyn Window>>,
    /// The pointers for turning a shape, one per corner (top-left, top-right,
    /// bottom-right, bottom-left).
    rotate_cursors: Vec<winit::cursor::CustomCursor>,
    /// How the picture gets into the window.
    screen: Option<Screen>,
    /// The screen (monitor) the window is on, for actual size (Step 20c).
    monitor: zoom::Monitor,
    /// Where the mouse is: on the canvas (`pointer`, canvas pixels) and in
    /// the window (`mouse`, window pixels).
    pointer: (f64, f64),
    mouse: (f64, f64),
    /// The toolbar and status line: their widgets, the mouse on them, colors.
    widgets: ui::Widgets,
    widget_state: ui::WidgetState,
    theme: ui::Theme,
    /// A light/dark change from the desktop, waiting to be applied.
    theme_change: Arc<std::sync::Mutex<Option<bool>>>,
    /// The tooltip now due has been drawn.
    tip_shown: bool,
    settings: Settings,
    /// Tools, the mouse and keys on the canvas, saving timers.
    canvas: canvas::CanvasState,
    /// Typing in a text frame.
    typing: text::Typing,
    /// A guide being dragged, or its position box.
    guides: guides::GuideState,
    /// The left panel: the pages.
    pages: pages_panel::PagesPanel,
    /// The right panel: the selection's properties.
    right: right_panel::RightPanel,
    /// The fonts of this computer (scanned in the background).
    fonts: text_panel::Fonts,
    /// The scanned fonts, handed over by the scanning thread.
    fonts_found: Arc<std::sync::Mutex<Option<editor::font_library::FontLibrary>>>,
    /// A picture was read in the background (set by its thread).
    pictures_ready: Arc<std::sync::atomic::AtomicBool>,
    meter: FrameMeter,
    /// When the window last changed size and no picture of the new size has
    /// been shown yet (to measure how long that takes).
    resized_at: Option<std::time::Instant>,
    /// The main menu, open (and which menu bar title it belongs to).
    main_menu: Option<ui::MainMenu>,
    menu_title_open: Option<usize>,
    /// What the last right-click on the page was over.
    context: Option<main_menu::ContextTarget>,
    /// The last press on the title row (a second one soon after = maximize).
    title_press: Option<std::time::Instant>,
    /// The pointer shows a window-resize arrow (put back when leaving the edge).
    edge_cursor: bool,
    /// The document's name being typed in the title row, and where the name sits.
    doc_rename: Option<ui::TextField>,
    /// Find and replace (Step 19b).
    find: find_bar::FindBar,
    /// The story editor beside the pages (Step 22).
    story: story_panel::StoryPanel,
    /// The version history, in the right panel's place.
    history: history_panel::HistoryPanel,
    title_name_rect: std::cell::Cell<[f64; 4]>,
    /// The mouse is over the document's name (it shows a soft box).
    title_name_hovered: bool,
    /// Quit was chosen (saving is checked first), and may now end.
    quit_requested: bool,
    quit_ready: bool,
    /// Message boxes and file dialogs.
    dialogs: dialogs::Dialogs,
    /// The description for screen readers.
    access: access::Access,
    /// Where the keyboard is (an area and a control in it).
    focus: focus::Focus,
    /// Files or a picture being dragged into the window.
    drop: drop::DropState,
    /// The memory mode in use (Step 15d-2).
    memory: editor::memory::MemoryMode,
    /// The desktop's display (to make the window's picture output again).
    display: Option<OwnedDisplayHandle>,
}

/// Prints frames per second to the terminal once a second while drawing,
/// with the slowest frame's parts (render, convert, show) in milliseconds,
/// and how soon a new window size is shown. Only when the environment
/// variable DESIGNAPP_FPS is set: `DESIGNAPP_FPS=1 cargo run -p designapp`.
#[derive(Default)]
struct FrameMeter {
    since: Option<std::time::Instant>,
    last: Option<std::time::Instant>,
    frames: u32,
    /// The slowest frame of this second: (total, render, convert, show) ms.
    slowest: (f64, f64, f64, f64),
}

fn measuring() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("DESIGNAPP_FPS").is_some())
}

impl FrameMeter {
    fn frame(&mut self, render: f64, convert: f64, show: f64) {
        if !measuring() {
            return;
        }
        let now = std::time::Instant::now();
        // After a pause (nothing drawn), start counting afresh.
        if self.last.is_some_and(|l| now.duration_since(l).as_secs_f64() > 0.5) {
            *self = FrameMeter::default();
        }
        self.last = Some(now);
        let since = *self.since.get_or_insert(now);
        self.frames += 1;
        let total = render + convert + show;
        if total > self.slowest.0 {
            self.slowest = (total, render, convert, show);
        }
        let elapsed = now.duration_since(since).as_secs_f64();
        if elapsed >= 1.0 {
            let (t, r, c, s) = self.slowest;
            eprintln!(
                "{:5.1} frames/s   slowest frame {t:5.1} ms (render {r:4.1}, convert {c:4.1}, show {s:4.1})",
                self.frames as f64 / elapsed
            );
            *self = FrameMeter { last: self.last, ..FrameMeter::default() };
        }
    }
}

/// Shared memory (softbuffer, the default) or the graphics card (wgpu).
enum Screen {
    Cpu(Surface<OwnedDisplayHandle, Arc<dyn Window>>),
    Gpu(Box<gpu::Gpu>),
}

impl App {
    fn window(&self) -> Option<&dyn Window> {
        self.window.as_deref()
    }

    fn scale_factor(&self) -> f64 {
        self.window().map_or(1.0, |w| w.scale_factor())
    }

    /// The way the picture gets into the window: the graphics card when there
    /// is a real one, otherwise shared memory (DESIGNAPP_CPU=1 and the Light
    /// memory mode use shared memory: the graphics driver alone takes about
    /// 140 MB).
    fn make_screen(&self, window: Arc<dyn Window>) -> Result<Screen, String> {
        let display = self.display.clone().ok_or("no display")?;
        let gpu = if std::env::var_os("DESIGNAPP_CPU").is_some() {
            Err("shared memory chosen (DESIGNAPP_CPU)".to_string())
        } else if self.memory == editor::memory::MemoryMode::Light {
            Err("shared memory chosen (Light memory use)".to_string())
        } else {
            gpu::Gpu::new(display.clone(), window.clone()).map(|g| Screen::Gpu(Box::new(g)))
        };
        let screen = gpu.or_else(|why| {
            if measuring() {
                eprintln!("Showing the picture through shared memory: {why}");
            }
            Context::new(display).and_then(|c| Surface::new(&c, window.clone())).map(Screen::Cpu).map_err(|e| e.to_string())
        });
        if measuring() && matches!(screen, Ok(Screen::Gpu(_))) {
            eprintln!("Showing the picture through the graphics card");
        }
        screen
    }

    /// The memory mode from the settings, applied: picture copies' budget.
    fn apply_memory(&mut self) {
        use editor::memory::{effective, picture_budget, MemoryMode};
        self.memory = effective(self.settings.memory_mode);
        let budget = picture_budget(self.memory, render::picture_bytes() as u64);
        render::set_picture_memory(budget as usize, self.memory == MemoryMode::Light);
    }

    /// View > Memory use: a choice (None = automatic), remembered, applied at
    /// once (also how the window is drawn: with or without the graphics card).
    fn choose_memory(&mut self, choice: Option<editor::memory::MemoryMode>) {
        self.settings.memory_mode = choice;
        let _ = self.settings.save();
        let before = self.memory;
        self.apply_memory();
        if before != self.memory {
            if let Some(window) = self.window.clone() {
                // The old way out of the window goes first.
                self.screen = None;
                match self.make_screen(window) {
                    Ok(s) => self.screen = Some(s),
                    Err(e) => eprintln!("Could not draw into the window: {e}"),
                }
                self.resized();
            }
        }
        self.update_overlay();
    }

    fn redraw(&self) {
        if let Some(w) = self.window() {
            w.request_redraw();
        }
    }

    /// The canvas got a new size (real pixels): the view works in window pixels.
    fn resized(&mut self) {
        let (Some(window), Some(screen)) = (self.window.as_ref(), self.screen.as_mut()) else { return };
        let size = window.surface_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else { return };
        match screen {
            Screen::Cpu(surface) => {
                if let Err(e) = surface.resize(w, h) {
                    eprintln!("Could not resize the window picture: {e}");
                    return;
                }
            }
            Screen::Gpu(gpu) => gpu.resize(w.get(), h.get()),
        }
        self.resized_at.get_or_insert_with(std::time::Instant::now);
        self.canvas_area_changed();
    }

    /// The canvas is the window right of the left panel and below the
    /// toolbar; when the panel's width changes, the pages stay where they
    /// are in the window.
    fn canvas_area_changed(&mut self) {
        let Some(window) = self.window.as_ref() else { return };
        let size = window.surface_size();
        let factor = window.scale_factor();
        let left = self.left_width();
        if let (Some(before), Some(v)) = (self.pages.applied_width, self.viewport.user_view.as_mut()) {
            v.left += before - left;
        }
        self.pages.applied_width = Some(left);
        self.viewport.width = (size.width as f64 / factor - left - self.story_width() - self.right_width()).max(1.0);
        self.viewport.height = (size.height as f64 / factor - bars::TOOLBAR_H).max(1.0);
        self.update_overlay();
        self.redraw();
    }

    /// Where the canvas starts in the window (window pixels).
    pub fn canvas_origin(&self) -> (f64, f64) {
        (self.left_width(), bars::TOOLBAR_H)
    }

    fn draw(&mut self) {
        self.catch_up();
        self.forget_typography();
        self.forget_line_style();
        // Things that move by themselves: edge scrolling, sliding items,
        // the page list while a page is dragged at its edge.
        self.edge_scroll_step();
        if self.page_edge_step() {
            self.redraw();
        }
        self.sync_layers_open();
        self.reveal_current_page();
        if self.animating() {
            self.overlay.slides = self.canvas_slides();
        }
        // Half-typed letters are shown in a copy of the document.
        let mut shown = self.preedit_document();
        // The toolbar, built for every picture so it always shows the
        // current zoom, save state, selection and mouse position.
        self.update_hundred();
        self.story_sync();
        self.prepare_wide_panel();
        self.widgets = self.build_widgets();
        // Screen readers get the description of what this picture shows.
        self.access_update();
        // (The items' names lie on the canvas, under the panels.)
        self.overlay.ui = self.item_name_pieces();
        self.overlay.ui.extend(self.widgets.draw(&self.theme, &self.widget_state, self.window_size()));
        // The mouse's place on the rulers (window pixels), over the canvas only.
        let (mx, my) = self.mouse;
        self.overlay.pointer = (my >= bars::TOOLBAR_H && !self.widgets.on_bar(self.mouse)).then_some((mx, my));
        let (ox, oy) = self.canvas_origin();
        let (Some(window), Some(screen)) = (self.window.as_ref(), self.screen.as_mut()) else { return };
        let size = window.surface_size();
        let factor = window.scale_factor();
        let doc = shown.as_mut().unwrap_or(&mut self.session.doc);
        let (Some(view), false) = (self.viewport.canvas_view(doc), doc.pages.is_empty()) else { return };
        // The canvas starts below the toolbar, right of the left panel.
        let view = render::View { left: view.left + ox, top: view.top + oy, ..view };
        let (w, h) = (size.width as usize, size.height as usize);
        let round_up = |v: u32| (v.div_ceil(SIZE_STEP) * SIZE_STEP).min(u16::MAX as u32) as u16;
        let (pw, ph) = (round_up(size.width), round_up(size.height));
        let page = self.viewport.page.min(doc.pages.len() - 1);
        let t0 = std::time::Instant::now();
        let pixels = self.renderer.render_project(doc, page, &self.overlay, view, factor, pw, ph);
        render::end_frame();
        let t1 = std::time::Instant::now();
        window.pre_present_notify();
        let row = pw as usize * 4;
        let t2;
        match screen {
            Screen::Cpu(surface) => {
                let Ok(mut buffer) = surface.buffer_mut() else { return };
                // The window's part of the picture, RGBA bytes -> one 0RGB
                // number per pixel (the picture is opaque).
                for (y, out_row) in buffer.chunks_exact_mut(w).take(h).enumerate() {
                    let line = &pixels[y * row..y * row + w * 4];
                    for (out, px) in out_row.iter_mut().zip(line.as_chunks::<4>().0) {
                        *out = (px[0] as u32) << 16 | (px[1] as u32) << 8 | px[2] as u32;
                    }
                }
                t2 = std::time::Instant::now();
                if let Err(e) = buffer.present() {
                    eprintln!("Could not show the picture: {e}");
                }
            }
            Screen::Gpu(gpu) => {
                t2 = std::time::Instant::now();
                if let Err(e) = gpu.present(pixels, row) {
                    eprintln!("Could not show the picture: {e}");
                }
            }
        }
        let ms = |a: std::time::Instant, b: std::time::Instant| (b - a).as_secs_f64() * 1000.0;
        let t3 = std::time::Instant::now();
        self.meter.frame(ms(t0, t1), ms(t1, t2), ms(t2, t3));
        // Drawn quickly while the view moved: once more, exactly, when it
        // rests; then small pictures of the pages are made ahead of time.
        self.canvas.still_at = self.renderer.moving().then(|| t3 + std::time::Duration::from_millis(90));
        if !self.renderer.moving() {
            render::prepare_text(&self.session.doc);
        }
        if let Some(at) = self.resized_at.take().filter(|_| measuring()) {
            eprintln!("new size {}x{}: shown {:.1} ms after the size changed", size.width, size.height, ms(at, t3));
        }
    }

}

impl ApplicationHandler for App {
    fn can_create_surfaces(&mut self, event_loop: &dyn ActiveEventLoop) {
        let attributes = WindowAttributes::default()
            .with_title("DesignApp")
            // Our own title row (menus, name, window buttons) instead of the desktop's.
            .with_decorations(false)
            .with_surface_size(winit::dpi::LogicalSize::new(1200.0, 800.0));
        let window = match event_loop.create_window(attributes) {
            Ok(w) => w,
            Err(e) => {
                eprintln!("Could not open a window: {e}");
                event_loop.exit();
                return;
            }
        };
        let window: Arc<dyn Window> = Arc::from(window);
        // Light or dark: the desktop's setting (on Linux through the XDG
        // desktop portal; winit does not report it on KDE Wayland), else
        // what winit knows; changes are followed while the app runs.
        let dark = system_dark().or(window.theme().map(|t| t == winit::window::Theme::Dark)).unwrap_or(false);
        self.theme = if dark { ui::Theme::dark() } else { ui::Theme::light() };
        let proxy = event_loop.create_proxy();
        let changed = self.theme_change.clone();
        std::thread::spawn(move || {
            let Ok(watcher) = dark_light::subscribe() else { return };
            for mode in watcher.iter() {
                *changed.lock().unwrap_or_else(|e| e.into_inner()) = Some(mode == dark_light::Mode::Dark);
                proxy.wake_up();
            }
        });
        // The fonts of this computer, looked for in the background.
        let (found, proxy) = (self.fonts_found.clone(), event_loop.create_proxy());
        std::thread::spawn(move || {
            let library = editor::font_library::FontLibrary::scan(&editor::font_library::system_font_dirs());
            *found.lock().unwrap_or_else(|e| e.into_inner()) = Some(library);
            proxy.wake_up();
        });
        self.display = Some(event_loop.owned_display_handle());
        // The turning pointers (our own pictures; the system has none).
        let scale = window.scale_factor();
        self.rotate_cursors = (0..4)
            .filter_map(|corner| {
                let (size, rgba) = render::rotate_cursor(corner, scale);
                let source = winit::cursor::CustomCursorSource::from_rgba(rgba, size, size, size / 2, size / 2).ok()?;
                event_loop.create_custom_cursor(source).ok()
            })
            .collect();
        self.window = Some(window.clone());
        self.apply_memory();
        let screen = self.make_screen(window.clone());
        match screen {
            Ok(s) => self.screen = Some(s),
            Err(e) => {
                eprintln!("Could not draw into the window: {e}");
                event_loop.exit();
                return;
            }
        }
        self.window = Some(window);
        // The first start: where the documents go; a file changed elsewhere: ask.
        self.dialogs.proxy = Some(event_loop.create_proxy());
        // A picture read in the background is ready: draw again.
        let proxy = event_loop.create_proxy();
        let ready = self.pictures_ready.clone();
        render::on_pictures_ready(move || {
            ready.store(true, std::sync::atomic::Ordering::Relaxed);
            proxy.wake_up();
        });
        self.start_access(event_loop.create_proxy());
        let changed = self.dialogs.startup_opened.take();
        let problem = self.dialogs.startup_problem.take();
        let then = move |app: &mut App| {
            if let Some(s) = changed {
                app.ask_changed_outside(s);
            }
            if let Some(why) = problem {
                app.tell(&ui::tr!("ask-could-not-open"), &why);
            }
        };
        if self.settings.library.is_none() {
            self.ask_for_library(then);
        } else {
            then(self);
        }
        self.apply_aid_settings();
        self.update_overlay();
        self.resized();
    }

    /// Raw pointer motion: drives a label drag while the pointer is locked.
    fn device_event(&mut self, _: &dyn ActiveEventLoop, _: Option<winit::event::DeviceId>, event: winit::event::DeviceEvent) {
        // (On Wayland the motion is in window pixels, like the pointer's.)
        if let winit::event::DeviceEvent::PointerMotion { delta } = event {
            self.right_motion(delta.0);
        }
    }

    /// The desktop's light/dark setting changed (see `can_create_surfaces`).
    fn proxy_wake_up(&mut self, _: &dyn ActiveEventLoop) {
        // Pictures read in the background are ready (the page list too).
        if self.pictures_ready.swap(false, std::sync::atomic::Ordering::Relaxed) {
            self.redraw();
        }
        // A file dialog answered.
        self.file_dialog_answered();
        // An export finished.
        self.export_finished();
        // The print window answered.
        self.print_answered();
        // Small pictures for the page chooser are ready.
        self.page_pictures_ready();
        // A screen reader asked or pressed something.
        self.access_wake();
        // The fonts of this computer are found: fonts the text needs come back.
        let found = self.fonts_found.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(library) = found {
            editor::text_fonts::find_missing(&mut self.session.doc, &library);
            document::layout::relayout(&mut self.session.doc);
            self.fonts.families = editor::text_fonts::families(&library);
            self.fonts.library = Some(Arc::new(library));
            self.update_overlay();
        }
        if let Some(dark) = self.theme_change.lock().unwrap_or_else(|e| e.into_inner()).take() {
            self.theme = if dark { ui::Theme::dark() } else { ui::Theme::light() };
            self.redraw();
        }
    }

    fn about_to_wait(&mut self, event_loop: &dyn ActiveEventLoop) {
        // Quit (menu, Ctrl+Q, the close button): saved first, or asked.
        if std::mem::take(&mut self.quit_requested) {
            self.request_quit();
        }
        if self.quit_ready {
            event_loop.exit();
            return;
        }
        let next = self.run_timers();
        if self.animating() {
            self.redraw();
        }
        event_loop.set_control_flow(match next {
            Some(t) => ControlFlow::WaitUntil(t),
            None => ControlFlow::Wait,
        });
    }

    fn window_event(&mut self, event_loop: &dyn ActiveEventLoop, _window: WindowId, event: WindowEvent) {
        let factor = self.scale_factor();
        // A key or the button released: the drag goes to its last place first.
        if !matches!(event, WindowEvent::PointerMoved { .. } | WindowEvent::RedrawRequested) {
            self.catch_up();
        }
        // The right panel works on a selection across pages as a whole.
        if self.canvas.wide.on && self.is_for_right_panel(&event) && self.wide_now() {
            self.across(|app| app.window_event(event_loop, _window, event));
            self.note_wide_menu();
            return;
        }
        match event {
            // Files or pictures dragged in from other programs.
            WindowEvent::DragEntered { id, position } => self.drag_entered(event_loop, id, position.map(|p| (p.x / factor, p.y / factor))),
            WindowEvent::DragPosition { position, .. } => self.drag_moved(position.x / factor, position.y / factor),
            WindowEvent::DragLeft { .. } => self.drag_left(),
            WindowEvent::DragDropped { id, .. } => self.dropped(event_loop, id),
            WindowEvent::DataTransferReceived { serial, value, .. } => self.transfer_received(serial, value.as_ref()),
            // Closing saves first (a failed save asks).
            WindowEvent::CloseRequested => self.request_quit(),
            WindowEvent::SurfaceResized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                self.resized();
                self.update_monitor();
            }
            WindowEvent::Moved(_) => self.update_monitor(),
            WindowEvent::RedrawRequested => self.draw(),
            // Screen readers follow which window has the keyboard.
            WindowEvent::Focused(on) => self.access_focus(on),
            WindowEvent::ThemeChanged(theme) => {
                self.theme = if theme == winit::window::Theme::Dark { ui::Theme::dark() } else { ui::Theme::light() };
                self.update_overlay();
            }
            WindowEvent::PointerMoved { position, .. } => {
                self.set_mouse(position.x / factor, position.y / factor);
                let over_name = self.on_title_name(self.mouse);
                if over_name != self.title_name_hovered {
                    self.title_name_hovered = over_name;
                    self.redraw();
                }
                // A message box: only its buttons react.
                if self.message_open() {
                    self.message_hover(self.mouse);
                    return;
                }
                if self.tab_ruler_dragging() {
                    self.tab_ruler_move();
                    return;
                }
                let holding = self.canvas.held.is_some() || self.typing.dragging;
                // Near the window's edges: the pointer shows it can resize.
                if !holding && !self.right_holding() && !self.panel_holding() {
                    if let Some(dir) = self.resize_edge(self.mouse) {
                        self.set_cursor(resize_cursor(dir));
                        self.edge_cursor = true;
                        return;
                    }
                    if std::mem::take(&mut self.edge_cursor) {
                        self.set_cursor(winit::cursor::CursorIcon::Default);
                    }
                }
                if self.main_menu_open() {
                    self.main_menu_hover(self.mouse);
                    return;
                }
                if self.menu_open() {
                    self.menu_hover(self.mouse);
                    return;
                }
                if self.font_list_open() && self.on_font_list(self.mouse) {
                    self.font_list_hover(self.mouse);
                    if let Some(w) = self.window() {
                        w.set_cursor(winit::cursor::CursorIcon::Default.into());
                    }
                    return;
                }
                // The story editor: held, or the mouse over it.
                if self.story_holding() || (!holding && !self.right_holding() && !self.panel_holding() && self.on_story(self.mouse) && !self.guide_box_open()) {
                    self.unhover();
                    if self.widgets.hover(&mut self.widget_state, Some(self.mouse)) {
                        self.tip_shown = false;
                        self.redraw();
                    }
                    self.story_moved(self.mouse);
                    return;
                }
                // The right panel: its edge, a label or picker drag held, or
                // the mouse over it.
                if self.right_holding() || (!holding && !self.panel_holding() && self.on_right_panel(self.mouse) && !self.guide_box_open()) {
                    self.unhover();
                    self.widgets.hover(&mut self.widget_state, None);
                    let icon = self.right_cursor(self.mouse);
                    if let Some(w) = self.window() {
                        w.set_cursor(icon.into());
                    }
                    self.right_moved(self.mouse);
                    return;
                }
                // The left panel: a page or its edge held, or the mouse over it.
                if self.panel_holding() || (!holding && self.on_left_panel(self.mouse) && !self.guide_box_open()) {
                    self.widgets.hover(&mut self.widget_state, None);
                    let icon = self.panel_cursor(self.mouse);
                    if let Some(w) = self.window() {
                        w.set_cursor(icon.into());
                    }
                    self.panel_moved(self.mouse);
                    return;
                }
                if !holding && self.widgets.on_bar(self.mouse) {
                    // Over the toolbar or status line: the buttons, not the canvas.
                    self.unhover();
                    if let Some(w) = self.window() {
                        w.set_cursor(winit::cursor::CursorIcon::Default.into());
                    }
                    if self.widgets.hover(&mut self.widget_state, Some(self.mouse)) {
                        self.tip_shown = false;
                        self.update_overlay();
                    }
                } else {
                    self.widgets.hover(&mut self.widget_state, None);
                    // A mouse tells its place far more often than a picture
                    // is drawn, and every step of a drag can move the text
                    // of a book: only the latest place counts, with the
                    // next picture (`draw`) or before anything else.
                    if self.canvas.held.is_some() || self.typing.dragging {
                        self.canvas.moved_since = true;
                        self.redraw();
                    } else {
                        self.moved();
                    }
                    if !holding {
                        // The mouse position in the status line.
                        self.update_overlay();
                    }
                }
            }
            WindowEvent::PointerLeft { .. } => {
                self.unhover();
                self.panel_left();
                if self.widgets.hover(&mut self.widget_state, None) {
                    self.update_overlay();
                }
            }
            WindowEvent::PointerButton { state, button, position, .. } => {
                let which = button.clone().mouse_button();
                self.set_mouse(position.x / factor, position.y / factor);
                let on_bar = self.canvas.held.is_none() && self.widgets.on_bar(self.mouse);
                // A press hides the focus ring; on the page it gives the page the keys.
                if state == ElementState::Pressed {
                    let on_canvas = !on_bar && !self.on_right_panel(self.mouse) && !self.on_left_panel(self.mouse);
                    self.focus_mouse(on_canvas);
                }
                // Renaming the document: a press in its field moves the cursor,
                // anywhere else applies the new name.
                if state == ElementState::Pressed && self.doc_rename.is_some() && !self.message_open() && self.rename_press(self.mouse) {
                    return;
                }
                // A message box: only its buttons react (the window waits).
                if self.message_open() {
                    if state == ElementState::Pressed && which == Some(MouseButton::Left) {
                        self.message_press(self.mouse);
                    }
                    return;
                }
                // The title row and the window's edges (when no menu is open):
                // a menu title opens its menu; the empty part moves the window
                // (double-click: maximize; right-click: the desktop's window
                // menu); the edges resize it.
                if state == ElementState::Pressed && !self.main_menu_open() && self.canvas.held.is_none() {
                    let left = which == Some(MouseButton::Left);
                    if let (true, Some(dir)) = (left, self.resize_edge(self.mouse)) {
                        if let Some(w) = self.window() {
                            let _ = w.drag_resize_window(dir);
                        }
                        return;
                    }
                    if let (true, Some(i)) = (left, self.menu_title_at(self.mouse)) {
                        self.open_bar_menu(i);
                        return;
                    }
                    // A click on the document's name: type a new one.
                    if left && self.on_title_name(self.mouse) {
                        self.start_doc_rename();
                        return;
                    }
                    if self.on_title_space(self.mouse) {
                        if left {
                            let now = std::time::Instant::now();
                            if self.title_press.is_some_and(|t| now.duration_since(t).as_secs_f64() < 0.4) {
                                self.title_press = None;
                                self.toggle_maximized();
                            } else {
                                self.title_press = Some(now);
                                if let Some(w) = self.window() {
                                    let _ = w.drag_window();
                                }
                            }
                        } else if which == Some(MouseButton::Right) {
                            if let Some(w) = self.window() {
                                w.show_window_menu(winit::dpi::LogicalPosition::new(self.mouse.0, self.mouse.1).into());
                            }
                        }
                        return;
                    }
                }
                // An open menu takes the clicks (outside, it closes).
                if self.main_menu_open() {
                    match state {
                        ElementState::Pressed => self.main_menu_press(self.mouse),
                        ElementState::Released => self.main_menu_release(self.mouse),
                    }
                    return;
                }
                // The font list takes the next press (outside, it closes).
                if self.font_list_open() && !self.menu_open() {
                    if state == ElementState::Pressed {
                        self.font_list_press(self.mouse);
                    }
                    return;
                }
                if self.menu_open() {
                    match state {
                        ElementState::Pressed => self.menu_press(self.mouse),
                        ElementState::Released => self.menu_release(self.mouse),
                    }
                    return;
                }
                // The find bar's fields (its buttons work like the toolbar's).
                if state == ElementState::Pressed && which == Some(MouseButton::Left) && self.canvas.held.is_none() && self.find_press(self.mouse) {
                    return;
                }
                // The tab ruler over the frame being typed in.
                if self.tab_ruler_dragging() && state == ElementState::Released {
                    self.tab_ruler_release();
                    return;
                }
                if state == ElementState::Pressed && which == Some(MouseButton::Left) && self.canvas.held.is_none() && self.tab_ruler_press(self.mouse) {
                    return;
                }
                // The right panel: the color picker takes the next press
                // (outside it, it closes); a held label or picker lets go.
                if self.right_holding() && state == ElementState::Released {
                    self.right_release();
                    return;
                }
                if self.picker_open() && state == ElementState::Pressed {
                    self.right_press(self.mouse);
                    return;
                }
                if state == ElementState::Pressed && self.typography_press(self.mouse) {
                    return;
                }
                if state == ElementState::Pressed && self.line_style_press(self.mouse) {
                    return;
                }
                if self.right_typing() && state == ElementState::Pressed && !self.on_right_panel(self.mouse) {
                    self.right_commit();
                }
                // The story editor.
                if self.story_holding() && state == ElementState::Released {
                    self.story_release();
                    return;
                }
                if state == ElementState::Pressed && self.canvas.held.is_none() && !self.typing.dragging && !self.guide_box_open() && self.on_story(self.mouse) {
                    match which {
                        Some(MouseButton::Left) if self.story_press(self.mouse) => return,
                        Some(MouseButton::Right) => {
                            self.story_context_menu();
                            return;
                        }
                        _ => {}
                    }
                }
                if state == ElementState::Pressed && which == Some(MouseButton::Right) && self.history_open() && self.on_right_panel(self.mouse) {
                    self.history_right_click(self.mouse);
                    return;
                }
                // The middle button (a touchpad's middle) works on the panel's
                // labels like the left one; it never moves the page from there.
                if state == ElementState::Pressed
                    && matches!(which, Some(MouseButton::Left | MouseButton::Middle))
                    && self.canvas.held.is_none()
                    && !self.typing.dragging
                    && !self.guide_box_open()
                    && self.on_right_panel(self.mouse)
                {
                    self.right_press(self.mouse);
                    return;
                }
                // A layer being renamed: a click outside the panel applies it.
                if self.renaming_layer() && state == ElementState::Pressed && !self.on_left_panel(self.mouse) {
                    self.apply_rename();
                }
                // The left panel (pages, its width handle).
                if self.panel_holding() && state == ElementState::Released {
                    self.panel_release();
                    return;
                }
                let free = self.canvas.held.is_none() && !self.typing.dragging && !self.guide_box_open();
                if free && state == ElementState::Pressed && self.on_left_panel(self.mouse) {
                    match button.mouse_button() {
                        Some(MouseButton::Left) => self.panel_press(self.mouse, false),
                        Some(MouseButton::Right) => self.panel_press(self.mouse, true),
                        _ => {}
                    }
                    return;
                }
                match (state, button.mouse_button()) {
                    // The guide's position box: clicks go to it (outside, it closes).
                    (ElementState::Pressed, Some(MouseButton::Left)) if self.guide_box_open() => self.guide_box_press(self.mouse),
                    (ElementState::Pressed, Some(MouseButton::Left)) if on_bar => {
                        self.widget_state.pressed = self.widgets.button_at(self.mouse);
                        self.update_overlay();
                    }
                    (ElementState::Released, Some(MouseButton::Left)) if self.widget_state.pressed.is_some() => {
                        let pressed = self.widget_state.pressed.take();
                        if pressed.is_some() && self.widgets.button_at(self.mouse) == pressed {
                            self.button_clicked(pressed.unwrap_or_default());
                        } else {
                            self.update_overlay();
                        }
                    }
                    (ElementState::Pressed, Some(MouseButton::Left)) => self.press(false),
                    // Over the toolbar the middle button does nothing.
                    (ElementState::Pressed, Some(MouseButton::Middle)) if on_bar => {}
                    (ElementState::Pressed, Some(MouseButton::Middle)) => self.press(true),
                    (ElementState::Released, Some(MouseButton::Left | MouseButton::Middle)) => self.release(),
                    // The right-click menu on the page.
                    (ElementState::Pressed, Some(MouseButton::Right)) if !on_bar && !self.guide_box_open() && self.canvas.held.is_none() && !self.typing.dragging => self.open_context_menu(),
                    _ => {}
                }
            }
            WindowEvent::ModifiersChanged(m) => {
                let state = m.state();
                self.canvas.shift = state.shift_key();
                self.canvas.ctrl = state.control_key();
                self.set_alt(state.alt_key());
            }
            // While something is held, scrolling and pinching are ignored
            // (a touchpad could move the page under a held object).
            WindowEvent::MouseWheel { .. } | WindowEvent::PinchGesture { .. } if self.canvas.held.is_some() || self.panel_holding() || self.right_holding() => {}
            // A message box waits: only its pages scroll.
            WindowEvent::MouseWheel { delta, .. } if self.message_open() => match delta {
                MouseScrollDelta::LineDelta(_, y) => self.message_scroll(-y as f64 * 60.0),
                MouseScrollDelta::PixelDelta(p) => self.message_scroll(-p.y / factor),
                _ => {}
            },
            WindowEvent::PinchGesture { .. } if self.message_open() => {}
            // Over the right panel: it scrolls.
            WindowEvent::MouseWheel { delta, .. } if self.on_font_list(self.mouse) => match delta {
                MouseScrollDelta::LineDelta(_, y) => self.font_list_scroll(y as f64 * 60.0),
                MouseScrollDelta::PixelDelta(p) => self.font_list_scroll(p.y / factor * 2.0),
                _ => {}
            },
            WindowEvent::MouseWheel { delta, .. } if self.on_typography(self.mouse) => match delta {
                MouseScrollDelta::LineDelta(_, y) => self.typography_scroll(y as f64 * 40.0),
                MouseScrollDelta::PixelDelta(p) => self.typography_scroll(p.y / factor),
                _ => {}
            },
            WindowEvent::MouseWheel { delta, .. } if self.on_story(self.mouse) => match delta {
                MouseScrollDelta::LineDelta(_, y) => self.story_scroll(y as f64 * WHEEL_PAN_STEP),
                MouseScrollDelta::PixelDelta(p) => self.story_scroll(p.y / factor * TOUCHPAD_PAN_SPEED),
                _ => {}
            },
            WindowEvent::PinchGesture { .. } if self.on_story(self.mouse) => {}
            WindowEvent::MouseWheel { delta, .. } if self.on_right_panel(self.mouse) => match delta {
                MouseScrollDelta::LineDelta(_, y) => self.right_scroll(Some(y as f64), None),
                MouseScrollDelta::PixelDelta(p) => self.right_scroll(None, Some(p.y / factor)),
                _ => {}
            },
            WindowEvent::PinchGesture { .. } if self.on_right_panel(self.mouse) => {}
            // Over the left panel: the page list scrolls.
            WindowEvent::MouseWheel { delta, .. } if self.on_left_panel(self.mouse) => match delta {
                MouseScrollDelta::LineDelta(_, y) => self.panel_scroll(Some(y as f64), None),
                MouseScrollDelta::PixelDelta(p) => self.panel_scroll(None, Some(p.y / factor)),
                _ => {}
            },
            WindowEvent::PinchGesture { .. } if self.on_left_panel(self.mouse) => {}
            WindowEvent::MouseWheel { delta, .. } => {
                let doc = &self.session.doc;
                let (px, py) = self.pointer;
                match (delta, self.canvas.ctrl) {
                    (MouseScrollDelta::LineDelta(_, y), true) => {
                        self.viewport.zoom_at(doc, (y as f64 * WHEEL_ZOOM_STEP).exp(), px, py)
                    }
                    (MouseScrollDelta::PixelDelta(p), true) => {
                        self.viewport.zoom_at(doc, (p.y / factor * TOUCHPAD_ZOOM_SPEED).exp(), px, py)
                    }
                    (MouseScrollDelta::LineDelta(x, y), false) => {
                        self.viewport.scroll_by(doc, x as f64 * WHEEL_PAN_STEP, y as f64 * WHEEL_PAN_STEP)
                    }
                    (MouseScrollDelta::PixelDelta(p), false) => {
                        self.viewport.scroll_by(doc, p.x / factor * TOUCHPAD_PAN_SPEED, p.y / factor * TOUCHPAD_PAN_SPEED)
                    }
                    _ => return,
                }
                self.redraw();
            }
            WindowEvent::PinchGesture { delta, .. } => {
                let (px, py) = self.pointer;
                self.viewport.zoom_at(&self.session.doc, (1.0 + delta).powf(PINCH_SPEED), px, py);
                self.redraw();
            }
            WindowEvent::KeyboardInput { event, .. } if event.state.is_pressed() => {
                let key = event.logical_key.as_ref();
                let letter = canvas::shortcut_letter(&key, event.physical_key);
                if self.message_open() {
                    self.message_key(&key, event.text.as_deref());
                    return;
                }
                // Ctrl+C / X / V in whichever text field is being typed in.
                if self.field_clipboard(letter) {
                    return;
                }
                if self.doc_rename.is_some() {
                    self.doc_rename_key(&key, event.text.as_deref());
                    return;
                }
                if self.main_menu_open() {
                    self.main_menu_key(&key, event.text.as_deref());
                    return;
                }
                // Ctrl+F: find (Ctrl+H: with the keys in Replace); the bar's
                // fields take the keys while they have them.
                if self.canvas.ctrl && !self.canvas.alt && !self.canvas.shift && matches!(letter, Some('f' | 'h')) {
                    self.open_find(letter == Some('h'));
                    return;
                }
                if self.find_focused() {
                    self.find_key(&key, letter, event.text.as_deref());
                    return;
                }
                // F10 opens the File menu; Ctrl+/ the command search.
                if key == Key::Named(winit::keyboard::NamedKey::F10) {
                    self.open_bar_menu(0);
                    return;
                }
                if self.canvas.ctrl && letter == Some('/') {
                    self.open_command_search();
                    return;
                }
                if self.menu_open() {
                    self.menu_key(&key);
                    return;
                }
                if self.guide_box_open() {
                    self.guide_box_key(&key, letter, event.text.as_deref());
                    return;
                }
                if self.font_list_open() {
                    self.font_list_key(&key, letter, event.text.as_deref());
                    return;
                }
                if self.right_typing() {
                    self.right_key(&key, letter, event.text.as_deref());
                    self.focus_follow_typing();
                    return;
                }
                if key == Key::Named(winit::keyboard::NamedKey::Escape) && self.close_picker() {
                    self.redraw();
                    return;
                }
                if key == Key::Named(winit::keyboard::NamedKey::Escape) && !self.is_editing_text() && self.close_typography() {
                    self.redraw();
                    return;
                }
                if key == Key::Named(winit::keyboard::NamedKey::Escape) && self.close_line_style() {
                    self.redraw();
                    return;
                }
                if self.renaming_layer() {
                    self.rename_key(&key, letter, event.text.as_deref());
                    return;
                }
                // Moving the keyboard focus (F6, Tab, arrows and Enter in the panels).
                if self.focus_key(&key) {
                    return;
                }
                let handled = self.key(key, letter);
                // Typing: letters arrive with the key (or through the input method).
                if !handled && self.is_editing_text() && !self.canvas.ctrl && !self.canvas.alt {
                    if let Some(text) = &event.text {
                        self.type_text(text);
                    }
                }
            }
            WindowEvent::Ime(Ime::Commit(text)) if self.find_focused() => self.find_type(&text),
            WindowEvent::Ime(Ime::Preedit(..)) if self.find_focused() => {}
            WindowEvent::Ime(Ime::Commit(text)) => {
                self.set_preedit(String::new(), None);
                self.type_text(&text);
            }
            WindowEvent::Ime(Ime::Preedit(text, cursor)) => self.set_preedit(text, cursor),
            WindowEvent::Ime(Ime::Disabled) => self.set_preedit(String::new(), None),
            WindowEvent::KeyboardInput { event, .. } if event.logical_key.as_ref() == Key::Character(" ") => {
                self.canvas.space = false;
            }
            _ => {}
        }
    }
}

/// Whether the desktop is set to dark (None: it does not say).
fn system_dark() -> Option<bool> {
    match dark_light::detect() {
        Ok(dark_light::Mode::Dark) => Some(true),
        Ok(dark_light::Mode::Light) => Some(false),
        _ => None,
    }
}

/// The document to show: the file given (through the library, like the GTK
/// app), or a new A4 page.
/// The document to start with, and (when its pages were changed in another
/// program) the opened one, to ask about once the window is there.
/// The session to start with; a file changed in another program (asked
/// about first); why the file given could not be opened.
type Start = (Session, Option<Session>, Option<String>);

fn open(path: Option<PathBuf>) -> Result<Start, Box<dyn Error>> {
    let settings = Settings::load();
    let library = settings.library;
    let unit = settings.last_unit;
    let blank = || Session::new(dialogs::blank_document(unit), library.as_deref());
    match path {
        Some(p) => {
            // A file that cannot be opened: a new document, and the reason
            // in a message once the window is there.
            if dialogs::is_picture_path(&p) {
                return Ok(match dialogs::picture_session(&p, library.as_deref()) {
                    Ok(session) => (session, None, None),
                    Err(e) => (blank(), None, Some(format!("{}: {e}", p.display()))),
                });
            }
            let opened = match session::open(&p, library.as_deref()) {
                Ok(o) => o,
                Err(e) => return Ok((blank(), None, Some(format!("{}: {e}", p.display())))),
            };
            if opened.changed_outside {
                Ok((blank(), Some(opened.session), None))
            } else {
                Ok((opened.session, None, None))
            }
        }
        None => Ok((blank(), None, None)),
    }
}

fn main() -> Result<std::process::ExitCode, Box<dyn Error>> {
    // The command-line tools, or the window with a file.
    let args: Vec<String> = std::env::args().skip(1).collect();
    let file = match cli::run(&args) {
        cli::Wanted::Done(code) => return Ok(code),
        cli::Wanted::Window(file) => file,
    };
    // The interface uses the desktop's own font and size (owner, 28 Nov 2026).
    if let Some(font) = editor::ui_font::system_ui_font() {
        if std::env::var_os("DESIGNAPP_FPS").is_some() {
            eprintln!("Interface font: {} {:.2} px ({} file(s))", font.family, font.size_px, font.files.len());
        }
        render::ui::set_interface_font(&font.family, font.files);
        ui::set_text_size(font.size_px);
    }
    let (session, startup_opened, startup_problem) = open(file.map(PathBuf::from))?;
    let app = App {
        session,
        viewport: Viewport::default(),
        renderer: Renderer::new(),
        overlay: Overlay::default(),
        window: None,
        rotate_cursors: Vec::new(),
        screen: None,
        monitor: Default::default(),
        pointer: (0.0, 0.0),
        mouse: (0.0, 0.0),
        widgets: ui::Widgets::default(),
        widget_state: ui::WidgetState::default(),
        theme: ui::Theme::light(),
        theme_change: Default::default(),
        tip_shown: false,
        settings: Settings::load(),
        canvas: canvas::CanvasState::default(),
        typing: text::Typing::default(),
        guides: guides::GuideState::default(),
        pages: pages_panel::PagesPanel::default(),
        right: right_panel::RightPanel::default(),
        fonts: text_panel::Fonts::default(),
        fonts_found: Default::default(),
        pictures_ready: Default::default(),
        meter: FrameMeter::default(),
        resized_at: None,
        main_menu: None,
        menu_title_open: None,
        context: None,
        title_press: None,
        edge_cursor: false,
        doc_rename: None,
        find: Default::default(),
        story: Default::default(),
        history: Default::default(),
        title_name_rect: Default::default(),
        title_name_hovered: false,
        quit_requested: false,
        quit_ready: false,
        dialogs: dialogs::Dialogs::starting_with(startup_opened, startup_problem),
        access: Default::default(),
        focus: Default::default(),
        drop: Default::default(),
        memory: editor::memory::MemoryMode::Balanced,
        display: None,
    };
    let event_loop = EventLoop::new()?;
    // Testing only: the clipboard on another Wayland display than the window
    // (the window on a test X display, the clipboard on its Wayland socket).
    // Set before any thread starts.
    if let Some(socket) = std::env::var_os("DESIGNAPP_CLIPBOARD_SOCKET") {
        // SAFETY: no other thread exists yet.
        unsafe { std::env::set_var("WAYLAND_DISPLAY", socket) };
    }
    event_loop.run_app(app)?;
    Ok(std::process::ExitCode::SUCCESS)
}

/// The pointer for resizing the window in a direction.
fn resize_cursor(dir: winit::window::ResizeDirection) -> winit::cursor::CursorIcon {
    use winit::cursor::CursorIcon;
    use winit::window::ResizeDirection as D;
    match dir {
        D::North | D::South => CursorIcon::NsResize,
        D::East | D::West => CursorIcon::EwResize,
        D::NorthEast | D::SouthWest => CursorIcon::NeswResize,
        D::NorthWest | D::SouthEast => CursorIcon::NwseResize,
    }
}

impl App {
    /// Which window edge (or corner) a point is on, for resizing (none when
    /// the window is maximized). Corners are a little bigger.
    pub fn resize_edge(&self, p: (f64, f64)) -> Option<winit::window::ResizeDirection> {
        use winit::window::ResizeDirection as D;
        const EDGE: f64 = 5.0;
        const CORNER: f64 = 14.0;
        if self.window().is_none_or(|w| w.is_maximized()) {
            return None;
        }
        let (w, h) = self.window_size();
        let (left, right, top, bottom) = (p.0 < EDGE, p.0 > w - EDGE, p.1 < EDGE, p.1 > h - EDGE);
        let (near_l, near_r, near_t, near_b) = (p.0 < CORNER, p.0 > w - CORNER, p.1 < CORNER, p.1 > h - CORNER);
        Some(match () {
            _ if (top && near_l) || (left && near_t) => D::NorthWest,
            _ if (top && near_r) || (right && near_t) => D::NorthEast,
            _ if (bottom && near_l) || (left && near_b) => D::SouthWest,
            _ if (bottom && near_r) || (right && near_b) => D::SouthEast,
            _ if top => D::North,
            _ if bottom => D::South,
            _ if left => D::West,
            _ if right => D::East,
            _ => return None,
        })
    }
}
