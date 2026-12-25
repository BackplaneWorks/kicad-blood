//! The multi-board schematic (`.kicad_mbsch`) on screen: boards with their connectors, what joins them, the checks
//! across boards, the table of pins, and changes taken from the boards or given to them.
//!
//! It is a view of its own, made from a path. Blood does the checks, reads the boards and works out the changes, on
//! the text as it is here, saved or not. The window around it opens boards and schematics when it hears `Open`.
use super::{
    board_setup::{Clip, TextBox},
    multiboard::{self as mb, MbConnection, MbEcoAction, MbEcoReport, MbErcReport, MbErcViolation, MbSchematic},
    pane::live_probe::ProbeEvent,
};
use crate::{engine, theme::Theme};
use gpui::{
    App, Bounds, ClipboardItem, Context, Entity, EntityId, EventEmitter, FocusHandle, Focusable, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathPromptOptions, Pixels, Point, ScrollWheelEvent, SharedString,
    Window, prelude::*, px,
};
use layout::{Eye, Under, XY};
use serde_json::{Value, json};
use std::{
    cell::Cell,
    collections::BTreeSet,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, SystemTime},
};

#[path = "multiboard_view/draw.rs"]
mod draw;
pub(super) use draw::typed;
#[path = "multiboard_view/layout.rs"]
mod layout;
#[path = "multiboard_view/lit.rs"]
pub(super) mod lit;
#[path = "multiboard_view/panels.rs"]
mod panels;
#[cfg(test)]
#[path = "multiboard_view/tests.rs"]
mod tests;

const KEPT: usize = 200;
pub const KINDS: [(&str, &str); 4] = [("direct", "Direct (board to board)"), ("wire", "Wire"), ("cable", "Cable"), ("harness", "Harness")];

pub enum MultiBoardEvent {
    /// The title, or whether there is something to save, may be another.
    Changed,
    /// A board, schematic or assembly of the system is asked for: beside this view, or in its place.
    Open { path: PathBuf, beside: bool },
    /// Something was chosen: these are its parts and pins on the boards. Nothing, when it no longer is.
    Probe { events: Vec<ProbeEvent> },
}

/// The files with changes not saved yet, wherever they are open. The window around the view knows.
pub type Unsaved = Rc<dyn Fn(&App) -> Vec<PathBuf>>;

/// What one of Blood's commands makes of the text.
fn ask(op: &str, input: &Value) -> Result<Value, String> {
    // A refused edit comes back as "error" in the reply; "not found" from the call itself is
    // an engine library that has no such command.
    let mut reply = engine::ask(&format!("multiboard.{op}"), input).map_err(|e| {
        if op == "push" && e.contains("not found") {
            "This engine library cannot update boards from the system yet. Nothing was written".into()
        } else {
            e
        }
    })?;
    if let Some(why) = reply["error"].as_str() {
        return Err(refused(why));
    }
    Ok(reply["answer"].take())
}

/// A refusal in words that say what to do about it.
fn refused(why: &str) -> String {
    match why.strip_prefix("Stale child board '").and_then(|w| w.split_once("': ")) {
        Some((board, _)) => format!("'{board}' was changed after this schematic last read it. Import changes from boards first, then update. No board was changed"),
        None => why.to_owned(),
    }
}

/// All boards are looked at before the first is written, and put back if a later one fails.
fn write_boards(boards: &Value, unsaved: &[PathBuf]) -> Result<(), String> {
    let mut all = vec![];
    for b in boards.as_array().ok_or("The engine gave no boards")? {
        let text = |k: &str| b[k].as_str().map(str::to_owned).ok_or("The engine gave an incomplete board");
        all.push((PathBuf::from(text("path")?), text("original")?, text("text")?));
    }
    let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let open: Vec<PathBuf> = unsaved.iter().map(|p| real(p)).collect();
    for (path, original, _) in &all {
        if open.contains(&real(path)) {
            return Err(format!("{} is open with changes that are not saved. Save it first. No board was changed", name(path)));
        }
        if std::fs::read(path).ok().as_deref() != Some(original.as_bytes()) {
            return Err(format!("{} changed on disk meanwhile. No board was changed", name(path)));
        }
    }
    for (i, (path, original, text)) in all.iter().enumerate() {
        let Err(e) = engine::replace_unchanged(path, original.as_bytes(), text.as_bytes()) else { continue };
        let left: Vec<String> = all[..i]
            .iter()
            .filter(|(p, old, new)| engine::replace_unchanged(p, new.as_bytes(), old.as_bytes()).is_err())
            .map(|(p, ..)| name(p))
            .collect();
        let rest = if left.is_empty() { "No board was changed".to_owned() } else { format!("These keep the change: {}", left.join(", ")) };
        return Err(format!("Cannot write {}: {e}. {rest}", name(path)));
    }
    Ok(())
}

/// What the checks said.
#[derive(Clone, Debug, Default)]
struct Checks {
    erc: MbErcReport,
}
impl Checks {
    fn run(input: &Value) -> Result<Self, String> {
        let a = ask("validate", input)?;
        let erc = serde_json::from_str(a["erc_json"].as_str().unwrap_or_default()).map_err(|e| format!("Cannot read the checks: {e}"))?;
        Ok(Self { erc })
    }
    fn count(&self, severity: &str) -> usize {
        self.erc.violations.iter().filter(|v| v.severity == severity).count()
    }
    fn stale(&self, module: &str) -> bool {
        self.erc.violations.iter().any(|v| v.code == "STALE_CHILD_BOARD" && v.from_module == module)
    }
    fn of_link(&self, id: &str) -> usize {
        self.erc.violations.iter().filter(|v| v.connection == id && v.severity != "info").count()
    }
    fn of_pins(&self, link: &str, from: &str, to: &str) -> Option<&MbErcViolation> {
        self.erc.violations.iter().find(|v| v.connection == link && v.from_pin == from && v.to_pin == to)
    }
}

fn rule(v: &MbErcViolation) -> &'static str {
    match v.code.as_str() {
        "PIN_COUNT_MISMATCH" => "Pin count mismatch",
        "NET_NAME_CONFLICT" if v.severity == "info" => "Auto-net candidate",
        "NET_NAME_CONFLICT" => "Net conflict",
        "POWER_GROUND_SHORT" => "Power to ground short",
        "UNCONNECTED_MATING_PIN" => "Unconnected pin",
        "STALE_CHILD_BOARD" => "Stale child board",
        "REVERSED_PINOUT" => "Reversed pinout",
        _ => "Other",
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
enum Picked {
    #[default]
    None,
    Module(String),
    Link(String),
}

enum Drag {
    Pan(Point<Pixels>),
    Module { index: usize, grab: XY, was: XY },
    /// A connection being drawn from this connector.
    Link { from: (usize, usize), to: XY },
}

/// What is being typed.
#[derive(Clone, Debug, PartialEq)]
enum Field {
    Title,
    ModuleTitle(String),
    Label(String),
    Length(String),
    Gauge(String),
    /// The label of a connection not made yet.
    NewLabel,
    /// Where a copy goes.
    SavePath,
    ToPin(usize, usize),
    SystemNet(usize, usize),
}

struct Menu {
    at: Point<Pixels>,
    options: Vec<SharedString>,
    current: Option<usize>,
    pick: Rc<dyn Fn(&mut MultiBoardView, usize, &mut Context<MultiBoardView>)>,
}

/// A connection about to be made.
#[derive(Clone, Debug, PartialEq)]
struct Joining {
    from: (usize, Option<usize>),
    to: (usize, Option<usize>),
    kind: usize,
    label: String,
}

/// The table of all pins that meet.
#[derive(Clone, Debug, Default)]
struct Pins {
    /// 0 all, 1 those with something wrong, from 2 on one connection.
    filter: usize,
    chosen: BTreeSet<(usize, usize)>,
}

/// Changes to look through before they are made.
struct Changes {
    push: bool,
    list: String,
    actions: Vec<MbEcoAction>,
    on: Vec<bool>,
}

enum Panel {
    Join(Joining),
    Pins(Pins),
    Changes(Changes),
    SaveAs(String),
}

pub struct MultiBoardView {
    path: PathBuf,
    /// The file's text as it was read or written here. None for a new one.
    disk: Option<String>,
    s: MbSchematic,
    saved: MbSchematic,
    past: Vec<MbSchematic>,
    future: Vec<MbSchematic>,
    theme: Theme,
    focus: FocusHandle,
    eye: Eye,
    /// The whole system is kept in view until the person looks elsewhere.
    fitted: bool,
    /// Too narrow for the panel beside the sheet, so it goes below.
    narrow: bool,
    area: Rc<Cell<Bounds<Pixels>>>,
    picked: Picked,
    drag: Option<Drag>,
    typing: Option<(Field, TextBox)>,
    menu: Option<Menu>,
    panels: Vec<Panel>,
    results: bool,
    checks: Option<Checks>,
    checking: bool,
    again: bool,
    /// Something is being read or written in the background.
    busy: bool,
    message: Option<(bool, String)>,
    conflict: bool,
    files: Vec<Option<SystemTime>>,
    unsaved: Option<Unsaved>,
    /// What is chosen here and what another view points at, on the boards, and what of the system that is.
    aim: lit::Aim,
    own: Vec<ProbeEvent>,
    heard: Option<(EntityId, Vec<ProbeEvent>)>,
    lit: lit::Lit,
    ime_marked_utf16: usize,
}

/// All views of the program. One may stand for a file that is not written yet, which no look at the disk finds.
#[derive(Default)]
struct Views(Vec<gpui::WeakEntity<MultiBoardView>>);
impl gpui::Global for Views {}

/// Whether both name one file, also when it is not there yet.
pub(super) fn same_place(a: &Path, b: &Path) -> bool {
    let dir = |p: &Path| p.parent().map(|d| d.canonicalize().unwrap_or_else(|_| d.to_path_buf()));
    a == b
        || (a.file_name() == b.file_name() && dir(a) == dir(b))
        || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

impl EventEmitter<MultiBoardEvent> for MultiBoardView {}
impl Focusable for MultiBoardView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Reads the text of a schematic that lies at `path`.
fn read(path: &Path, text: &str) -> Result<MbSchematic, String> {
    let mut s = mb::read_schematic(text)?;
    s.base = path.parent().unwrap_or(Path::new(".")).to_path_buf();
    Ok(s)
}

/// The file a person names for a new schematic: with the right ending, in a folder that is there, and not there yet.
pub fn new_file(text: &str, folder: &Path) -> Result<PathBuf, String> {
    let text = super::project::plain_path(text);
    if text.is_empty() || text.ends_with(['/', std::path::MAIN_SEPARATOR]) {
        return Err("Give a file name".into());
    }
    let mut path = folder.join(text);
    if !mb::is_multiboard_schematic(&path) {
        path.as_mut_os_string().push(".kicad_mbsch");
    }
    let path = std::path::absolute(path).map_err(|e| e.to_string())?;
    let dir = path.parent().unwrap_or(folder);
    if !dir.is_dir() {
        return Err(format!("The folder {} is not there", dir.display()));
    }
    if path.symlink_metadata().is_ok() {
        return Err(format!("{} is there already. Choose another name", path.display()));
    }
    Ok(path)
}

/// `rel`, seen from `old`, as it is seen from `new`. The folders are followed through links, the file itself is not.
fn moved(rel: &str, old: &Path, new: &Path) -> String {
    use std::path::Component;
    let file = mb::resolve_rel(old, rel);
    if rel.trim().is_empty() || Path::new(rel.trim()).is_absolute() {
        return rel.to_owned();
    }
    let whole = || std::path::absolute(&file).unwrap_or_else(|_| file.clone()).to_string_lossy().into_owned();
    let (Some(dir), Some(name), Ok(new)) = (file.parent(), file.file_name(), new.canonicalize()) else { return whole() };
    let Ok(dir) = dir.canonicalize() else { return whole() };
    let (a, b): (Vec<Component>, Vec<Component>) = (new.components().collect(), dir.components().collect());
    let same = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    if same == 0 {
        return whole();
    }
    let down = b[same..].iter().map(|c| c.as_os_str().to_string_lossy().into_owned());
    let up = a[same..].iter().map(|_| "..".to_owned());
    up.chain(down).chain([name.to_string_lossy().into_owned()]).collect::<Vec<_>>().join("/")
}

/// The schematic of `old` as it reads from `new`: it names the same boards, schematics and assembly.
fn moved_to(s: &MbSchematic, old: &Path, new: &Path) -> MbSchematic {
    let mut s = s.clone();
    let dir = new.parent().unwrap_or(Path::new("."));
    let twin = old.with_extension("kicad_mbasm");
    if s.assembly.is_empty() && twin.is_file() {
        // It was found by the name of the schematic, which is another now.
        s.assembly = twin.file_name().unwrap_or_default().to_string_lossy().into_owned();
    }
    let here = s.base.canonicalize().ok();
    if here.is_none() || here != dir.canonicalize().ok() {
        let base = s.base.clone();
        let files = s.modules.iter_mut().flat_map(|m| [&mut m.project, &mut m.schematic, &mut m.pcb]);
        for f in files.chain([&mut s.assembly]) {
            *f = moved(f, &base, dir);
        }
    }
    s.base = dir.to_path_buf();
    s
}

fn apply_ime_commit(tb: &mut TextBox, range_utf16: Option<std::ops::Range<usize>>, raw: &str) -> bool {
    let clean: String = raw.chars().filter(|c| !c.is_control()).collect();
    if !raw.is_empty() && clean.is_empty() {
        return false;
    }
    if clean.is_empty() && range_utf16.is_none() {
        return false;
    }
    tb.replace_utf16_range(range_utf16, &clean);
    true
}

impl gpui::EntityInputHandler for MultiBoardView {
    fn text_for_range(
        &mut self,
        range_utf16: std::ops::Range<usize>,
        adjusted_range: &mut Option<std::ops::Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let (_, tb) = self.typing.as_ref()?;
        let (text, adj) = tb.text_for_utf16_range(range_utf16);
        *adjusted_range = Some(adj);
        Some(text)
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<gpui::UTF16Selection> {
        self.typing.as_ref().map(|(_, tb)| tb.utf16_selection())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<std::ops::Range<usize>> {
        (self.typing.is_some() && self.ime_marked_utf16 > 0).then_some(0..self.ime_marked_utf16)
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.ime_marked_utf16 > 0 {
            self.ime_marked_utf16 = 0;
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<std::ops::Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ime_marked_utf16 = 0;
        if let Some((_, tb)) = &mut self.typing
            && apply_ime_commit(tb, range_utf16, text)
        {
            cx.notify();
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        new_text: &str,
        _: Option<std::ops::Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ime_marked_utf16 = if self.typing.is_some() {
            new_text.encode_utf16().count()
        } else {
            0
        };
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _: std::ops::Range<usize>,
        element_bounds: gpui::Bounds<gpui::Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<gpui::Bounds<gpui::Pixels>> {
        Some(gpui::Bounds::new(element_bounds.origin, gpui::size(px(1.), px(18.))))
    }

    fn character_index_for_point(
        &mut self,
        _: gpui::Point<gpui::Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

#[cfg(test)]
mod ime_tests {
    use super::*;

    #[test]
    fn multiboard_ime_commit_handles_surrogates_reconversion_and_control_only_input() {
        let mut tb = TextBox::line("A😀B".into());
        // Byte offsets: 'A' = 0..1, '😀' = 1..5 (2 UTF-16 code units), 'B' = 5..6.
        // Backward selection of '😀': anchor=5, caret=1.
        tb.anchor = 5;
        tb.caret = 1;
        let sel = tb.utf16_selection();
        assert_eq!(sel.range, 1..3);
        assert!(sel.reversed);
        // Non-empty control-only commit must not delete an explicit range.
        assert!(!apply_ime_commit(&mut tb, Some(1..3), "\r"));
        assert_eq!(tb.text, "A😀B");
        // Empty commit with None is a no-op.
        assert!(!apply_ime_commit(&mut tb, None, ""));
        assert_eq!(tb.text, "A😀B");
        // Explicit empty replacement deletes the range.
        assert!(apply_ime_commit(&mut tb, Some(1..3), ""));
        assert_eq!(tb.text, "AB");
        // Explicit range replacement inserts text.
        assert!(apply_ime_commit(&mut tb, Some(1..1), "C"));
        assert_eq!(tb.text, "ACB");
    }
}

impl MultiBoardView {
    /// The view of a file. One that is not there yet is made when it is first saved.
    pub fn open(path: &Path, cx: &mut App) -> Result<Entity<Self>, String> {
        let path = std::path::absolute(path).map_err(|e| e.to_string())?;
        let disk = match std::fs::read_to_string(&path) {
            Ok(text) => Some(text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(format!("Cannot read {}: {e}", path.display())),
        };
        let s = match &disk {
            Some(text) => read(&path, text)?,
            None => MbSchematic {
                title: path.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
                base: path.parent().unwrap_or(Path::new(".")).to_path_buf(),
                ..MbSchematic::default()
            },
        };
        let view = cx.new(|cx| Self::new(path, disk, s, cx));
        let all = &mut cx.default_global::<Views>().0;
        all.retain(|v| v.upgrade().is_some());
        all.push(view.downgrade());
        Ok(view)
    }

    fn new(path: PathBuf, disk: Option<String>, s: MbSchematic, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            path,
            disk,
            saved: s.clone(),
            s,
            past: vec![],
            future: vec![],
            theme: Theme::default(),
            focus: cx.focus_handle(),
            eye: Eye::default(),
            fitted: true,
            narrow: false,
            area: Rc::default(),
            picked: Picked::None,
            drag: None,
            typing: None,
            menu: None,
            panels: vec![],
            results: true,
            checks: None,
            checking: false,
            again: false,
            busy: false,
            message: None,
            conflict: false,
            files: vec![],
            unsaved: None,
            aim: Default::default(),
            own: vec![],
            heard: None,
            lit: Default::default(),
            ime_marked_utf16: 0,
        };
        this.files = this.stamps();
        this.check(cx);
        // Agents and other windows write these files too.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if this.update(cx, |this, cx| this.look_at_files(cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
        this
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn is_unsaved(&self) -> bool {
        self.disk.is_none() || self.s != self.saved
    }
    pub fn title(&self) -> String {
        format!("{}{}", self.path.file_name().unwrap_or_default().to_string_lossy(), if self.is_unsaved() { " *" } else { "" })
    }
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        cx.notify();
    }
    /// Lets the view ask which files have changes that a write to them would lose.
    pub fn set_unsaved(&mut self, f: Unsaved) {
        self.unsaved = Some(f);
    }

    // ---- what the views show each other

    fn point_at(&mut self, aim: lit::Aim, cx: &mut Context<Self>) {
        let was = std::mem::take(&mut self.own);
        self.aim = aim;
        self.own = self.on_boards();
        self.relight();
        // Once more for the same: another view may point elsewhere by now.
        if !self.own.is_empty() || !was.is_empty() {
            cx.emit(MultiBoardEvent::Probe { events: self.own.clone() });
            cx.notify();
        }
    }

    fn on_boards(&self) -> Vec<ProbeEvent> {
        let rows = self.panels.iter().rev().find_map(|p| if let Panel::Pins(p) = p { Some(p.chosen.clone()) } else { None });
        lit::of_choice(&self.s, &self.aim, rows.unwrap_or_default())
    }

    /// Points at what is chosen now in the views of the boards, unless they know. For after anything that may have
    /// changed the choice, or what it is on the boards.
    fn point(&mut self, cx: &mut Context<Self>) {
        let events = self.on_boards();
        if events == self.own {
            return;
        }
        self.own = events;
        self.relight();
        cx.emit(MultiBoardEvent::Probe { events: self.own.clone() });
        cx.notify();
    }

    /// What is chosen here, for a view that comes up later.
    pub fn pointed_at(&self) -> &[ProbeEvent] {
        &self.own
    }

    /// Another view points at something. Only the one that did so last can take it back.
    pub fn receive_probe(&mut self, source: EntityId, events: &[ProbeEvent], cx: &mut Context<Self>) {
        let nothing = events.iter().all(|e| e.references.is_empty() && e.pins.is_empty() && e.nets.is_empty());
        if nothing && self.heard.as_ref().is_none_or(|h| h.0 != source) {
            return;
        }
        self.heard = (!nothing).then(|| (source, events.to_vec()));
        if self.relight() {
            cx.notify();
        }
    }

    fn relight(&mut self) -> bool {
        let new = lit::lit(&self.s, self.own.iter().chain(self.heard.iter().flat_map(|h| &h.1)));
        std::mem::replace(&mut self.lit, new) != self.lit
    }

    // ---- the document

    fn say(&mut self, wrong: bool, text: impl Into<String>, cx: &mut Context<Self>) {
        self.message = Some((wrong, text.into()));
        cx.notify();
    }

    fn put(&mut self, next: MbSchematic, was: MbSchematic, cx: &mut Context<Self>) {
        self.past.push(was);
        if self.past.len() > KEPT {
            self.past.remove(0);
        }
        self.future.clear();
        self.s = next;
        self.after(cx);
    }

    /// One step to undo, unless nothing changes.
    fn change(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut MbSchematic) -> Result<(), String>) -> bool {
        let mut next = self.s.clone();
        match f(&mut next) {
            Err(e) => {
                self.say(true, e, cx);
                return false;
            }
            Ok(()) if next == self.s => return true,
            Ok(()) => {}
        }
        let was = self.s.clone();
        self.message = None;
        self.put(next, was, cx);
        self.check(cx);
        true
    }

    fn after(&mut self, cx: &mut Context<Self>) {
        let there = match &self.picked {
            Picked::None => true,
            Picked::Module(id) => self.s.module_index(id).is_some(),
            Picked::Link(id) => self.s.connection_index(id).is_some(),
        };
        if !there {
            self.picked = Picked::None;
            self.aim = lit::Aim::None;
        }
        let links = &self.s.connections;
        for p in &mut self.panels {
            if let Panel::Pins(p) = p {
                p.chosen.retain(|(c, k)| links.get(*c).is_some_and(|c| *k < c.pins.len()));
                p.filter = if p.filter < links.len() + 2 { p.filter } else { 0 };
            }
        }
        self.point(cx);
        self.relight();
        cx.emit(MultiBoardEvent::Changed);
        cx.notify();
    }

    fn input(&self, more: Value) -> Value {
        let mut input = json!({ "path": self.path, "source": self.s.to_sexpr_text() });
        if let (Some(to), Value::Object(from)) = (input.as_object_mut(), more) {
            to.extend(from);
        }
        input
    }

    /// Edits that Blood makes in the text.
    fn edits(&mut self, edits: Value, cx: &mut Context<Self>) -> bool {
        let (path, input) = (self.path.clone(), self.input(json!({ "edits": edits })));
        self.change(cx, |s| {
            *s = read(&path, ask("edit", &input)?["source"].as_str().unwrap_or_default())?;
            Ok(())
        })
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        self.stop_drag();
        if let Some(s) = self.past.pop() {
            self.message = None;
            self.future.push(std::mem::replace(&mut self.s, s));
            self.after(cx);
            self.check(cx);
        }
    }
    pub fn redo(&mut self, cx: &mut Context<Self>) {
        self.stop_drag();
        if let Some(s) = self.future.pop() {
            self.message = None;
            self.past.push(std::mem::replace(&mut self.s, s));
            self.after(cx);
            self.check(cx);
        }
    }

    /// Writes the file. One changed by somebody else is replaced only when asked twice.
    pub fn save(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        self.commit(cx);
        self.stop_drag();
        let text = self.s.to_sexpr_text();
        let there = match std::fs::read(&self.path) {
            Ok(b) => Some(b),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(format!("Cannot read {}: {e}", self.path.display())),
        };
        let known = there.as_deref() == self.disk.as_deref().map(str::as_bytes);
        if !known && !self.conflict {
            self.conflict = true;
            let e = "The file has changed on disk. Save again to replace it, or reload it".to_owned();
            self.say(true, e.clone(), cx);
            return Err(e);
        }
        let done = match &there {
            Some(old) => engine::replace_unchanged(&self.path, old, text.as_bytes()),
            None => std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&self.path)
                .and_then(|mut f| std::io::Write::write_all(&mut f, text.as_bytes())),
        };
        if let Err(e) = done {
            let e = format!("Cannot write {}: {e}", self.path.display());
            self.say(true, e.clone(), cx);
            return Err(e);
        }
        self.conflict = false;
        self.disk = Some(text);
        self.saved = self.s.clone();
        self.files = self.stamps();
        self.say(false, format!("Saved {}", self.path.file_name().unwrap_or_default().to_string_lossy()), cx);
        cx.emit(MultiBoardEvent::Changed);
        Ok(())
    }

    fn ask_save_as(&mut self, cx: &mut Context<Self>) {
        self.commit(cx);
        self.stop_drag();
        self.menu = None;
        self.message = None;
        let stem = self.path.file_stem().unwrap_or_default().to_string_lossy();
        let name = (1..).map(|n| if n == 1 { format!("{stem}-copy.kicad_mbsch") } else { format!("{stem}-copy{n}.kicad_mbsch") });
        let free = name.map(|n| self.path.with_file_name(n)).find(|p| p.symlink_metadata().is_err()).unwrap_or_default();
        self.panels.push(Panel::SaveAs(free.to_string_lossy().into_owned()));
        self.begin(Field::SavePath, cx);
    }

    fn save_as_typed(&mut self, cx: &mut Context<Self>) {
        self.commit(cx);
        let Some(Panel::SaveAs(text)) = self.panels.last() else { return };
        let done = new_file(text, self.path.parent().unwrap_or(Path::new("."))).and_then(|p| self.save_as(p, cx));
        match done {
            Ok(()) => self.close_panel(cx),
            Err(e) => {
                self.say(true, e, cx);
                self.begin(Field::SavePath, cx);
            }
        }
    }

    /// Writes to another file and goes on with that one. The old file stays as it was last saved, and nothing is
    /// ever replaced. What can be undone moves along, so that it too names the same boards.
    pub fn save_as(&mut self, path: PathBuf, cx: &mut Context<Self>) -> Result<(), String> {
        if self.busy {
            return Err("Something is still being read. Try again after that".into());
        }
        let me = cx.entity_id();
        let others: Vec<_> = cx.try_global::<Views>().map(|v| v.0.iter().filter(|v| v.entity_id() != me).filter_map(|v| v.upgrade()).collect()).unwrap_or_default();
        if others.iter().any(|v| same_place(&v.read(cx).path, &path)) {
            return Err(format!("{} is open in another view and not saved yet. Choose another name", path.display()));
        }
        self.stop_drag();
        let old = self.path.clone();
        let next = moved_to(&self.s, &old, &path);
        let text = next.to_sexpr_text();
        let fail = |e: std::io::Error| format!("Cannot write {}: {e}", path.display());
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&path).map_err(fail)?;
        if let Err(e) = std::io::Write::write_all(&mut f, text.as_bytes()) {
            drop(f);
            let _ = std::fs::remove_file(&path);
            return Err(fail(e));
        }
        for s in self.past.iter_mut().chain(&mut self.future) {
            *s = moved_to(s, &old, &path);
        }
        self.s = next;
        self.saved = self.s.clone();
        self.disk = Some(text);
        self.path = path;
        self.conflict = false;
        self.files = self.stamps();
        let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let assembly = if self.s.assembly.is_empty() { String::new() } else { format!(". Its assembly is still the one of {}", name(&old)) };
        self.say(false, format!("Saved as {}{assembly}", name(&self.path)), cx);
        cx.emit(MultiBoardEvent::Changed);
        self.check(cx);
        Ok(())
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let read = std::fs::read_to_string(&self.path).map_err(|e| format!("Cannot read the file: {e}")).and_then(|t| Ok((read(&self.path, &t)?, t)));
        match read {
            Err(e) => self.say(true, e, cx),
            Ok((s, text)) => {
                self.stop_drag();
                self.typing = None;
                self.conflict = false;
                self.disk = Some(text);
                self.saved = s.clone();
                if s != self.s {
                    let was = std::mem::replace(&mut self.s, s.clone());
                    self.put(s, was, cx);
                }
                self.message = None;
                self.check(cx);
                self.after(cx);
            }
        }
    }

    /// When this file and those of its boards were last written.
    fn stamps(&self) -> Vec<Option<SystemTime>> {
        let time = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        let child = |rel: &String| if rel.is_empty() { None } else { time(&mb::resolve_rel(&self.s.base, rel)) };
        std::iter::once(time(&self.path)).chain(self.s.modules.iter().flat_map(|m| [child(&m.pcb), child(&m.schematic)])).collect()
    }

    fn look_at_files(&mut self, cx: &mut Context<Self>) {
        let now = self.stamps();
        if now == self.files || self.drag.is_some() || self.busy {
            return;
        }
        let own = now.first() != self.files.first();
        self.files = now;
        let theirs = || std::fs::read_to_string(&self.path).ok();
        if own && self.disk.is_some() && theirs().is_some_and(|t| Some(&t) != self.disk.as_ref()) {
            if self.s == self.saved && self.typing.is_none() {
                self.reload(cx);
                return self.say(false, "Another program changed the file; this is its new state", cx);
            }
            self.conflict = false;
            self.say(true, "The file has changed on disk, and there are changes here that are not saved", cx);
        }
        self.check(cx);
    }

    // ---- checks

    /// Checks again in the background. Changes made meanwhile are checked after that.
    fn check(&mut self, cx: &mut Context<Self>) {
        if self.checking {
            self.again = true;
            return;
        }
        self.checking = true;
        let input = self.input(json!({}));
        let work = cx.background_executor().spawn(async move { Checks::run(&input) });
        cx.spawn(async move |this, cx| {
            let done = work.await;
            let _ = this.update(cx, |this, cx| {
                this.checking = false;
                if std::mem::take(&mut this.again) {
                    return this.check(cx);
                }
                match done {
                    Ok(c) => this.checks = Some(c),
                    Err(e) => {
                        this.checks = None;
                        this.say(true, format!("The boards could not be checked: {e}"), cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ---- boards and connections

    fn add_board(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let options = PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Add board".into()) };
        let answer = cx.prompt_for_paths(options);
        cx.spawn_in(window, async move |this, cx| {
            let path = match answer.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                Ok(Ok(None)) => None,
                _ => {
                    let _ = this.update(cx, |this, cx| this.say(true, "No file chooser is available", cx));
                    None
                }
            };
            if let Some(path) = path {
                let _ = this.update(cx, |this, cx| this.add_board_from(&path, cx));
            }
        })
        .detach();
    }

    /// Reads a board or project and puts it beside the others.
    pub fn add_board_from(&mut self, path: &Path, cx: &mut Context<Self>) {
        if !path.extension().is_some_and(|e| e == "kicad_pcb" || e == "kicad_pro") {
            return self.say(true, "Choose a board (.kicad_pcb) or a project (.kicad_pro)", cx);
        }
        let known: BTreeSet<String> = self.s.modules.iter().map(|m| m.id.clone()).collect();
        let id = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        if known.contains(&id) {
            return self.say(true, format!("{id} is already part of this system"), cx);
        }
        // Boards already in place do not move, and the new one lies right of them.
        let right = layout::bounds(&self.s).map_or(20., |b| b[2] + 45.);
        let edit = json!([{ "kind": "module", "action": "discover", "id": "", "record": path }]);
        self.later("Reading the board", "edit", json!({ "edits": edit }), cx, move |this, answer, cx| {
            let next = read(&this.path, answer["source"].as_str().unwrap_or_default())?;
            let mut new = String::new();
            this.change(cx, |s| {
                *s = next;
                let m = s.modules.iter_mut().find(|m| !known.contains(&m.id)).ok_or("The board could not be added")?;
                m.at = [right, 25.];
                new.clone_from(&m.id);
                Ok(())
            });
            let entries = this.s.module_index(&new).map_or(0, |i| this.s.modules[i].entries.len());
            this.picked = Picked::Module(new.clone());
            this.fit(cx);
            this.say(false, format!("Added {new} with {entries} connector{}", if entries == 1 { "" } else { "s" }), cx);
            Ok(())
        });
    }

    /// Asks Blood in the background, as reading boards takes time. The answer is dropped if the schematic changed since.
    fn later(
        &mut self,
        what: &str,
        op: &'static str,
        more: Value,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Value, &mut Context<Self>) -> Result<(), String> + 'static,
    ) {
        if self.busy {
            return self.say(true, "Something else is still being read", cx);
        }
        self.busy = true;
        self.say(false, format!("{what}…"), cx);
        let (input, was) = (self.input(more), self.s.clone());
        let work = cx.background_executor().spawn(async move { ask(op, &input) });
        cx.spawn(async move |this, cx| {
            let done = work.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.message = None;
                let done = done.and_then(|a| if this.s == was { then(this, a, cx) } else { Err("The schematic changed meanwhile. Try again".into()) });
                if let Err(e) = done {
                    this.say(true, e, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn start_joining(&mut self, from: Option<(usize, usize)>, to: Option<(usize, usize)>, cx: &mut Context<Self>) {
        if self.s.modules.len() < 2 {
            return self.say(true, "Add at least two boards before connecting them", cx);
        }
        let chosen = match &self.picked {
            Picked::Module(id) => self.s.module_index(id).unwrap_or(0),
            _ => 0,
        };
        // The first connector that nothing uses yet.
        let free = |i: usize| {
            let m = &self.s.modules[i];
            let used = |r: &str| self.s.connections.iter().any(|c| (c.from_module == m.id && c.from_entry == r) || (c.to_module == m.id && c.to_entry == r));
            (0..m.entries.len()).find(|k| !used(&m.entries[*k].reference)).or((!m.entries.is_empty()).then_some(0))
        };
        let from = from.map_or_else(|| (chosen, free(chosen)), |(i, k)| (i, Some(k)));
        let other = usize::from(from.0 == 0);
        let to = to.map_or_else(|| (other, free(other)), |(i, k)| (i, Some(k)));
        self.panels.push(Panel::Join(Joining { from, to, kind: 0, label: String::new() }));
        cx.notify();
    }

    fn join(&mut self, cx: &mut Context<Self>) {
        self.commit(cx);
        let Some(Panel::Join(j)) = self.panels.last().map(|p| if let Panel::Join(j) = p { Panel::Join(j.clone()) } else { Panel::Pins(Pins::default()) }) else { return };
        let end = |(i, k): (usize, Option<usize>)| Some((self.s.modules.get(i)?.id.clone(), self.s.modules[i].entries.get(k?)?.reference.clone()));
        let (Some(a), Some(b)) = (end(j.from), end(j.to)) else { return self.say(true, "Select a connector on each board", cx) };
        if a == b {
            return self.say(true, "A connector cannot be connected to itself", cx);
        }
        let mut n = self.s.connections.len() + 1;
        while self.s.connection_index(&format!("CONN_{n}")).is_some() {
            n += 1;
        }
        let id = format!("CONN_{n}");
        let label = if j.label.trim().is_empty() { format!("{}_TO_{}", a.1, b.1) } else { j.label.trim().to_owned() };
        let new = MbConnection {
            id: id.clone(),
            label,
            kind: KINDS[j.kind].0.into(),
            from_module: a.0,
            from_entry: a.1,
            to_module: b.0,
            to_entry: b.1,
            ..MbConnection::default()
        };
        // Blood pairs the pins, as KiCad does.
        let mut with = self.s.clone();
        with.connections.push(new);
        let mut input = self.input(json!({ "edits": [{ "kind": "connection", "action": "auto_map", "id": id }] }));
        input["source"] = with.to_sexpr_text().into();
        let path = self.path.clone();
        let done = self.change(cx, |s| {
            *s = read(&path, ask("edit", &input)?["source"].as_str().unwrap_or_default())?;
            Ok(())
        });
        if done {
            self.panels.pop();
            self.picked = Picked::Link(id);
            cx.notify();
        }
    }

    pub fn delete(&mut self, cx: &mut Context<Self>) {
        match self.picked.clone() {
            Picked::None => {}
            Picked::Link(id) => {
                self.change(cx, |s| { s.connections.retain(|c| c.id != id); Ok(()) });
            }
            Picked::Module(id) => {
                let before = self.s.connections.len();
                self.change(cx, |s| {
                    s.modules.retain(|m| m.id != id);
                    s.connections.retain(|c| c.from_module != id && c.to_module != id);
                    Ok(())
                });
                let gone = before - self.s.connections.len();
                let with = match gone { 0 => String::new(), 1 => " and its connection".into(), n => format!(" and its {n} connections") };
                self.say(false, format!("Took {id}{with} out of the system. Its files are as they were"), cx);
            }
        }
    }

    // ---- the table of pins

    fn pins(&mut self) -> Option<&mut Pins> {
        match self.panels.last_mut() {
            Some(Panel::Pins(p)) => Some(p),
            _ => None,
        }
    }

    fn rows(&self, filter: usize) -> Vec<(usize, usize)> {
        let wrong = |c: &MbConnection, k: usize| self.checks.as_ref().is_some_and(|o| o.of_pins(&c.id, &c.pins[k].from_pin, &c.pins[k].to_pin).is_some());
        let links = self.s.connections.iter().enumerate().filter(|(i, _)| filter < 2 || filter - 2 == *i);
        links.flat_map(|(i, c)| (0..c.pins.len()).filter(move |k| filter != 1 || wrong(c, *k)).map(move |k| (i, k))).collect()
    }

    fn open_pins(&mut self, link: Option<&str>, cx: &mut Context<Self>) {
        let filter = link.and_then(|id| self.s.connection_index(id)).map_or(0, |i| i + 2);
        self.panels.push(Panel::Pins(Pins { filter, chosen: BTreeSet::new() }));
        cx.notify();
    }

    fn swap_pins(&mut self, cx: &mut Context<Self>) {
        self.commit(cx);
        let Some(chosen) = self.pins().map(|p| p.chosen.iter().copied().collect::<Vec<_>>()) else { return };
        let [(a, i), (b, j)] = chosen[..] else { return self.say(true, "Select exactly two rows of one connection to swap their pins", cx) };
        if a != b {
            return self.say(true, "Both rows must belong to the same connection", cx);
        }
        let id = self.s.connections[a].id.clone();
        self.edits(json!([{ "kind": "connection", "action": "swap", "id": id, "row_a": i, "row_b": j }]), cx);
    }

    fn reverse_pins(&mut self, cx: &mut Context<Self>) {
        self.commit(cx);
        let Some(p) = self.pins() else { return };
        let one = p.chosen.first().map(|c| c.0).or(p.filter.checked_sub(2));
        let Some(c) = one.and_then(|i| self.s.connections.get(i)) else {
            return self.say(true, "Select a row, or show one connection, to reverse its pins", cx);
        };
        let id = c.id.clone();
        self.edits(json!([{ "kind": "connection", "action": "reverse", "id": id }]), cx);
    }

    /// Shows what a finding is about.
    fn show_finding(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(v) = self.checks.as_ref().and_then(|c| c.erc.violations.get(index)).cloned() else { return };
        if v.connection.is_empty() {
            self.picked = Picked::Module(v.from_module);
            return self.point_at(lit::Aim::None, cx);
        }
        self.picked = Picked::Link(v.connection.clone());
        let pin = self.s.connection_index(&v.connection).and_then(|i| {
            let same = |a: &str, b: &str| a.is_empty() || a == b;
            let k = self.s.connections[i].pins.iter().position(|p| same(&v.from_pin, &p.from_pin) && same(&v.to_pin, &p.to_pin))?;
            Some((i, k))
        });
        if let (Some(p), Some(pin)) = (self.pins(), pin) {
            p.filter = 0;
            p.chosen = [pin].into();
        }
        self.point_at(lit::Aim::Link(v.connection), cx);
        cx.notify();
    }

    // ---- changes between the schematic and its boards

    fn open_changes(&mut self, push: bool, cx: &mut Context<Self>) {
        self.commit(cx);
        self.later("Comparing with the boards", "validate", json!({}), cx, move |this, a, cx| {
            // Blood wants to see the same list again before it applies any of it.
            let list = a[if push { "push_diff_json" } else { "import_diff_json" }].as_str().unwrap_or_default().to_owned();
            let report: MbEcoReport = serde_json::from_str(&list).map_err(|e| format!("Cannot read the changes: {e}"))?;
            if report.actions.is_empty() {
                this.say(false, if push { "The boards already have the nets of this schematic" } else { "The schematic already has what its boards have" }, cx);
                return Ok(());
            }
            let on = report.actions.iter().map(|a| a.enabled).collect();
            this.panels.push(Panel::Changes(Changes { push, list, actions: report.actions, on }));
            Ok(())
        });
    }

    fn apply_changes(&mut self, cx: &mut Context<Self>) {
        let Some(Panel::Changes(c)) = self.panels.last() else { return };
        let ids: Vec<String> = c.actions.iter().zip(&c.on).filter(|(_, on)| **on).map(|(a, _)| a.id.clone()).collect();
        let (push, n) = (c.push, ids.len());
        if n == 0 {
            return self.say(true, "Select at least one change to make", cx);
        }
        let more = json!({ "expected_diff_json": c.list, "action_ids": ids });
        let made = move |n: usize| format!("Made {n} change{}", if n == 1 { "" } else { "s" });
        self.later("Making the changes", if push { "push" } else { "import" }, more, cx, move |this, a, cx| {
            let next = read(&this.path, a["source"].as_str().unwrap_or_default())?;
            if push {
                let ask = this.unsaved.as_ref().ok_or("This window cannot tell whether a board is open elsewhere with changes, so it writes none")?;
                write_boards(&a["boards"], &ask(cx))?;
            }
            this.change(cx, |s| { *s = next; Ok(()) });
            this.files = this.stamps();
            this.panels.pop();
            this.say(false, if push { format!("{} in the boards. Undo here does not undo them there", made(n)) } else { made(n) }, cx);
            Ok(())
        });
    }

    // ---- opening what the system is made of

    fn open_file(&mut self, rel: &str, what: &str, beside: bool, cx: &mut Context<Self>) {
        if rel.is_empty() {
            return self.say(true, format!("This names no {what}"), cx);
        }
        let path = mb::resolve_rel(&self.s.base, rel);
        if !path.is_file() {
            return self.say(true, format!("{} is not there", path.display()), cx);
        }
        cx.emit(MultiBoardEvent::Open { path, beside });
    }

    /// The assembly the schematic names, or the one of its own name.
    fn open_assembly(&mut self, cx: &mut Context<Self>) {
        let twin = self.path.with_extension("kicad_mbasm");
        let rel = if self.s.assembly.is_empty() && twin.is_file() { twin.to_string_lossy().into_owned() } else { self.s.assembly.clone() };
        self.open_file(&rel, "assembly", true, cx);
    }

    // ---- typing

    fn value(&self, f: &Field) -> String {
        let link = |id: &str| self.s.connection_index(id).map(|i| &self.s.connections[i]);
        let pin = |i: usize, k: usize| self.s.connections.get(i).and_then(|c| c.pins.get(k));
        match f {
            Field::Title => self.s.title.clone(),
            Field::ModuleTitle(id) => self.s.module_index(id).map(|i| self.s.modules[i].title.clone()).unwrap_or_default(),
            Field::Label(id) => link(id).map(|c| c.label.clone()).unwrap_or_default(),
            Field::Length(id) => link(id).filter(|c| c.cable_length > 0.).map(|c| c.cable_length.to_string()).unwrap_or_default(),
            Field::Gauge(id) => link(id).map(|c| c.wire_gauge.clone()).unwrap_or_default(),
            Field::NewLabel => match self.panels.last() {
                Some(Panel::Join(j)) => j.label.clone(),
                _ => String::new(),
            },
            Field::SavePath => match self.panels.last() {
                Some(Panel::SaveAs(path)) => path.clone(),
                _ => String::new(),
            },
            Field::ToPin(i, k) => pin(*i, *k).map(|p| p.to_pin.clone()).unwrap_or_default(),
            Field::SystemNet(i, k) => pin(*i, *k).map(|p| p.system_net.clone()).unwrap_or_default(),
        }
    }

    fn begin(&mut self, f: Field, cx: &mut Context<Self>) {
        if self.typing.as_ref().is_some_and(|t| t.0 == f) {
            return;
        }
        self.commit(cx);
        let value = self.value(&f);
        self.typing = Some((f, TextBox::line(value)));
        cx.notify();
    }

    /// Takes what was typed. What cannot be taken is said, and the old value stays.
    fn commit(&mut self, cx: &mut Context<Self>) {
        let Some((f, text)) = self.typing.take() else { return };
        cx.notify();
        let text = text.text.trim().to_owned();
        if text == self.value(&f) {
            return;
        }
        if f == Field::NewLabel {
            if let Some(Panel::Join(j)) = self.panels.last_mut() {
                j.label = text;
            }
            return;
        }
        if f == Field::SavePath {
            if let Some(Panel::SaveAs(path)) = self.panels.last_mut() {
                *path = text;
            }
            return;
        }
        self.change(cx, |s| {
            let link = |s: &MbSchematic, id: &str| s.connection_index(id).ok_or("The connection is gone");
            match &f {
                Field::Title => s.title = text,
                Field::ModuleTitle(id) => {
                    let i = s.module_index(id).ok_or("The board is gone")?;
                    s.modules[i].title = text;
                }
                Field::Label(id) => { let i = link(s, id)?; s.connections[i].label = text; }
                Field::Gauge(id) => { let i = link(s, id)?; s.connections[i].wire_gauge = text; }
                Field::Length(id) => {
                    let i = link(s, id)?;
                    let n = text.trim_end_matches("mm").trim();
                    let long: f64 = if n.is_empty() { 0. } else { n.replace(',', ".").parse().map_err(|_| format!("{n} is no length"))? };
                    if !(0. ..=1e6).contains(&long) {
                        return Err("A cable is between 0 and 1000 m long".into());
                    }
                    s.connections[i].cable_length = long;
                }
                Field::ToPin(i, k) => {
                    let c = s.connections.get(*i).ok_or("The connection is gone")?;
                    let e = s.module_index(&c.to_module).and_then(|m| Some(&s.modules[m].entries[s.modules[m].entry_index(&c.to_entry)?]));
                    let pin = e.and_then(|e| e.pins.iter().find(|p| p.number == text)).ok_or("Enter a pin number of the connector on the other board")?;
                    let net = pin.net.clone();
                    let p = s.connections[*i].pins.get_mut(*k).ok_or("The pin is gone")?;
                    (p.to_pin, p.to_net, p.swapped) = (text, net, true);
                }
                Field::SystemNet(i, k) => s.connections.get_mut(*i).and_then(|c| c.pins.get_mut(*k)).ok_or("The pin is gone")?.system_net = text,
                Field::NewLabel | Field::SavePath => {}
            }
            Ok(())
        });
    }

    // ---- looking and pointing

    fn size(&self) -> XY {
        let s = self.area.get().size;
        [f32::from(s.width) as f64, f32::from(s.height) as f64]
    }
    fn at(&self, p: Point<Pixels>) -> XY {
        let o = self.area.get().origin;
        [f32::from(p.x - o.x) as f64, f32::from(p.y - o.y) as f64]
    }

    pub fn fit(&mut self, cx: &mut Context<Self>) {
        self.fitted = true;
        self.eye = Eye::fit(&self.s, self.size());
        cx.notify();
    }

    fn zoom(&mut self, by: f64, cx: &mut Context<Self>) {
        let [w, h] = self.size();
        self.fitted = false;
        self.eye.zoom_at([w / 2., h / 2.], by);
        cx.notify();
    }

    /// A board let go of without a decision is where it was.
    fn stop_drag(&mut self) {
        if let Some(Drag::Module { index, was, .. }) = self.drag.take() {
            if let Some(m) = self.s.modules.get_mut(index) {
                m.at = was;
            }
        }
    }

    fn mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window);
        self.commit(cx);
        self.menu = None;
        if e.button != MouseButton::Left {
            self.stop_drag();
            self.drag = Some(Drag::Pan(e.position));
            return;
        }
        let p = self.at(e.position);
        let on = layout::under(&self.s, &self.eye, p);
        self.picked = match on {
            Some(Under::Module(i) | Under::Entry(i, _) | Under::Port(i, _)) => Picked::Module(self.s.modules[i].id.clone()),
            Some(Under::Link(i)) => Picked::Link(self.s.connections[i].id.clone()),
            None => Picked::None,
        };
        let aim = match on {
            Some(Under::Entry(i, k) | Under::Port(i, k)) => lit::Aim::Entry(self.s.modules[i].id.clone(), self.s.modules[i].entries[k].reference.clone()),
            Some(Under::Link(i)) => lit::Aim::Link(self.s.connections[i].id.clone()),
            _ => lit::Aim::None,
        };
        self.point_at(aim, cx);
        self.drag = match on {
            Some(Under::Port(i, k)) => Some(Drag::Link { from: (i, k), to: p }),
            Some(Under::Module(i) | Under::Entry(i, _)) => {
                let (at, w) = (self.s.modules[i].at, self.eye.from(p));
                Some(Drag::Module { index: i, grab: [w[0] - at[0], w[1] - at[1]], was: at })
            }
            Some(Under::Link(_)) => None,
            None => Some(Drag::Pan(e.position)),
        };
        if e.click_count == 2 {
            self.stop_drag();
            match on {
                Some(Under::Module(i) | Under::Entry(i, _)) => {
                    let rel = self.s.modules[i].pcb.clone();
                    self.open_file(&rel, "board", true, cx);
                }
                Some(Under::Link(i)) => {
                    let id = self.s.connections[i].id.clone();
                    self.open_pins(Some(&id), cx);
                }
                _ => {}
            }
        }
        cx.notify();
    }

    fn mouse_move(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let (p, eye) = (self.at(e.position), self.eye);
        match &mut self.drag {
            None => return,
            Some(Drag::Pan(last)) => {
                let d = e.position - *last;
                *last = e.position;
                self.eye.pan[0] += f32::from(d.x) as f64;
                self.eye.pan[1] += f32::from(d.y) as f64;
                self.fitted = false;
            }
            Some(Drag::Link { to, .. }) => *to = p,
            Some(Drag::Module { index, grab, .. }) => {
                let w = eye.from(p);
                // Half millimetres, as in KiCad.
                self.s.modules[*index].at = [0, 1].map(|k| ((w[k] - grab[k]) * 2.).round() / 2.);
                self.fitted = false;
            }
        }
        cx.notify();
    }

    fn mouse_up(&mut self, e: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        match self.drag.take() {
            Some(Drag::Module { index, was, .. }) if self.s.modules[index].at != was => {
                let (next, mut before) = (self.s.clone(), self.s.clone());
                before.modules[index].at = was;
                self.put(next, before, cx);
            }
            Some(Drag::Link { from, .. }) => {
                let to = match layout::under(&self.s, &self.eye, self.at(e.position)) {
                    Some(Under::Port(i, k) | Under::Entry(i, k)) if (i, k) != from => Some((i, k)),
                    _ => None,
                };
                if to.is_some() {
                    self.start_joining(Some(from), to, cx);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    fn scroll(&mut self, e: &ScrollWheelEvent, _: &mut Window, cx: &mut Context<Self>) {
        let d = e.delta.pixel_delta(px(40.));
        self.fitted = false;
        self.eye.zoom_at(self.at(e.position), (f32::from(d.y) as f64 * 0.005).exp());
        cx.notify();
    }

    fn close_panel(&mut self, cx: &mut Context<Self>) {
        self.typing = None;
        self.menu = None;
        // Why a name was refused is of no use once no name is asked for.
        if matches!(self.panels.pop(), Some(Panel::SaveAs(_))) && self.message.as_ref().is_some_and(|m| m.0) {
            self.message = None;
        }
        self.point(cx);
        cx.notify();
    }

    fn typed(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let Some((f, text)) = &mut self.typing else { return };
        match k.key.as_str() {
            "enter" if *f == Field::NewLabel => self.join(cx),
            "enter" if *f == Field::SavePath => self.save_as_typed(cx),
            "enter" | "tab" => {
                // Tab goes down the column, as in a table.
                let next = match *f {
                    Field::ToPin(i, n) => Some((true, (i, n))),
                    Field::SystemNet(i, n) => Some((false, (i, n))),
                    _ => None,
                };
                self.commit(cx);
                let (Some((pin, at)), "tab") = (next, k.key.as_str()) else { return };
                let filter = self.pins().map_or(0, |p| p.filter);
                let rows = self.rows(filter);
                let here = rows.iter().position(|r| *r == at);
                if let Some(&(i, n)) = here.and_then(|h| rows.get(h + 1)) {
                    self.begin(if pin { Field::ToPin(i, n) } else { Field::SystemNet(i, n) }, cx);
                }
            }
            "escape" => self.typing = None,
            key => match text.key(key, k.modifiers.secondary(), k.modifiers.shift, k.key_char.as_deref().filter(|_| !k.modifiers.secondary())) {
                Some(Clip::Copy(t)) => cx.write_to_clipboard(ClipboardItem::new_string(t)),
                Some(Clip::Paste) => {
                    if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        text.insert(&t);
                    }
                }
                None => {}
            },
        }
        cx.notify();
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.typing.is_some() {
            // Saving takes what is being typed along.
            if !(e.keystroke.modifiers.secondary() && e.keystroke.key == "s") {
                self.typed(e, cx);
                return cx.stop_propagation();
            }
        }
        let k = &e.keystroke;
        let (ctrl, shift) = (k.modifiers.secondary(), k.modifiers.shift);
        if k.modifiers.alt {
            return;
        }
        let panel = !self.panels.is_empty();
        match (ctrl, k.key.as_str()) {
            (true, "s") if !shift => drop(self.save(cx)),
            (true, "s") if !panel => self.ask_save_as(cx),
            (true, "z") if shift => self.redo(cx),
            (true, "z") => self.undo(cx),
            (true, "y") => self.redo(cx),
            (false, "escape") if self.menu.is_some() => self.menu = None,
            (false, "escape") if panel => self.close_panel(cx),
            (false, "enter") if panel => match self.panels.last() {
                Some(Panel::Join(_)) => self.join(cx),
                Some(Panel::Changes(_)) => self.apply_changes(cx),
                Some(Panel::SaveAs(_)) => self.save_as_typed(cx),
                _ => {}
            },
            (false, "escape") => {
                self.stop_drag();
                self.picked = Picked::None;
                self.message = None;
                self.point_at(lit::Aim::None, cx);
            }
            _ if panel => return,
            (false, "delete" | "backspace") => self.delete(cx),
            (false, "f" | "home") => self.fit(cx),
            (_, "+" | "=") => self.zoom(1.25, cx),
            (_, "-") => self.zoom(0.8, cx),
            (false, "a") => self.add_board(window, cx),
            (false, "c") => self.start_joining(None, None, cx),
            (false, "t") => self.open_pins(None, cx),
            (false, "3") => self.open_assembly(cx),
            (false, "f8") => self.open_changes(!shift, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}
