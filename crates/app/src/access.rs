//! Accessibility (Step 13f-2): the window described for screen readers
//! through AccessKit's Linux part (AT-SPI), used directly because AccessKit's
//! winit helper needs winit 0.30. The description is built from what is on
//! the screen: the menu bar, the toolbar and its numbers, the page list and
//! layers, the objects on the current page (text frames with their text),
//! the right panel's controls (also the Typography window), and open menus
//! and message boxes. A screen reader's "press" runs the same code as a
//! click; a typed value goes into the field like Enter.
//!
//! The adapter calls us from its own thread: requests are handed over through
//! a shared list and the window's wake-up (`proxy_wake_up`).

use crate::App;
use accesskit::{Action, ActionData, ActionRequest, Node, NodeId, Rect, Role, Toggled, TreeId, TreeInfo, TreeUpdate};
use document::model::{Id, Object, ObjectKind};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use ui::{tr, Control};

// Node ids: fixed parts, then ranges per kind.
const ROOT: u64 = 1;
const MENU_BAR: u64 = 2;
const TOOLBAR: u64 = 3;
const PAGES: u64 = 4;
const CANVAS: u64 = 5;
const PANEL: u64 = 6;
const POPUP: u64 = 7;
const STORY: u64 = 8;
const BUTTONS: u64 = 1_000_000;
const LABELS: u64 = 1_500_000;
const CONTROLS: u64 = 2_000_000;
const OPTIONS: u64 = 2_500_000;
const ITEMS: u64 = 9_000_000_000;
const PAGE_ITEMS: u64 = 3_000_000;
const LAYERS: u64 = 3_500_000;
const MENU_ROWS: u64 = 4_000_000;
const DIALOG_BUTTONS: u64 = 5_000_000;
const OBJECTS: u64 = 1 << 40;

/// What a node does when a screen reader presses it.
#[derive(Clone, Debug)]
enum Act {
    Button(u32),
    MenuTitle(usize),
    /// A right panel control: a click at this point.
    Panel((f64, f64)),
    Field(u32),
    Page(usize),
    /// An item of the canvas (`crate::items`).
    Item(usize),
    /// A loose object on the canvas.
    Loose(Id),
    Layer(usize, Id),
    Object(Id),
    MenuRow((f64, f64)),
    PageMenu((f64, f64)),
    Message(usize),
    MessagePage([f64; 4]),
    /// The story editor's text.
    Story,
}

#[derive(Default)]
pub struct Access {
    #[cfg(all(unix, not(target_os = "macos"), not(target_os = "android"), not(target_os = "ios")))]
    adapter: Option<accesskit_unix::Adapter>,
    /// The adapter asked for the first description.
    wanted: Arc<AtomicBool>,
    /// Presses and typed values from the screen reader, waiting for the window.
    requests: Arc<Mutex<Vec<ActionRequest>>>,
    acts: HashMap<NodeId, Act>,
}

struct Activation {
    wanted: Arc<AtomicBool>,
    proxy: winit::event_loop::EventLoopProxy,
}

impl accesskit::ActivationHandler for Activation {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        // Built on the window's thread at the next wake-up.
        self.wanted.store(true, Ordering::SeqCst);
        self.proxy.wake_up();
        None
    }
}

struct Actions {
    requests: Arc<Mutex<Vec<ActionRequest>>>,
    proxy: winit::event_loop::EventLoopProxy,
}

impl accesskit::ActionHandler for Actions {
    fn do_action(&mut self, request: ActionRequest) {
        self.requests.lock().unwrap_or_else(|e| e.into_inner()).push(request);
        self.proxy.wake_up();
    }
}

struct Deactivation;

impl accesskit::DeactivationHandler for Deactivation {
    fn deactivate_accessibility(&mut self) {}
}

/// A window rectangle in the adapter's units (real pixels).
fn rect(r: [f64; 4], f: f64) -> Rect {
    Rect { x0: r[0] * f, y0: r[1] * f, x1: r[2] * f, y1: r[3] * f }
}

fn center(r: [f64; 4]) -> (f64, f64) {
    ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0)
}

/// A node with a role, a name and a place.
fn node(role: Role, label: &str, r: [f64; 4], f: f64) -> Node {
    let mut n = Node::new(role);
    if !matches!(role, Role::Label | Role::Heading | Role::Window | Role::Group | Role::MenuBar | Role::Toolbar | Role::List | Role::Canvas | Role::Menu | Role::Dialog) {
        n.add_action(Action::Focus);
    }
    if !label.is_empty() {
        n.set_label(label);
        // Plain text is read from its value.
        if role == Role::Label {
            n.set_value(label);
        }
    }
    n.set_bounds(rect(r, f));
    n
}

/// What a screen reader says for an object: its name, and a text frame's text.
fn object_label(doc: &document::model::Document, o: &Object) -> String {
    let name = editor::layers::shown_name(o);
    match &o.kind {
        // A text frame without its own name is called by its text: say the text once.
        ObjectKind::Text(t) => {
            // (A linked frame: the part it shows.)
            let linked = t.flow.placed().is_some_and(|p| p.linked);
            let shown = linked.then(|| document::flow::shown_story(doc, o.id)).flatten();
            // (Only its start is read out: never go through all of a long text.)
            let start: String = shown.as_ref().unwrap_or(&t.story).text.chars().take(400).collect();
            let text = start.replace(['\n', '\u{2028}'], " ").replace([document::text::PAGE_NUMBER, document::text::PAGE_COUNT], "#");
            if o.name.is_some() { format!("{name}: {text}") } else { text }
        }
        _ => name,
    }
}

impl App {
    /// Start the adapter once the window exists.
    pub fn start_access(&mut self, proxy: winit::event_loop::EventLoopProxy) {
        #[cfg(all(unix, not(target_os = "macos"), not(target_os = "android"), not(target_os = "ios")))]
        {
            let activation = Activation { wanted: self.access.wanted.clone(), proxy: proxy.clone() };
            let actions = Actions { requests: self.access.requests.clone(), proxy };
            self.access.adapter = Some(accesskit_unix::Adapter::new(activation, actions, Deactivation));
        }
        #[cfg(not(all(unix, not(target_os = "macos"), not(target_os = "android"), not(target_os = "ios"))))]
        let _ = proxy;
    }

    /// The window gained or lost the keyboard.
    pub fn access_focus(&mut self, focused: bool) {
        #[cfg(all(unix, not(target_os = "macos"), not(target_os = "android"), not(target_os = "ios")))]
        if let Some(a) = self.access.adapter.as_mut() {
            a.update_window_focus_state(focused);
        }
        #[cfg(not(all(unix, not(target_os = "macos"), not(target_os = "android"), not(target_os = "ios"))))]
        let _ = focused;
    }

    /// After every picture (and when first asked): the description again,
    /// only while a screen reader listens.
    pub fn access_update(&mut self) {
        #[cfg(all(unix, not(target_os = "macos"), not(target_os = "android"), not(target_os = "ios")))]
        {
            let Some(mut adapter) = self.access.adapter.take() else { return };
            self.access.wanted.store(false, Ordering::SeqCst);
            let mut acts = None;
            adapter.update_if_active(|| {
                let (tree, a) = self.access_tree();
                acts = Some(a);
                tree
            });
            if let Some(a) = acts {
                self.access.acts = a;
            }
            self.access.adapter = Some(adapter);
        }
    }

    /// The window was woken: the first description, or presses to run.
    pub fn access_wake(&mut self) {
        if self.access.wanted.load(Ordering::SeqCst) {
            self.access_update();
        }
        let requests: Vec<ActionRequest> = std::mem::take(&mut *self.access.requests.lock().unwrap_or_else(|e| e.into_inner()));
        for r in requests {
            self.access_action(r);
        }
    }

    fn access_action(&mut self, r: ActionRequest) {
        let Some(act) = self.access.acts.get(&r.target_node).cloned() else { return };
        match (r.action, act) {
            (Action::SetValue, Act::Field(id)) => {
                if let Some(ActionData::Value(text)) = r.data {
                    self.right_events(vec![ui::PanelEvent::Commit(id, text.to_string())]);
                }
            }
            (Action::Click | Action::Focus, act) => match act {
                Act::Button(id) => self.button_clicked(id),
                Act::MenuTitle(i) => self.open_bar_menu(i),
                Act::Panel(p) if matches!(r.action, Action::Click) => {
                    self.right_press(p);
                    self.right_release();
                }
                Act::Field(_) if matches!(r.action, Action::Click) => {
                    let p = p_of_field(self, &r.target_node).unwrap_or((0.0, 0.0));
                    self.right_press(p);
                    self.right_release();
                }
                Act::Item(i) => self.open_item(i),
                Act::Loose(id) => self.select_loose(id, false),
                Act::Page(i) => self.access_go_to_page(i),
                Act::Layer(page, id) => self.access_select_layer(page, id),
                Act::Object(id) => {
                    self.canvas.tool.clear();
                    self.canvas.tool.selection.ids = vec![id];
                    self.update_overlay();
                }
                Act::MenuRow(p) => {
                    self.main_menu_hover(p);
                    self.main_menu_release(p);
                }
                Act::PageMenu(p) => {
                    self.menu_hover(p);
                    self.menu_release(p);
                }
                Act::Story => self.story_take_keys(),
                Act::MessagePage(r) => self.message_press(center(r)),
                Act::Message(i) => {
                    if let Some(b) = self.dialogs.message.as_ref().and_then(|m| m.button_rects().get(i).copied()) {
                        self.message_press(center(b));
                    }
                }
                _ => {}
            },
            _ => {}
        }
        self.redraw();
    }

    /// The whole description, and what each node does.
    fn access_tree(&self) -> (TreeUpdate, HashMap<NodeId, Act>) {
        let f = self.window().map_or(1.0, |w| w.scale_factor());
        let (w, h) = self.window_size();
        let mut nodes: Vec<(NodeId, Node)> = Vec::new();
        let mut acts: HashMap<NodeId, Act> = HashMap::new();
        let mut root_children = Vec::new();
        let id = |n: u64| NodeId(n);

        // The menu bar (the title row's menus) and the toolbar (its buttons and numbers).
        let mut bar = Vec::new();
        let mut tools = Vec::new();
        for b in &self.widgets.buttons {
            let mut label = if b.tip.is_empty() { b.label.clone().unwrap_or_default() } else { b.tip.clone() };
            if let Some(place) = crate::bars::reference_place(b.id) {
                label = format!("{label}: {}", ui::i18n::tr(place));
            }
            let nid = id(BUTTONS + b.id as u64);
            let is_title = (crate::bars::MENU_TITLE..crate::bars::MENU_TITLE + 10).contains(&b.id);
            let mut n = node(if is_title { Role::MenuItem } else { Role::Button }, &label, b.rect, f);
            n.add_action(Action::Click);
            if b.active {
                n.set_toggled(Toggled::True);
            }
            if is_title {
                acts.insert(nid, Act::MenuTitle((b.id - crate::bars::MENU_TITLE) as usize));
                bar.push(nid);
            } else {
                acts.insert(nid, Act::Button(b.id));
                tools.push(nid);
            }
            nodes.push((nid, n));
        }
        for (i, l) in self.widgets.labels.iter().enumerate() {
            if l.y > crate::bars::TOOLBAR_H {
                continue;
            }
            let nid = id(LABELS + i as u64);
            nodes.push((nid, node(Role::Label, &l.text, [l.x, l.y, l.x + ui::label_width(&l.text), l.y + 16.0], f)));
            tools.push(nid);
        }
        let mut menu_bar = node(Role::MenuBar, "", [0.0, 0.0, w, crate::bars::TITLE_H], f);
        menu_bar.set_children(bar);
        nodes.push((id(MENU_BAR), menu_bar));
        let mut toolbar = node(Role::Toolbar, "", [0.0, crate::bars::TITLE_H, w, crate::bars::TOOLBAR_H], f);
        toolbar.set_children(tools);
        nodes.push((id(TOOLBAR), toolbar));
        root_children.extend([id(MENU_BAR), id(TOOLBAR)]);

        // The page list and the open layers.
        if self.left_width() > 0.0 {
            let mut items = Vec::new();
            // The canvas's items; the active one's pages follow.
            for (index, rect) in self.access_items() {
                let nid = id(ITEMS + index as u64);
                let mut n = node(Role::ListItem, &self.item_name(index), rect, f);
                n.add_action(Action::Click);
                n.set_selected(index == self.session.doc.place);
                acts.insert(nid, Act::Item(index));
                nodes.push((nid, n));
                items.push(nid);
            }
            for (k, (object, name, rect)) in self.access_loose().into_iter().enumerate() {
                let nid = id(ITEMS + 1_000_000 + k as u64);
                let mut n = node(Role::ListItem, &name, rect, f);
                n.add_action(Action::Click);
                n.set_selected(self.canvas.tool.selection.ids.contains(&object));
                acts.insert(nid, Act::Loose(object));
                nodes.push((nid, n));
                items.push(nid);
            }
            for p in self.access_pages() {
                let nid = id(PAGE_ITEMS + p.index as u64);
                let mut n = node(Role::ListItem, &tr!("access-page", page = p.index + 1), p.picture, f);
                n.add_action(Action::Click);
                if p.index == self.viewport.page {
                    n.set_selected(true);
                }
                acts.insert(nid, Act::Page(p.index));
                let mut layer_ids = Vec::new();
                for (k, (row, r)) in p.layers.iter().enumerate() {
                    let lid = id(LAYERS + (p.index as u64) * 10_000 + k as u64);
                    let mut l = node(Role::TreeItem, &row.name, *r, f);
                    l.add_action(Action::Click);
                    l.set_selected(row.selected);
                    if row.has_children {
                        l.set_expanded(row.open);
                    }
                    acts.insert(lid, Act::Layer(p.index, row.id));
                    nodes.push((lid, l));
                    layer_ids.push(lid);
                }
                n.set_children(layer_ids);
                nodes.push((nid, n));
                items.push(nid);
            }
            let mut list = node(Role::List, &tr!("pages-title"), [0.0, crate::bars::TOOLBAR_H, self.left_width(), h], f);
            list.set_children(items);
            nodes.push((id(PAGES), list));
            root_children.push(id(PAGES));
        }

        // The current page's objects, where they are on the screen.
        let (ox, oy) = self.canvas_origin();
        let doc = &self.session.doc;
        let view = self.viewport.view(doc);
        let mut canvas = node(Role::Canvas, &tr!("access-page", page = self.viewport.page + 1), [ox, oy, ox + self.viewport.width, oy + self.viewport.height], f);
        let selected = &self.canvas.tool.selection.ids;
        #[allow(clippy::too_many_arguments)]
        fn add_objects(
            doc: &document::model::Document,
            objects: &[Object],
            view: Option<render::View>,
            origin: (f64, f64),
            f: f64,
            selected: &[Id],
            nodes: &mut Vec<(NodeId, Node)>,
            acts: &mut HashMap<NodeId, Act>,
        ) -> Vec<NodeId> {
            let mut out = Vec::new();
            // The front-most first, like the layers.
            for o in objects.iter().rev() {
                let nid = NodeId(OBJECTS + o.id.get());
                let r = match (editor::hit::bounds(o), view) {
                    (Some(b), Some(v)) => {
                        let (x0, y0) = v.to_window(b.left, b.top);
                        let (x1, y1) = v.to_window(b.right, b.bottom);
                        [x0 + origin.0, y0 + origin.1, x1 + origin.0, y1 + origin.1]
                    }
                    _ => [0.0; 4],
                };
                let role = match &o.kind {
                    ObjectKind::Text(_) => Role::Paragraph,
                    ObjectKind::Group(_) | ObjectKind::Frame(_) => Role::Group,
                    _ => Role::Image,
                };
                let mut n = node(role, &object_label(doc, o), r, f);
                n.add_action(Action::Click);
                n.set_selected(selected.contains(&o.id));
                let kids = add_objects(doc, o.children(), view, origin, f, selected, nodes, acts);
                n.set_children(kids);
                acts.insert(nid, Act::Object(o.id));
                nodes.push((nid, n));
                out.push(nid);
            }
            out
        }
        let objects = doc.pages.get(self.viewport.page).map_or(&[][..], |p| &p.objects);
        let kids = add_objects(doc, objects, view, (ox, oy), f, selected, &mut nodes, &mut acts);
        canvas.set_children(kids);
        nodes.push((id(CANVAS), canvas));
        root_children.push(id(CANVAS));

        // The story editor's text (at most the first 4000 letters are read).
        if let Some(r) = self.story_rect() {
            let mut n = node(Role::MultilineTextInput, &tr!("story-text"), r, f);
            let text = self.one_story().and_then(|s| document::flow::text_frame(doc, s)).map(|t| t.story.text.chars().take(4000).collect::<String>());
            n.set_value(text.unwrap_or_default());
            n.add_action(Action::Click);
            acts.insert(id(STORY), Act::Story);
            nodes.push((id(STORY), n));
            root_children.push(id(STORY));
        }

        // The right panel's controls (with the Typography window).
        if self.right_width() > 0.0 {
            let mut kids = Vec::new();
            let mut last_note = String::new();
            for (k, c) in self.right_controls().controls.iter().enumerate() {
                let cid = id(CONTROLS + k as u64);
                let r = c.rect();
                let n = match c {
                    Control::Heading { text, .. } => node(Role::Heading, text, r, f),
                    Control::Note { text, .. } => {
                        last_note = text.clone();
                        node(Role::Label, text, r, f)
                    }
                    Control::Field { id: fid, text, label, .. } => {
                        let name = label.as_ref().map_or(last_note.clone(), |l| l.0.clone());
                        let mut n = node(Role::TextInput, &name, r, f);
                        n.set_value(text.as_str());
                        // Read after the name ("W, 80"): fields have no text
                        // interface without a letter-by-letter description.
                        n.set_description(text.as_str());
                        n.add_action(Action::SetValue);
                        n.add_action(Action::Click);
                        acts.insert(cid, Act::Field(*fid));
                        n
                    }
                    Control::Toggle { label, on, .. } => {
                        // A colour square and hex field after a switch are named after it.
                        last_note = label.clone();
                        let mut n = node(Role::Switch, label, r, f);
                        n.set_toggled(if *on { Toggled::True } else { Toggled::False });
                        n.add_action(Action::Click);
                        acts.insert(cid, Act::Panel(center(r)));
                        n
                    }
                    Control::Choice { options, selected, .. } => {
                        let mut g = node(Role::RadioGroup, &last_note, r, f);
                        let segments = ui::choice_segments(r, options);
                        let mut opts = Vec::new();
                        for (i, (o, orect)) in options.iter().zip(segments).enumerate() {
                            let name = o.text.clone().filter(|t| !t.is_empty()).or_else(|| (!o.tip.is_empty()).then(|| o.tip.clone())).unwrap_or_else(|| tr!("access-option", number = i + 1));
                            let oid = id(OPTIONS + (k as u64) * 32 + i as u64);
                            let mut on = node(Role::RadioButton, &name, orect, f);
                            on.set_selected(*selected == Some(i));
                            on.add_action(Action::Click);
                            acts.insert(oid, Act::Panel(center(orect)));
                            nodes.push((oid, on));
                            opts.push(oid);
                        }
                        g.set_children(opts);
                        g
                    }
                    Control::Swatch { color, .. } => {
                        let hex = color.map_or(tr!("mixed"), ui::hex_text);
                        let mut n = node(Role::Button, &tr!("access-color", value = hex), r, f);
                        n.add_action(Action::Click);
                        acts.insert(cid, Act::Panel(center(r)));
                        n
                    }
                    Control::IconButton { tip, active, .. } => {
                        let mut n = node(Role::Button, tip, r, f);
                        if *active {
                            n.set_toggled(Toggled::True);
                        }
                        n.add_action(Action::Click);
                        acts.insert(cid, Act::Panel(center(r)));
                        n
                    }
                    Control::Section { text, open, .. } => {
                        let mut n = node(Role::Button, text, r, f);
                        n.set_expanded(*open);
                        n.add_action(Action::Click);
                        acts.insert(cid, Act::Panel(center(r)));
                        n
                    }
                    Control::Row { text, note, spoken, current, .. } => {
                        let mut n = node(Role::Button, &if spoken.is_empty() { format!("{text}, {note}") } else { format!("{text}, {note}, {spoken}") }, r, f);
                        n.set_selected(*current);
                        n.add_action(Action::Click);
                        acts.insert(cid, Act::Panel(center(r)));
                        n
                    }
                    Control::Button { text, .. } => {
                        let mut n = node(Role::Button, text, r, f);
                        n.add_action(Action::Click);
                        acts.insert(cid, Act::Panel(center(r)));
                        n
                    }
                    Control::Slider { min, max, value, .. } => {
                        let mut n = node(Role::Slider, &last_note, r, f);
                        n.set_min_numeric_value(*min);
                        n.set_max_numeric_value(*max);
                        if let Some(v) = value {
                            n.set_numeric_value(*v);
                        }
                        n
                    }
                };
                if !matches!(c, Control::Note { .. } | Control::Toggle { .. } | Control::Swatch { .. }) {
                    last_note.clear();
                }
                nodes.push((cid, n));
                kids.push(cid);
            }
            let mut panel = node(Role::Group, &tr!("access-properties"), [w - self.right_width(), crate::bars::TOOLBAR_H, w, h], f);
            panel.set_children(kids);
            nodes.push((id(PANEL), panel));
            root_children.push(id(PANEL));
        }

        // An open menu or message box.
        if let Some(m) = &self.dialogs.message {
            let mut d = node(Role::Dialog, &m.title, m.rect(), f);
            d.set_description(m.text.as_str());
            let mut kids = Vec::new();
            for (i, (b, label)) in m.button_rects().iter().zip(&m.buttons).enumerate() {
                let bid = id(DIALOG_BUTTONS + i as u64);
                let mut n = node(Role::Button, label, *b, f);
                n.add_action(Action::Click);
                acts.insert(bid, Act::Message(i));
                nodes.push((bid, n));
                kids.push(bid);
            }
            // Pages to choose from (only those shown can be pressed).
            for (i, r) in m.page_rects() {
                let pid = id(DIALOG_BUTTONS + 1000 + i as u64);
                let mut n = node(Role::Button, &ui::tr!("access-page", page = (i + 1) as i64), r, f);
                n.add_action(Action::Click);
                acts.insert(pid, Act::MessagePage(r));
                nodes.push((pid, n));
                kids.push(pid);
            }
            d.set_children(kids);
            nodes.push((id(POPUP), d));
            root_children.push(id(POPUP));
        } else if let Some(m) = &self.main_menu {
            let mut kids = Vec::new();
            for (i, (_, r, e, label)) in m.rows_shown().into_iter().enumerate() {
                let rid = id(MENU_ROWS + i as u64);
                let role = if e.checked.is_some() { Role::MenuItemCheckBox } else { Role::MenuItem };
                let mut n = node(role, &label, r, f);
                if let Some(on) = e.checked {
                    n.set_toggled(if on { Toggled::True } else { Toggled::False });
                }
                if !e.shortcut.is_empty() {
                    n.set_keyboard_shortcut(e.shortcut.as_str());
                }
                if !e.enabled {
                    n.set_disabled();
                }
                if !e.children.is_empty() {
                    n.set_expanded(false);
                }
                n.add_action(Action::Click);
                acts.insert(rid, Act::MenuRow(center(r)));
                nodes.push((rid, n));
                kids.push(rid);
            }
            let mut menu = node(Role::Menu, "", [0.0, 0.0, w, h], f);
            menu.set_children(kids);
            nodes.push((id(POPUP), menu));
            root_children.push(id(POPUP));
        } else if let Some(m) = &self.pages.menu {
            let mut kids = Vec::new();
            for (i, item) in m.items.iter().enumerate() {
                let rid = id(MENU_ROWS + i as u64);
                let r = m.item_rect(i);
                let mut n = node(Role::MenuItem, &item.label, r, f);
                if !item.enabled {
                    n.set_disabled();
                }
                n.add_action(Action::Click);
                acts.insert(rid, Act::PageMenu(center(r)));
                nodes.push((rid, n));
                kids.push(rid);
            }
            let mut menu = node(Role::Menu, "", m.rect(), f);
            menu.set_children(kids);
            nodes.push((id(POPUP), menu));
            root_children.push(id(POPUP));
        }

        // The window itself.
        let mut root = node(Role::Window, &tr!("window-title", name = self.session.name()), [0.0, 0.0, w, h], f);
        root.set_children(root_children);
        nodes.push((id(ROOT), root));
        // The keyboard focus (13f-3), when it is on a control that is described.
        let focused = match self.focus_target() {
            Some(crate::focus::Target::Button(b, _)) => Some(id(BUTTONS + b as u64)),
            Some(crate::focus::Target::Page(i, _)) => Some(id(PAGE_ITEMS + i as u64)),
            Some(crate::focus::Target::Layer(page, _, k, _)) => Some(id(LAYERS + (page as u64) * 10_000 + k as u64)),
            Some(crate::focus::Target::Story(_)) => Some(id(STORY)),
            Some(crate::focus::Target::Control(k, _)) => match self.right_controls().controls.get(k) {
                Some(Control::Choice { selected: Some(i), .. }) => Some(id(OPTIONS + (k as u64) * 32 + *i as u64)),
                _ => Some(id(CONTROLS + k as u64)),
            },
            None => None,
        }
        .filter(|f| self.dialogs.message.is_none() && self.main_menu.is_none() && nodes.iter().any(|(n, _)| n == f));
        let tree = TreeUpdate { nodes, tree: Some(TreeInfo::new(id(ROOT))), tree_id: TreeId::ROOT, focus: focused.unwrap_or(id(ROOT)) };
        (tree, acts)
    }
}

/// The middle of a right panel field (a press there starts typing in it).
fn p_of_field(app: &App, node: &NodeId) -> Option<(f64, f64)> {
    let k = node.0.checked_sub(CONTROLS)? as usize;
    app.right_controls().controls.get(k).map(|c| center(c.rect()))
}
