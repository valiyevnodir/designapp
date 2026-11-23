//! The new DesignApp window (Step 13): pure Rust, winit for the window and
//! input, softbuffer to show the renderer's pixels. It grows step by step
//! (13a-1: the canvas, opening a file, zoom and scrolling) until it replaces
//! the GTK app. Run: `cargo run -p shell -- [file.pdf]`. The picture goes to
//! the screen through the graphics card when the computer has a real one,
//! otherwise through shared memory (`DESIGNAPP_CPU=1` forces that).

mod canvas;
mod gpu;
mod text;

use document::model::Document;
use document::units::Length;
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
    /// How the picture gets into the window.
    screen: Option<Screen>,
    /// Where the mouse is, in window pixels.
    pointer: (f64, f64),
    settings: Settings,
    /// Tools, the mouse and keys on the canvas, saving timers.
    canvas: canvas::CanvasState,
    /// Typing in a text frame.
    typing: text::Typing,
    meter: FrameMeter,
    /// When the window last changed size and no picture of the new size has
    /// been shown yet (to measure how long that takes).
    resized_at: Option<std::time::Instant>,
}

/// Prints frames per second to the terminal once a second while drawing,
/// with the slowest frame's parts (render, convert, show) in milliseconds,
/// and how soon a new window size is shown. Only when the environment
/// variable DESIGNAPP_FPS is set: `DESIGNAPP_FPS=1 cargo run -p shell`.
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
        let factor = window.scale_factor();
        self.resized_at.get_or_insert_with(std::time::Instant::now);
        self.viewport.width = size.width as f64 / factor;
        self.viewport.height = size.height as f64 / factor;
        self.redraw();
    }

    fn draw(&mut self) {
        // Things that move by themselves: edge scrolling, sliding items.
        self.edge_scroll_step();
        if self.animating() {
            self.overlay.slides = self.canvas_slides();
        }
        // Half-typed letters are shown in a copy of the document.
        let shown = self.preedit_document();
        let (Some(window), Some(screen)) = (self.window.as_ref(), self.screen.as_mut()) else { return };
        let size = window.surface_size();
        let factor = window.scale_factor();
        let doc = shown.as_ref().unwrap_or(&self.session.doc);
        let (Some(view), false) = (self.viewport.canvas_view(doc), doc.pages.is_empty()) else { return };
        let (w, h) = (size.width as usize, size.height as usize);
        let round_up = |v: u32| (v.div_ceil(SIZE_STEP) * SIZE_STEP).min(u16::MAX as u32) as u16;
        let (pw, ph) = (round_up(size.width), round_up(size.height));
        let page = self.viewport.page.min(doc.pages.len() - 1);
        let t0 = std::time::Instant::now();
        let pixels = self.renderer.render_document(doc, page, &self.overlay, view, factor, pw, ph);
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
        if let Some(at) = self.resized_at.take().filter(|_| measuring()) {
            eprintln!("new size {}x{}: shown {:.1} ms after the size changed", size.width, size.height, ms(at, t3));
        }
    }

}

impl ApplicationHandler for App {
    fn can_create_surfaces(&mut self, event_loop: &dyn ActiveEventLoop) {
        let attributes = WindowAttributes::default()
            .with_title("DesignApp (new window)")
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
        let display = event_loop.owned_display_handle();
        // The graphics card when there is a real one, otherwise shared memory
        // (DESIGNAPP_CPU=1 forces shared memory).
        let gpu = if std::env::var_os("DESIGNAPP_CPU").is_some() {
            Err("shared memory chosen (DESIGNAPP_CPU)".to_string())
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
        match screen {
            Ok(s) => self.screen = Some(s),
            Err(e) => {
                eprintln!("Could not draw into the window: {e}");
                event_loop.exit();
                return;
            }
        }
        self.window = Some(window);
        self.apply_aid_settings();
        self.update_overlay();
        self.resized();
    }

    fn about_to_wait(&mut self, event_loop: &dyn ActiveEventLoop) {
        let next = self.run_timers();
        if self.animating() {
            self.redraw();
        }
        event_loop.set_control_flow(match next {
            Some(t) => ControlFlow::WaitUntil(t),
            None => ControlFlow::Wait,
        });
    }

    fn window_event(&mut self, event_loop: &dyn ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let factor = self.scale_factor();
        match event {
            WindowEvent::CloseRequested => {
                // Closing saves first (a failed save is reported in the terminal).
                if self.session.has_unsaved_changes() {
                    self.save_now();
                }
                event_loop.exit();
            }
            WindowEvent::SurfaceResized(_) | WindowEvent::ScaleFactorChanged { .. } => self.resized(),
            WindowEvent::RedrawRequested => self.draw(),
            WindowEvent::PointerMoved { position, .. } => {
                self.pointer = (position.x / factor, position.y / factor);
                self.moved();
            }
            WindowEvent::PointerLeft { .. } => self.unhover(),
            WindowEvent::PointerButton { state, button, position, .. } => {
                self.pointer = (position.x / factor, position.y / factor);
                match (state, button.mouse_button()) {
                    (ElementState::Pressed, Some(MouseButton::Left)) => self.press(false),
                    (ElementState::Pressed, Some(MouseButton::Middle)) => self.press(true),
                    (ElementState::Released, Some(MouseButton::Left | MouseButton::Middle)) => self.release(),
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
            WindowEvent::MouseWheel { .. } | WindowEvent::PinchGesture { .. } if self.canvas.held.is_some() => {}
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
                let handled = self.key(key, letter);
                // Typing: letters arrive with the key (or through the input method).
                if !handled && self.is_editing_text() && !self.canvas.ctrl && !self.canvas.alt {
                    if let Some(text) = &event.text {
                        self.type_text(text);
                    }
                }
            }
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

/// The document to show: the file given (through the library, like the GTK
/// app), or a new A4 page.
fn open(path: Option<PathBuf>) -> Result<Session, Box<dyn Error>> {
    let library = Settings::load().library;
    match path {
        Some(p) => Ok(session::open(&p, library.as_deref())?.session),
        None => {
            let mut doc = Document::new();
            doc.add_page(Length::from_mm(210.0), Length::from_mm(297.0));
            Ok(Session::new(doc, library.as_deref()))
        }
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let session = open(std::env::args_os().nth(1).map(PathBuf::from))?;
    let app = App {
        session,
        viewport: Viewport::default(),
        renderer: Renderer::new(),
        overlay: Overlay::default(),
        window: None,
        screen: None,
        pointer: (0.0, 0.0),
        settings: Settings::load(),
        canvas: canvas::CanvasState::default(),
        typing: text::Typing::default(),
        meter: FrameMeter::default(),
        resized_at: None,
    };
    EventLoop::new()?.run_app(app)?;
    Ok(())
}
