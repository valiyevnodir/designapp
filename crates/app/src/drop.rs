//! Drag-and-drop INTO the window (Step 15c), through winit's data transfers
//! (Wayland: text/uri-list for files, image/* for pictures).
//!
//! - Picture files dropped on the page: placed with their middle under the
//!   mouse; several side by side in a row. Dropped onto a rectangle, ellipse
//!   or frame (one picture), they fill it, keeping its settings; Ctrl held =
//!   always a new picture. While dragging, the shape that would be filled
//!   shows its blue hover box.
//! - Our PDFs open in a new window each.
//! - Dropped outside the page area (panels, toolbar): the middle of the view.

use winit::data_transfer::{DataTransferId, TypeHint, TypedData};
use winit::event_loop::{ActiveEventLoop, AsyncRequestSerial, DndAction};

use crate::bars::TOOLBAR_H;
use crate::images::Arrival;
use crate::App;

#[derive(Default)]
pub struct DropState {
    /// The drag over the window now, if it brings something we take.
    over: Option<DataTransferId>,
    /// A drop whose data is on its way: the request, files (or a picture),
    /// and where it goes.
    fetching: Option<(AsyncRequestSerial, bool, Arrival)>,
}

fn image_hint() -> TypeHint {
    TypeHint::Image { extension_hint: None }
}

impl App {
    pub fn drag_entered(&mut self, event_loop: &dyn ActiveEventLoop, id: DataTransferId, position: Option<(f64, f64)>) {
        let takes = event_loop.data_transfer(id).is_ok_and(|t| t.has_type(&TypeHint::UriList) || t.has_type(&image_hint()));
        if !takes {
            self.drop.over = None;
            return;
        }
        let _ = event_loop.set_valid_dnd_actions(id, &[DndAction::Copy]);
        self.drop.over = Some(id);
        if let Some((x, y)) = position {
            self.drag_moved(x, y);
        }
    }

    /// The drag moved (window pixels): the shape it would fill shows.
    pub fn drag_moved(&mut self, x: f64, y: f64) {
        if self.drop.over.is_none() {
            return;
        }
        self.set_mouse(x, y);
        let target = self.drop_place().fill;
        if self.canvas.hovered != target {
            self.canvas.hovered = target;
            self.update_overlay();
        }
    }

    pub fn drag_left(&mut self) {
        if self.drop.over.take().is_some() {
            self.canvas.hovered = None;
            self.update_overlay();
        }
    }

    /// Dropped: ask for the files (or the picture); they arrive in
    /// `transfer_received`.
    pub fn dropped(&mut self, event_loop: &dyn ActiveEventLoop, id: DataTransferId) {
        if self.drop.over.take() != Some(id) {
            return;
        }
        self.canvas.hovered = None;
        let arrival = self.drop_place();
        let files = event_loop.data_transfer(id).is_ok_and(|t| t.has_type(&TypeHint::UriList));
        let request = if files { event_loop.fetch_data_transfer(id, &TypeHint::UriList) } else { event_loop.fetch_data_transfer(id, &image_hint()) };
        match request {
            Ok(serial) => self.drop.fetching = Some((serial, files, arrival)),
            Err(e) => eprintln!("Could not take the dropped data: {e}"),
        }
        self.update_overlay();
    }

    pub fn transfer_received(&mut self, serial: AsyncRequestSerial, value: &dyn TypedData) {
        if self.drop.fetching.as_ref().is_none_or(|(s, _, _)| *s != serial) {
            return;
        }
        let Some((_, files, arrival)) = self.drop.fetching.take() else { return };
        if files {
            match value.try_as_uris() {
                Ok(uris) => {
                    let paths = uris.iter().filter_map(|u| editor::images::file_uri_path(u)).collect();
                    self.receive_files(paths, arrival);
                }
                Err(e) => eprintln!("Could not read the dropped files: {e}"),
            }
        } else {
            match value.try_as_bytes().map_err(|e| e.to_string()).and_then(|b| document::image::import(&b)) {
                Ok(imported) => self.receive_pictures(vec![(imported, None)], arrival),
                Err(e) => self.tell(&ui::tr!("ask-could-not-place"), &e),
            }
        }
        self.update_overlay();
    }

    /// Where something dropped at the mouse goes: the page and point under
    /// it (None outside the page area), and the shape a single picture would
    /// fill (not with Ctrl).
    fn drop_place(&self) -> Arrival {
        let nowhere = Arrival { at: None, fill: None };
        let (mx, my) = self.mouse;
        let (w, h) = self.window_size();
        if my < TOOLBAR_H || my >= h || mx < self.left_width() || mx >= w - self.right_width() - self.story_width() {
            return nowhere;
        }
        let doc = &self.session.doc;
        let Some(view) = self.viewport.canvas_view(doc) else { return nowhere };
        let (cx, cy) = view.to_page(self.pointer.0, self.pointer.1);
        let Some(page) = document::pages::nearest_page(doc, cx, cy) else { return nowhere };
        let Some((x, y)) = self.page_point(self.pointer.0, self.pointer.1) else { return nowhere };
        let (dx, dy) = document::pages::offset_between(doc, page, self.viewport.page);
        let (x, y) = (x - dx.to_pt(), y - dy.to_pt());
        let fill = if self.canvas.ctrl { None } else { editor::images::picture_target(&doc.pages[page].objects, x, y, self.tolerance()) };
        Arrival { at: Some((page, (x, y))), fill }
    }
}
