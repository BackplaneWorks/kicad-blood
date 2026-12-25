//! Panes beside each other. The pane a host made holds the others: further editors, each with
//! documents, tabs and a view of its own, and views of other kinds of files.
use super::assembly_view::{AssemblyEvent, AssemblyView};
use super::gerbview::{GerbView, GerbViewEvent, is_gerber_file};
use super::multiboard::MbAssemblyEditor;
use super::multiboard_view::{MultiBoardEvent, MultiBoardView, same_place};
use super::pane::{KicadBloodPane, live_probe::ProbeEvent};
use super::pcb_calculator::PcbCalculatorView;
use super::wks_editor::{WksEditorEvent, WksEditorView};
use crate::theme::Theme;
use crate::ui::icons::{self, Icon};
use gpui::{prelude::*, *};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// A view of another kind of file in a pane.
pub trait Guest {
    fn id(&self) -> EntityId;
    fn view(&self) -> AnyView;
    fn path(&self, cx: &App) -> PathBuf;
    fn unsaved(&self, cx: &App) -> bool;
    fn save(&self, cx: &mut App) -> Result<(), String>;
    fn set_theme(&self, theme: Theme, cx: &mut App);
    fn focus(&self, window: &mut Window, cx: &mut App);
    /// It leaves the screen: a native 3D surface would stay there.
    fn hide(&self, cx: &mut App);
    /// Another view points at something in these designs. Without any it no longer does.
    fn probe(&self, _source: EntityId, _events: &[ProbeEvent], _cx: &mut App) {}
    /// What it points at itself, for a design that has just come up.
    fn pointed_at(&self, _cx: &App) -> Vec<ProbeEvent> {
        vec![]
    }
}
impl Guest for Entity<AssemblyView> {
    fn id(&self) -> EntityId {
        self.entity_id()
    }
    fn view(&self) -> AnyView {
        self.clone().into()
    }
    fn path(&self, cx: &App) -> PathBuf {
        self.read(cx).path().to_owned()
    }
    fn unsaved(&self, cx: &App) -> bool {
        self.read(cx).is_unsaved()
    }
    fn save(&self, cx: &mut App) -> Result<(), String> {
        self.update(cx, |v, cx| v.save(cx))
    }
    fn set_theme(&self, theme: Theme, cx: &mut App) {
        self.update(cx, |v, cx| v.set_theme(theme, cx));
    }
    fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus_handle(cx).focus(window);
    }
    fn hide(&self, cx: &mut App) {
        self.update(cx, |v, cx| v.hide(cx));
    }
    fn probe(&self, source: EntityId, events: &[ProbeEvent], cx: &mut App) {
        self.update(cx, |v, cx| v.receive_probe(source, events, cx));
    }
    fn pointed_at(&self, cx: &App) -> Vec<ProbeEvent> {
        self.read(cx).pointed_at().to_vec()
    }
}
impl Guest for Entity<MultiBoardView> {
    fn id(&self) -> EntityId {
        self.entity_id()
    }
    fn view(&self) -> AnyView {
        self.clone().into()
    }
    fn path(&self, cx: &App) -> PathBuf {
        self.read(cx).path().to_owned()
    }
    fn unsaved(&self, cx: &App) -> bool {
        self.read(cx).is_unsaved()
    }
    fn save(&self, cx: &mut App) -> Result<(), String> {
        self.update(cx, |v, cx| v.save(cx))
    }
    fn set_theme(&self, theme: Theme, cx: &mut App) {
        self.update(cx, |v, cx| v.set_theme(theme, cx));
    }
    fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus_handle(cx).focus(window);
    }
    fn hide(&self, _: &mut App) {}
    fn probe(&self, source: EntityId, events: &[ProbeEvent], cx: &mut App) {
        self.update(cx, |v, cx| v.receive_probe(source, events, cx));
    }
    fn pointed_at(&self, cx: &App) -> Vec<ProbeEvent> {
        self.read(cx).pointed_at().to_vec()
    }
}
impl Guest for Entity<GerbView> {
    fn id(&self) -> EntityId {
        self.entity_id()
    }
    fn view(&self) -> AnyView {
        self.clone().into()
    }
    fn path(&self, cx: &App) -> PathBuf {
        self.read(cx).path().to_owned()
    }
    fn unsaved(&self, cx: &App) -> bool {
        self.read(cx).is_unsaved()
    }
    fn save(&self, cx: &mut App) -> Result<(), String> {
        self.update(cx, |v, cx| v.save(cx))
    }
    fn set_theme(&self, theme: Theme, cx: &mut App) {
        self.update(cx, |v, cx| v.set_theme(theme, cx));
    }
    fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus_handle(cx).focus(window);
    }
    fn hide(&self, _: &mut App) {}
}
impl Guest for Entity<PcbCalculatorView> {
    fn id(&self) -> EntityId {
        self.entity_id()
    }
    fn view(&self) -> AnyView {
        self.clone().into()
    }
    fn path(&self, _: &App) -> PathBuf {
        PathBuf::from("PCB Calculator")
    }
    fn unsaved(&self, _: &App) -> bool {
        false
    }
    fn save(&self, _: &mut App) -> Result<(), String> {
        Ok(())
    }
    fn set_theme(&self, theme: Theme, cx: &mut App) {
        self.update(cx, |v, cx| v.set_theme(theme, cx));
    }
    fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus_handle(cx).focus(window);
    }
    fn hide(&self, _: &mut App) {}
}
impl Guest for Entity<WksEditorView> {
    fn id(&self) -> EntityId {
        self.entity_id()
    }
    fn view(&self) -> AnyView {
        self.clone().into()
    }
    fn path(&self, cx: &App) -> PathBuf {
        self.read(cx).path().to_owned()
    }
    fn unsaved(&self, cx: &App) -> bool {
        self.read(cx).is_unsaved()
    }
    fn save(&self, cx: &mut App) -> Result<(), String> {
        self.update(cx, |v, cx| v.save(cx))
    }
    fn set_theme(&self, theme: Theme, cx: &mut App) {
        self.update(cx, |v, cx| v.set_theme(theme, cx));
    }
    fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus_handle(cx).focus(window);
    }
    fn hide(&self, _: &mut App) {}
}

impl Guest for Entity<super::lib_tables::Manager> {
    fn id(&self) -> EntityId {
        self.entity_id()
    }
    fn view(&self) -> AnyView {
        self.clone().into()
    }
    fn path(&self, cx: &App) -> PathBuf {
        self.read(cx).path().to_owned()
    }
    fn unsaved(&self, cx: &App) -> bool {
        self.read(cx).is_unsaved()
    }
    fn save(&self, cx: &mut App) -> Result<(), String> {
        self.update(cx, |v, cx| v.save(cx))
    }
    fn set_theme(&self, theme: Theme, cx: &mut App) {
        self.update(cx, |v, cx| v.set_theme(theme, cx));
    }
    fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus_handle(cx).focus(window);
    }
    fn hide(&self, _: &mut App) {}
}

pub(super) fn calculator_guest(theme: Theme, cx: &mut Context<KicadBloodPane>) -> Rc<dyn Guest> {
    let view = cx.new(PcbCalculatorView::new);
    view.update(cx, |v, cx| v.set_theme(theme, cx));
    cx.observe(&view, |_, _, cx| cx.notify()).detach();
    Rc::new(view)
}

/// Whether a file is shown by a guest and not by an editor of ours.
pub fn for_guest(path: &Path) -> bool {
    super::lib_tables::kind(path).is_some() || path.extension()
        .is_some_and(|e| e == "kicad_mbasm" || e == "kicad_mbsch" || e == "kicad_wks")
        || is_gerber_file(path)
}
/// The file to show in a guest when `path` is opened: itself, or the multi-board system of a project that
/// has no schematic and no board of its own.
pub fn guest_file(path: &Path) -> Option<PathBuf> {
    if for_guest(path) {
        return Some(path.to_owned());
    }
    let own = |e: &str| path.with_extension(e);
    if path.extension().is_none_or(|e| e != "kicad_pro") || own("kicad_sch").is_file() || own("kicad_pcb").is_file() {
        return None;
    }
    let beside: Vec<PathBuf> = path.parent()?.read_dir().ok()?.flatten().map(|f| f.path()).collect();
    ["kicad_mbsch", "kicad_mbasm"].iter().find_map(|kind| {
        let named = own(kind);
        let all = beside.iter().filter(|p| p.extension().is_some_and(|e| e == *kind));
        all.min_by_key(|p| (**p != named, p.to_path_buf())).cloned()
    })
}
/// `None` for a file that no guest shows.
pub(super) fn guest(path: &Path, theme: Theme, cx: &mut Context<KicadBloodPane>) -> Option<Result<Rc<dyn Guest>, String>> {
    if !for_guest(path) {
        return None;
    }
    if super::lib_tables::kind(path).is_some() {
        let view = match super::lib_tables::Manager::open(path, theme, cx) {
            Ok(v) => v,
            Err(e) => return Some(Err(e)),
        };
        cx.observe(&view, |_, _, cx| cx.notify()).detach();
        return Some(Ok(Rc::new(view)));
    }
    if path.extension().is_some_and(|e| e == "kicad_wks") {
        let view = match WksEditorView::open_entity(path.to_owned(), cx) {
            Ok(view) => view,
            Err(e) => return Some(Err(format!("{}: {e}", path.display()))),
        };
        view.update(cx, |v, cx| v.set_theme(theme, cx));
        cx.subscribe(&view, move |this, _, _: &WksEditorEvent, cx| {
            this.worksheet_saved(cx);
        })
        .detach();
        cx.observe(&view, |_, _, cx| cx.notify()).detach();
        return Some(Ok(Rc::new(view)));
    }
    if is_gerber_file(path) {
        let view = match GerbView::open_entity(path.to_owned(), cx) {
            Ok(view) => view,
            Err(e) => return Some(Err(format!("{}: {e}", path.display()))),
        };
        view.update(cx, |v, cx| v.set_theme(theme, cx));
        let id = view.entity_id();
        cx.subscribe(&view, move |this, _, GerbViewEvent::Open { path, beside }: &GerbViewEvent, cx| {
            this.open_from(id, path.clone(), *beside, cx);
        })
        .detach();
        cx.observe(&view, |_, _, cx| cx.notify()).detach();
        return Some(Ok(Rc::new(view)));
    }
    if path.extension().is_some_and(|e| e == "kicad_mbsch") {
        let view = match MultiBoardView::open(path, cx) {
            Ok(view) => view,
            Err(e) => return Some(Err(e)),
        };
        view.update(cx, |v, cx| {
            v.set_theme(theme, cx);
            v.set_unsaved(Rc::new(|_| crate::engine::unsaved_files()));
        });
        let id = view.entity_id();
        cx.subscribe(&view, move |this, _, event: &MultiBoardEvent, cx| match event {
            MultiBoardEvent::Open { path, beside } => this.open_from(id, path.clone(), *beside, cx),
            MultiBoardEvent::Changed => this.files_written(cx),
            MultiBoardEvent::Probe { events } => this.guest_probe(id, events.clone(), cx),
        })
        .detach();
        return Some(Ok(Rc::new(view)));
    }
    let editor = match MbAssemblyEditor::open(path.to_owned()) {
        Ok(editor) => editor,
        Err(e) => return Some(Err(format!("{}: {e}", path.display()))),
    };
    let view = cx.new(|cx| AssemblyView::of(editor, cx));
    view.update(cx, |v, cx| v.set_theme(theme, cx));
    let id = view.entity_id();
    cx.subscribe(&view, move |this, _, event: &AssemblyEvent, cx| match event {
        AssemblyEvent::Open { path, beside } => this.open_from(id, path.clone(), *beside, cx),
        AssemblyEvent::Probe { events } => this.guest_probe(id, events.clone(), cx),
    })
    .detach();
    cx.observe(&view, |_, _, cx| cx.notify()).detach();
    Some(Ok(Rc::new(view)))
}

#[derive(Clone)]
pub enum Leaf {
    /// The pane that holds all of this.
    Main,
    Editor(Entity<KicadBloodPane>),
    Guest(Rc<dyn Guest>),
}
/// Two parts beside or below each other.
struct Cut {
    down: bool,
    /// The share of the first.
    share: Cell<f32>,
    frame: Cell<Option<Bounds<Pixels>>>,
}
enum Node {
    Leaf(Leaf),
    Cut(Rc<Cut>, Box<[Node; 2]>),
}
const LEAST: f32 = 0.12;

/// All panes of one window or host.
pub struct Group {
    pub main: WeakEntity<KicadBloodPane>,
    layout: RefCell<Node>,
    watching_main: Cell<bool>,
    /// Every editor, the main one included.
    editors: RefCell<Vec<WeakEntity<KicadBloodPane>>>,
    /// The pane the person is in.
    pub active: Cell<EntityId>,
    dragged: RefCell<Option<Rc<Cut>>>,
    /// Goes up when sheets were added, renamed or taken away.
    pub sheets: Cell<u64>,
}

impl Node {
    fn leaves<'a>(&'a self, out: &mut Vec<&'a Leaf>) {
        match self {
            Node::Leaf(leaf) => out.push(leaf),
            Node::Cut(_, two) => two.iter().for_each(|n| n.leaves(out)),
        }
    }
    /// Gives `new` back when there is no such pane.
    fn split(&mut self, at: &dyn Fn(&Leaf) -> bool, down: bool, new: Leaf) -> Option<Leaf> {
        match self {
            Node::Leaf(leaf) if at(leaf) => {
                let cut = Cut { down, share: Cell::new(0.5), frame: Cell::new(None) };
                let old = leaf.clone();
                *self = Node::Cut(Rc::new(cut), Box::new([Node::Leaf(old), Node::Leaf(new)]));
                None
            }
            Node::Leaf(_) => Some(new),
            Node::Cut(_, two) => {
                let [a, b] = &mut **two;
                a.split(at, down, new).and_then(|new| b.split(at, down, new))
            }
        }
    }
    /// `None` when nothing is left.
    fn without(self, gone: &dyn Fn(&Leaf) -> bool) -> Option<Node> {
        match self {
            Node::Leaf(leaf) => (!gone(&leaf)).then_some(Node::Leaf(leaf)),
            Node::Cut(cut, two) => {
                let [a, b] = *two;
                match (a.without(gone), b.without(gone)) {
                    (Some(a), Some(b)) => Some(Node::Cut(cut, Box::new([a, b]))),
                    (a, b) => a.or(b),
                }
            }
        }
    }
}

impl Group {
    pub fn new(main: WeakEntity<KicadBloodPane>) -> Rc<Self> {
        Rc::new(Self {
            active: Cell::new(main.entity_id()),
            editors: RefCell::new(vec![main.clone()]),
            main,
            layout: RefCell::new(Node::Leaf(Leaf::Main)),
            watching_main: Cell::new(false),
            dragged: RefCell::default(),
            sheets: Cell::new(0),
        })
    }
    fn id(&self, leaf: &Leaf) -> EntityId {
        match leaf {
            Leaf::Main => self.main.entity_id(),
            Leaf::Editor(pane) => pane.entity_id(),
            Leaf::Guest(guest) => guest.id(),
        }
    }
    pub fn leaves(&self) -> Vec<Leaf> {
        let layout = self.layout.borrow();
        let mut all = vec![];
        layout.leaves(&mut all);
        all.into_iter().cloned().collect()
    }
    /// More than one pane.
    pub fn is_split(&self) -> bool {
        matches!(*self.layout.borrow(), Node::Cut(..)) || !self.shows(self.main.entity_id())
    }
    pub fn shows(&self, id: EntityId) -> bool {
        self.leaves().iter().any(|l| self.id(l) == id)
    }
    pub fn editors(&self) -> Vec<Entity<KicadBloodPane>> {
        self.editors.borrow().iter().filter_map(WeakEntity::upgrade).collect()
    }
    pub fn guests(&self) -> Vec<Rc<dyn Guest>> {
        self.leaves().into_iter().filter_map(|l| if let Leaf::Guest(g) = l { Some(g) } else { None }).collect()
    }
    /// Puts a pane beside or below another, or at the far side of all.
    pub fn put(self: &Rc<Self>, at: EntityId, down: bool, new: Leaf, cx: &mut App) {
        // Two guests on one file would not see each other's changes. It may be written in two ways, and a new
        // one is not on the disk yet.
        if let Leaf::Guest(new) = &new {
            let path = new.path(cx);
            if let Some(old) = self.guests().iter().find(|g| same_place(&g.path(cx), &path)) {
                self.active.set(old.id());
                return cx.notify(self.main.entity_id());
            }
        }
        if let Leaf::Editor(pane) = &new {
            // Each split editor owns this group, and the layout owns the editor.
            // Break that cycle only when the last owner of the host pane lets go.
            if !self.watching_main.get() {
                let Some(main) = self.main.upgrade() else { return };
                let group = Rc::downgrade(self);
                cx.observe_release(&main, move |_, _| {
                    if let Some(group) = group.upgrade() {
                        group.layout.replace(Node::Leaf(Leaf::Main));
                    }
                }).detach();
                self.watching_main.set(true);
            }
            self.editors.borrow_mut().push(pane.downgrade());
        }
        self.active.set(self.id(&new));
        {
            let mut layout = self.layout.borrow_mut();
            let left = layout.split(&|l| self.id(l) == at, down, new);
            if let Some(new) = left {
                let old = std::mem::replace(&mut *layout, Node::Leaf(Leaf::Main));
                let cut = Cut { down, share: Cell::new(0.5), frame: Cell::new(None) };
                *layout = Node::Cut(Rc::new(cut), Box::new([old, Node::Leaf(new)]));
            }
        }
        cx.notify(self.main.entity_id());
    }
    /// Takes a pane off the screen. The main one comes back when it is the last.
    pub fn take(&self, id: EntityId, cx: &mut App) {
        let before = self.leaves();
        let at = before.iter().position(|l| self.id(l) == id);
        {
            let mut layout = self.layout.borrow_mut();
            let old = std::mem::replace(&mut *layout, Node::Leaf(Leaf::Main));
            if let Some(rest) = old.without(&|l| self.id(l) == id) {
                *layout = rest;
            }
        }
        self.editors.borrow_mut().retain(|p| p.entity_id() != id || p.entity_id() == self.main.entity_id());
        if self.active.get() == id {
            let left = self.leaves();
            let next = at.unwrap_or(0).min(left.len() - 1);
            self.active.set(self.id(&left[next]));
        }
        cx.notify(self.main.entity_id());
    }
    /// The pane after the one the person is in, round and round.
    pub fn next(&self, back: bool) -> EntityId {
        let all: Vec<_> = self.leaves().iter().map(|l| self.id(l)).collect();
        let at = all.iter().position(|id| *id == self.active.get()).unwrap_or(0);
        all[(at + if back { all.len() - 1 } else { 1 }) % all.len()]
    }
    pub fn focus(&self, id: EntityId, window: &mut Window, cx: &mut App) {
        self.active.set(id);
        for leaf in self.leaves().into_iter().filter(|l| self.id(l) == id) {
            match leaf {
                Leaf::Main => _ = self.main.update(cx, |p, cx| p.take_focus(window, cx)),
                Leaf::Editor(pane) => pane.update(cx, |p, cx| p.take_focus(window, cx)),
                Leaf::Guest(guest) => guest.focus(window, cx),
            }
        }
        cx.notify(self.main.entity_id());
    }

    /// `main` is what the pane that holds this shows itself, when it is on screen.
    pub(super) fn render(self: &Rc<Self>, main: AnyView, theme: &Theme, cx: &mut Context<KicadBloodPane>) -> Div {
        let inside = self.node(&self.layout.borrow(), &main, theme, cx);
        let dragging = self.dragged.borrow().clone();
        let moved = |group: Rc<Self>| move |e: &MouseMoveEvent, _: &mut Window, cx: &mut App| {
            let Some(cut) = group.dragged.borrow().clone() else { return };
            if e.pressed_button != Some(MouseButton::Left) {
                group.dragged.take();
            } else if let Some(f) = cut.frame.get() {
                let share = if cut.down { (e.position.y - f.origin.y) / f.size.height } else { (e.position.x - f.origin.x) / f.size.width };
                cut.share.set(share.clamp(LEAST, 1. - LEAST));
            }
            cx.notify(group.main.entity_id());
        };
        let done = |group: Rc<Self>| move |_: &MouseUpEvent, _: &mut Window, cx: &mut App| {
            if group.dragged.take().is_some() {
                cx.notify(group.main.entity_id());
            }
        };
        // A quick drag begins before the cover below is drawn.
        div()
            .size_full()
            .relative()
            .bg(theme.bg())
            .on_mouse_move(moved(self.clone()))
            .on_mouse_up(MouseButton::Left, done(self.clone()))
            .child(inside)
            .when_some(dragging, |d, cut| {
                // Over all panes, so that nothing in them takes the drag for its own.
                let cursor = if cut.down { CursorStyle::ResizeUpDown } else { CursorStyle::ResizeLeftRight };
                let cover = div().absolute().size_full().occlude().cursor(cursor);
                d.child(cover.on_mouse_move(moved(self.clone())).on_mouse_up(MouseButton::Left, done(self.clone())))
            })
    }
    fn node(self: &Rc<Self>, node: &Node, main: &AnyView, theme: &Theme, cx: &mut Context<KicadBloodPane>) -> AnyElement {
        match node {
            Node::Leaf(leaf) => {
                let id = self.id(leaf);
                let whole = || StyleRefinement::default().size_full();
                // Drawn again only when something in it changed.
                let view = match leaf {
                    Leaf::Main => main.clone().cached(whole()).into_any_element(),
                    Leaf::Editor(pane) => AnyView::from(pane.clone()).cached(whole()).into_any_element(),
                    Leaf::Guest(guest) => self.guest_frame(guest, theme, cx),
                };
                let active = self.active.get() == id;
                div()
                    .size_full()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .border_t_2()
                    .border_color(if active { theme.accent() } else { theme.line() })
                    .child(view)
                    .into_any_element()
            }
            Node::Cut(cut, two) => {
                let (down, share) = (cut.down, cut.share.get());
                let (framed, held, group) = (cut.clone(), cut.clone(), self.clone());
                let part = |n: &Node, of: f32, cx: &mut Context<KicadBloodPane>| {
                    let part = div().flex_basis(relative(of)).flex_grow().flex_shrink().min_w_0().min_h_0().overflow_hidden();
                    part.child(self.node(n, main, theme, cx))
                };
                let (a, b) = (part(&two[0], share, cx), part(&two[1], 1. - share, cx));
                let bar = div()
                    .flex_none()
                    .bg(theme.line())
                    .hover(|d| d.bg(theme.accent()))
                    .map(|d| if down { d.w_full().h(px(4.)).cursor(CursorStyle::ResizeUpDown) } else { d.h_full().w(px(4.)).cursor(CursorStyle::ResizeLeftRight) })
                    .on_mouse_down(MouseButton::Left, move |e, _, cx| {
                        cx.stop_propagation();
                        if e.click_count > 1 {
                            held.share.set(0.5);
                        } else {
                            group.dragged.replace(Some(held.clone()));
                        }
                        cx.notify(group.main.entity_id());
                    });
                div()
                    .size_full()
                    .relative()
                    .flex()
                    .when(down, |d| d.flex_col())
                    .child(canvas(move |b, _, _| framed.frame.set(Some(b)), |_, _, _, _| {}).absolute().size_full())
                    .child(a)
                    .child(bar)
                    .child(b)
                    .into_any_element()
            }
        }
    }
    /// An editor draws its own row of tabs. A guest gets one with its name.
    fn guest_frame(self: &Rc<Self>, guest: &Rc<dyn Guest>, theme: &Theme, cx: &mut Context<KicadBloodPane>) -> AnyElement {
        let path = guest.path(cx);
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let unsaved = guest.unsaved(cx);
        let id = guest.id();
        let (group, held) = (self.clone(), guest.clone());
        div()
            .size_full()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                if group.active.replace(held.id()) != held.id() {
                    cx.notify(group.main.entity_id());
                }
            })
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .h(px(TABS))
                    .bg(theme.panel())
                    .border_b_1()
                    .border_color(theme.line())
                    .text_size(px(11.))
                    .text_color(theme.text())
                    .child(div().px_2().flex().gap_1().child(name).when(unsaved, |d| d.child(div().text_color(theme.warn()).child("●"))))
                    .child(
                        icons::icon_button(("close-guest", id), Icon::Close, "Close Pane", "Ctrl+Shift+W", false, theme)
                            .size(px(TABS - 4.))
                            .on_click(cx.listener(move |this, _, window, cx| this.close_leaf(id, window, cx))),
                    ),
            )
            .child(div().flex_1().min_h_0().child(guest.view()))
            .into_any_element()
    }
}
/// The height of a row of tabs.
pub const TABS: f32 = 28.;

/// What the main pane shows itself while it is split, as a view of its own, so that it is drawn again
/// only when it changed.
pub(super) struct Own(pub WeakEntity<KicadBloodPane>);
impl Render for Own {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.0.update(cx, |pane, cx| pane.alone(window, cx).into_any_element()).unwrap_or_else(|_| Empty.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires an isolated X display"]
    fn closing_host_releases_split_editors() {
        use crate::editors::pane::{Options, tabs::Beside};
        use std::time::{Duration, Instant};
        Application::new().with_assets(crate::ui::icons::Assets).run(|cx| {
            cx.open_window(WindowOptions::default(), |window, cx| {
                let options = Options { started: Instant::now(), path: None, socket: None, timings: false };
                let host = cx.new(|cx| KicadBloodPane::new(options, window, cx));
                let board = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/multiboard_sample/carrier/carrier.kicad_pcb");
                host.update(cx, |p, cx| p.show_beside(Beside::File(board, None), false, window, cx)).unwrap();
                let child = host.read(cx).other_panes()[0].downgrade();
                let main = host.downgrade();
                cx.spawn(async move |cx| {
                    cx.background_executor().timer(Duration::from_millis(100)).await;
                    assert!(child.upgrade().is_some());
                    drop(host);
                    cx.background_executor().timer(Duration::from_millis(100)).await;
                    cx.update(|cx| {
                        assert!(main.upgrade().is_none());
                        assert!(child.upgrade().is_none(), "split layout retained its child");
                        cx.quit();
                    }).unwrap();
                }).detach();
                cx.new(|_| EmptyView)
            }).unwrap();
        });
    }

    #[test]
    fn for_guest_routes_multiboard_and_gerber_files() {
        assert!(for_guest(Path::new("sys.kicad_mbsch")));
        assert!(for_guest(Path::new("sys.kicad_mbasm")));
        assert!(for_guest(Path::new("board-F_Cu.gbr")));
        assert!(for_guest(Path::new("board.gbrjob")));
        assert!(for_guest(Path::new("board.drl")));
        assert!(for_guest(Path::new("board.G8")));
        assert!(!for_guest(Path::new("board.kicad_pcb")));
        assert!(!for_guest(Path::new("sheet.kicad_sch")));
        assert!(!for_guest(Path::new("image.gif")));
    }

    #[test]
    fn a_project_of_boards_only_opens_its_system() {
        let dir = tempfile::tempdir().unwrap();
        let at = |n: &str| dir.path().join(n);
        let put = |n: &str| std::fs::write(at(n), "").unwrap();
        put("p.kicad_pro");
        assert_eq!(guest_file(&at("p.kicad_pro")), None);
        put("a.kicad_mbasm");
        assert_eq!(guest_file(&at("p.kicad_pro")), Some(at("a.kicad_mbasm")));
        put("system_b.kicad_mbsch");
        put("system.kicad_mbsch");
        assert_eq!(guest_file(&at("p.kicad_pro")), Some(at("system.kicad_mbsch")));
        put("p.kicad_mbsch");
        assert_eq!(guest_file(&at("p.kicad_pro")), Some(at("p.kicad_mbsch")));
        assert_eq!(guest_file(&at("a.kicad_mbasm")), Some(at("a.kicad_mbasm")));
        // Its own board comes first, as before.
        put("p.kicad_pcb");
        assert_eq!(guest_file(&at("p.kicad_pro")), None);
    }
}
