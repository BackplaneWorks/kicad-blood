//! `KicadBloodPane`: the whole editor as one GPUI view, for the standalone window and for embedding
//! in Backplane. Keys, menus and IPC requests all end in the same methods here.
use super::align::{self, AlignOp};
use super::board_setup::{self, BoardSetup};
use super::keymap::{self, Command, Kind};
use super::library::{LibDoc, LibraryEditor, LibraryEvent};
use super::older_version::{self, OlderVersion};
use super::project::{self, ProjectManager};
use super::rotation::Pressed;
use super::schematic_dialogs::{
    self, AnnotateAction, AnnotateDialogState, SpiceSimAction,
    SpiceSimState, UpdatePcbAction, UpdatePcbDialogState,
};
use super::schematic_hierarchy::{self, HierarchyAction, HierarchyNavState};
use super::shared::{self, Shared};
use super::symbol_browser::{self, SymbolBrowserAction, SymbolBrowserState};
use super::tools::{Becomes, Helper, PutOn, Edit, GraphicKind, Plate, Keepout, LabelKind, Lead, Mirror, Mode, Mods, Picker, Start, Starts, Tools, elbow45};
use crate::canvas::{self, Rect, Scene, Viewport, XY};
use crate::editors::tune::Tuned;
use crate::editors::pair::{PairLead, PairLeg, PairStart, Two};
use crate::engine::{BoardUpdate, Child, Document, FILL_STALE, is_pad, is_sheet_field, LayerInfo, Numbering, Loose, Pivot, dimensions, Report, Unrouted, agents::{self, Claim}};
use crate::coedit::{ActorPresence, HUMAN_ACTOR_ID, actor_color_rgb};
use crate::ipc::{Address, IpcBridge, IpcClient, IpcCommand, IpcEnvelope};
use crate::theme::Theme;
use crate::ui::{self, EditorMode, ToolKind, UiAction, UiCallback, UiState};
use crate::viewer3d;
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[path = "notices.rs"]
mod notices;
#[path = "pane/actions.rs"]
mod actions;
#[path = "pane/comment.rs"]
pub mod comment;
#[path = "pane/change_footprint.rs"]
mod change_footprint;
#[path = "pane/back_annotate.rs"]
mod back_annotate;
#[path = "pane/change_symbol.rs"]
mod change_symbol;
#[path = "pane/clipboard.rs"]
mod clipboard;
#[path = "pane/new_copies.rs"]
mod new_copies;
#[path = "pane/routing.rs"]
mod routing;
pub use routing::Sort as ViaSort;
#[path = "pane/bulk.rs"]
mod bulk;
#[path = "pane/symbol_fields.rs"]
mod symbol_fields;
#[path = "pane/print.rs"]
mod print;
#[path = "pane/statistics.rs"]
mod statistics;
#[path = "pane/sync_pins.rs"]
mod sync_pins;
#[path = "pane/text_variables.rs"]
mod text_variables;
#[path = "pane/sheet_pages.rs"]
mod sheet_pages;
#[path = "pane/chosen_footprint.rs"]
mod chosen_footprint;
#[path = "pane/placing.rs"]
mod placing;
#[path = "pane/several.rs"]
mod several;
#[path = "pane/net_classes.rs"]
mod net_classes;
#[path = "pane/relabel.rs"]
mod relabel;
#[path = "pane/sheet_tools.rs"]
mod sheet_tools;
#[path = "pane/history.rs"]
mod history;
#[path = "pane/reshape.rs"]
mod reshape;
#[path = "pane/whole.rs"]
mod whole;
#[path = "pane/zones.rs"]
mod zones;
#[path = "pane/origins.rs"]
mod origins;
#[path = "pane/cross_probe.rs"]
mod cross_probe;
mod find;
#[path = "pane/live_probe.rs"]
pub mod live_probe;
#[path = "pane/tabs.rs"]
pub mod tabs;
mod replace;
mod page_settings;
#[path = "pane/transactions.rs"]
mod transactions;
mod idf;
#[path = "pane/plan.rs"]
mod plan;
#[path = "pane/review_ipc.rs"]
mod review_ipc;
#[path = "tool_options.rs"]
mod tool_options;
use tool_options::Opt;

pub struct Options {
    /// Process start, the zero of every startup timing.
    pub started: Instant,
    /// A `.kicad_pro`, `.kicad_sch` or `.kicad_pcb` to open.
    pub path: Option<PathBuf>,
    /// Unix socket to serve IPC on; in-process clients work without one.
    pub socket: Option<PathBuf>,
    /// Print each startup timing to stderr as a JSON line.
    pub timings: bool,
}

/// What stands out: items by id, and nets by `canvas::net_key`.
type Lit = (HashSet<u64>, HashSet<u64>);

/// One open document and everything the person has set on it.
struct Sheet {
    review: notices::Review,
    review_focus: Option<crate::review_focus::ReviewFocus>,
    focus_revision: u64,
    doc: Document,
    scene: Scene,
    view: Viewport,
    tools: Tools,
    layers: Vec<LayerInfo>,
    shared: Shared,
    /// Which items are zones, as they are asked about.
    zones: HashMap<u64, bool>,
    /// The selection last published, and its area, so a mouse move does not measure it again.
    held: (bool, Vec<u64>, Option<Rect>),
    /// Changed since the panels last read it.
    stale: bool,
    /// Agents may have claimed or released something since the claims were read.
    look: bool,
    /// The person knows that the file changed on disk.
    warned: bool,
    /// The revision on the canvas.
    shown: u64,
    field_sources: Option<sheet_pages::FieldSources>,
    /// Blood's copies of the regions in `shared`, by lease: the token and when, and what was claimed.
    mirrored: HashMap<u64, ((u64, Instant), Region)>,
    /// What KiCad API agents hold, and where that is.
    others: Vec<(Claim, Option<Rect>)>,
    /// What still misses connections, and the lines a carried part or a route is drawn with, for as
    /// long as they hold.
    unrouted: Vec<Unrouted>,
    carried: Option<(u64, Vec<u64>, Vec<Loose>)>,
    /// The revision and the item that the tools' figure was read from.
    figured: Option<(u64, u64)>,
    /// What the tools' ghost was drawn from.
    ghosted: Vec<Edit>,
    /// What is being pasted, with the numbers its parts will have.
    pasting: Option<Edit>,
    /// The revision and the twist that the shapes in the hand were drawn for.
    laid: Option<(u64, super::rotation::Twist)>,
    /// What a new symbol's number has to fit in with, and the sheets it was read from.
    foreseen: Option<(Vec<(PathBuf, u64)>, Option<super::tools::Numbers>)>,
    aim: Option<RouteAim>,
    /// The free ends on the sheet, as of this revision and copy of it.
    free_ends: FreeEnds,
    /// The nets being drawn, and what stood out before.
    lit: Option<(Vec<String>, Lit)>,
    /// Pads and pins a caller pointed out. Apart from the selection, so that no key edits their part.
    children: Vec<Child>,
    /// The routing plan beside the board, and what of the board it was last checked against.
    plan: crate::plan::PlanFile,
    planned: Option<plan::Planned>,
}
/// A lease's number, holder, items and area.
type Region = (u64, String, Vec<u64>, Rect);
/// How long Blood keeps a region whose owner here has gone. This side ends them itself.
const CLAIM: Duration = Duration::from_secs(600);

type RouteAim = (u64, String, XY, Vec<crate::engine::RouteTarget>);

fn nearest_target(aim: &RouteAim, head: XY) -> Option<crate::engine::RouteTarget> {
    let distance = |p: XY| (head[0] - p[0]).powi(2) + (head[1] - p[1]).powi(2);
    // Island iteration order varies. Break ties by position, then prefer the
    // widest bore at a shared endpoint so a track cannot hide a through via.
    let coord = |a: f64, b: f64| if a == b { std::cmp::Ordering::Equal } else { a.total_cmp(&b) };
    aim.3.iter().min_by(|a, b| {
        distance(a.at).total_cmp(&distance(b.at))
            .then_with(|| coord(a.at[0], b.at[0]))
            .then_with(|| coord(a.at[1], b.at[1]))
            .then_with(|| b.hole_layers.count_ones().cmp(&a.hole_layers.count_ones()))
            .then_with(|| b.layers.count_ones().cmp(&a.layers.count_ones()))
            .then_with(|| (a.layers, a.hole_layers).cmp(&(b.layers, b.hole_layers)))
    }).copied()
}

/// Which revision and which copy of a sheet, and its free ends.
type FreeEnds = Option<((u64, Option<(String, String)>), Vec<crate::engine::LooseEnd>)>;

fn nearest_first(ends: &mut [crate::engine::LooseEnd], raw: XY, at: XY) {
    let far = |p: XY, q: XY| (p[0] - q[0]).hypot(p[1] - q[1]);
    ends.sort_by(|a, b| (far(a.at, at) >= 1e-4).cmp(&(far(b.at, at) >= 1e-4)).then(far(a.at, raw).total_cmp(&far(b.at, raw))));
}

struct Pick<'a> {
    free_ends: &'a mut FreeEnds,
    aim: Option<&'a RouteAim>,
    doc: &'a mut Document,
    scene: &'a Scene,
    filter: &'a ui::SelectionFilterState,
    tolerance: f64,
    error: Option<String>,
}
impl Pick<'_> {
    fn ok<T: Default>(&mut self, result: Result<T, String>) -> T {
        result.unwrap_or_else(|e| {
            self.error = Some(e);
            T::default()
        })
    }
    fn allowed(&mut self, id: u64) -> bool {
        let kind = self.doc.kind(id);
        let (kind, locked) = self.ok(kind);
        // Teardrops are made with the pours: they have no name, and nothing to edit.
        self.error.is_none() && self.filter.allows_kind(&kind, locked) && (kind != "zone" || self.doc.uuid(id).is_ok())
    }
}
impl Pick<'_> {
    /// The free ends at `at`, or as close to `raw` as the pointer reaches: the one on the grid point first,
    /// then the nearest.
    fn ends_at(&mut self, raw: XY, at: XY) -> Vec<crate::engine::LooseEnd> {
        let now = (self.doc.revision(), self.doc.shown_copy());
        if self.free_ends.as_ref().is_none_or(|f| f.0 != now) {
            let found = self.doc.free_ends();
            *self.free_ends = Some((now, self.ok(found)));
        }
        let far = |p: XY, q: XY| (p[0] - q[0]).hypot(p[1] - q[1]);
        let near = |e: &&crate::engine::LooseEnd| far(e.at, at) < 1e-4 || far(e.at, raw) <= self.tolerance;
        let mut found: Vec<_> = self.free_ends.iter().flat_map(|f| &f.1).filter(near).cloned().collect();
        nearest_first(&mut found, raw, at);
        found
    }
    /// The free end a click here would start from.
    fn start_at(&mut self, raw: XY, at: XY) -> Option<(XY, Starts)> {
        let ends = self.ends_at(raw, at);
        // Only near one is it worth asking what lies under the pointer.
        let item = if ends.is_empty() { None } else { self.hit(raw) }?;
        self.loose_end(item, raw, at)
    }
}
impl Picker for Pick<'_> {
    fn loose_end(&mut self, item: u64, raw: XY, at: XY) -> Option<(XY, Starts)> {
        // The end of a pin goes by its symbol.
        let item = self.doc.owner(item).unwrap_or(item);
        self.ends_at(raw, at).into_iter().find(|e| e.owner == item).map(|e| (e.at, e.starts))
    }
    fn workable(&mut self, ids: Vec<u64>) -> Vec<u64> {
        let whole = self.doc.in_place_of_pins(&ids);
        self.ok(whole)
    }
    fn as_chosen(&mut self, ids: Vec<u64>) -> Vec<u64> {
        if ids.iter().any(|id| is_pad(*id)) { ids } else { self.workable(ids) }
    }
    fn hit(&mut self, at: XY) -> Option<u64> {
        // What the filter keeps out does not hide what lies under it.
        let found = self.doc.hits_seen(at, self.tolerance, self.scene);
        // As in KiCad a click takes the pad of a locked footprint, which stays where it is.
        let pads = self.filter.allows_kind("pad", false);
        self.ok(found).into_iter().find(|&id| pads && is_pad(id) || self.allowed(id))
    }
    fn within(&mut self, area: Rect, touching: bool) -> Vec<u64> {
        let pins = self.scene.pieces.iter().find(|p| !is_sheet_field(p.1)).is_some_and(|p| self.doc.kind(p.1).is_ok_and(|k| k.0.ends_with("pin")));
        within(self.scene, area, touching, pins, &mut |id| self.allowed(id))
    }
    fn route_start(&mut self, raw: XY, at: XY, layer: &str) -> Option<Start> {
        match self.doc.route_start_on(raw, Some(at), layer, self.tolerance) {
            Ok(start) => Some(start),
            Err(e) => {
                self.error = Some(e);
                None
            }
        }
    }
    fn route_lead(&mut self, tools: &Tools, raw: XY, from: XY, to: XY, straight_first: bool) -> Lead {
        // Over copper of its own net it is pulled there; elsewhere it keeps to the grid.
        let r = &tools.rules;
        let sizes = [r.width, r.via_size, r.via_drill];
        let reach = self.tolerance.min(0.25);
        let layer = tools.leg_layer().to_owned();
        match self.doc.route_lead(&tools.net, &layer, sizes, from, to, raw, straight_first, tools.way, reach) {
            Ok(lead) => lead,
            Err(e) => {
                self.error = Some(e);
                Lead { points: elbow45(from, to, straight_first), ..Lead::default() }
            }
        }
    }
    fn tune_lead(&mut self, tools: &Tools, raw: XY) -> Option<Tuned> {
        match self.doc.tune_lead(raw, &tools.layer, self.tolerance, &tools.tune) {
            Ok(tuned) => tuned,
            Err(e) => {
                self.error = Some(e);
                None
            }
        }
    }
    fn pair_start(&mut self, raw: XY, layer: &str) -> Option<PairStart> {
        match self.doc.pair_start(raw, layer, self.tolerance) {
            Ok(start) => Some(start),
            Err(e) => {
                self.error = Some(e);
                None
            }
        }
    }
    fn pair_lead(&mut self, tools: &Tools, nets: &Two<String>, leg: &PairLeg, raw: XY, to: XY, vias: Option<&super::tools::Span>) -> PairLead {
        let reach = self.tolerance.min(0.25);
        match self.doc.pair_lead(nets, leg, tools.pair_sizes(), to, raw, tools.straight(), tools.way, reach, vias) {
            Ok(lead) => lead,
            Err(e) => {
                self.error = Some(e);
                PairLead::default()
            }
        }
    }
    fn check_layer_change(&mut self, tools: &Tools, next: &str, toggle: bool, span: Option<&super::tools::Span>, at: XY) -> Result<String, String> {
        let anchor = self.aim.and_then(|aim| {
            let (net, from, _) = tools.heading()?;
            if !toggle || aim.0 != self.doc.revision() || aim.1 != net || aim.2 != from {
                return None;
            }
            nearest_target(aim, at)
        });
        self.doc.check_layer_change(tools.leg_layer(), next, toggle.then_some(&tools.rules.pair), span, at, anchor)
    }
    fn via_fits(&mut self, tools: &Tools, at: XY, span: Option<&super::tools::Span>) -> bool {
        // A via dropped alone is checked where it lands.
        if tools.net.is_empty() || !tools.busy() {
            return true;
        }
        let r = &tools.rules;
        let fits = self.doc.via_fits(&tools.net, at, [r.width, r.via_size, r.via_drill], span);
        self.ok(fits)
    }
    fn stack_footing(&mut self, stack: &super::via_stacks::Stack, raw: XY, at: XY) -> Option<crate::engine::via_stacks::Footing> {
        self.doc.stack_footing(stack, raw, at, self.tolerance).map_err(|e| self.error = Some(e)).ok()
    }
    fn stack_fits(&mut self, net: &str, stack: &super::via_stacks::Stack, steps: usize) -> bool {
        let fits = self.doc.stack_fits(net, stack, steps);
        self.ok(fits)
    }
    fn whole(&mut self, ids: Vec<u64>) -> Vec<u64> {
        match self.doc.whole_stacks(&ids) {
            Ok(all) => all,
            Err(e) => {
                self.error = Some(e);
                ids
            }
        }
    }
    fn reach(&self) -> f64 {
        self.tolerance
    }
    fn refuse(&mut self, why: &str) {
        self.error = Some(why.into());
    }
    fn connects(&mut self, at: XY) -> bool {
        let found = self.doc.connects(at);
        self.ok(found)
    }
}

/// Ids whose combined visible outline lies in `area`, or overlaps it when `touching`.
fn overlap(a: Rect, b: Rect) -> bool {
    a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3]
}

/// `allowed` has the last word. As in KiCad the texts of a footprint do not count for where it is, and are
/// taken by themselves when it is not. Pads do count, and are taken when there is nothing else, from the top.
///
/// `pins`: the pieces that are no fields of a schematic are pins, which are only taken when there is nothing else.
fn within(scene: &Scene, area: Rect, touching: bool, pins: bool, allowed: &mut dyn FnMut(u64) -> bool) -> Vec<u64> {
    let grow = |a: &mut Option<Rect>, b: Rect| *a = Some(a.map_or(b, |a| shared::union(a, b)));
    // What an item has by itself, and with its pieces.
    let mut boxes: HashMap<u64, [Option<Rect>; 2]> = HashMap::new();
    // A pin is inside when its line is, whatever its name and number do.
    let lines = pins && !touching;
    let mut parts: HashMap<u64, (u64, [Option<Rect>; 2])> = HashMap::new();
    let mut next = scene.pieces.iter().peekable();
    for (i, item) in scene.items().iter().enumerate() {
        while next.next_if(|p| (p.0 as usize) < i).is_some() {}
        let piece = next.peek().filter(|p| p.0 as usize == i).map(|p| p.1);
        if !scene.shows(i) {
            continue;
        }
        let b = item.bounds();
        let all = boxes.entry(item.id).or_default();
        grow(&mut all[1], b);
        match piece {
            Some(piece) => {
                if is_pad(piece) {
                    grow(&mut all[0], b);
                }
                let part = &mut parts.entry(piece).or_insert((item.id, [None; 2])).1;
                grow(&mut part[1], b);
                if !lines || is_sheet_field(piece) || !item.shape.is_text() {
                    grow(&mut part[0], b);
                }
            }
            None => grow(&mut all[0], b),
        }
    }
    let [x, y, r, b] = area;
    let holds = |i: Option<Rect>| i.is_some_and(|i| if touching { i[0] <= r && i[2] >= x && i[1] <= b && i[3] >= y } else { i[0] >= x && i[1] >= y && i[2] <= r && i[3] <= b });
    let mut ids: Vec<u64> = boxes.into_iter().filter(|(id, [own, all])| holds(own.or(*all)) && allowed(*id)).map(|(id, _)| id).collect();
    let (pads, parts): (Vec<_>, Vec<_>) = parts.into_iter().partition(|p| is_pad(p.0));
    let texts: Vec<u64> = parts.into_iter().filter(|(id, (owner, [own, all]))| holds(own.or(*all)) && !ids.contains(owner) && allowed(*id)).map(|(id, _)| id).collect();
    let (fields, texts): (Vec<u64>, Vec<u64>) = texts.into_iter().partition(|id| is_sheet_field(*id));
    ids.extend(fields);
    if !pins || ids.is_empty() {
        ids.extend(texts);
    }
    if ids.is_empty() {
        ids.extend(pads.into_iter().filter(|(id, (_, [own, _]))| holds(*own) && allowed(*id)).map(|p| p.0));
    }
    ids.sort_unstable();
    ids
}

/// What the reading thread hands over.
type Read = (Document, Scene, Vec<LayerInfo>, Vec<Unrouted>, Option<canvas::Prepared>);

impl Sheet {
    /// All copper of the board, from the front.
    fn copper(&self) -> Vec<String> {
        let mut all: Vec<String> = self.layers.iter().filter(|l| l.copper).map(|l| l.name.clone()).collect();
        all.sort_by_key(|l| if l == FRONT { 0 } else { l.trim_start_matches("In").trim_end_matches(".Cu").parse().unwrap_or(usize::MAX) });
        all
    }
    /// The part of opening that runs off the UI thread.
    /// With the canvas's `frame` it also builds the picture, so the first frame shows all of it.
    fn load(path: &Path, frame: Option<Rect>) -> Result<Read, String> {
        let mut doc = Document::open_shared(path)?;
        let scene = doc.scene()?;
        let layers = doc.layers()?;
        // The missing connections take as long as the picture, so both are worked out at once.
        let (unrouted, picture) = std::thread::scope(|scope| {
            let picture = scope.spawn(|| frame.map(|frame| canvas::prepare(&scene, frame)));
            (doc.unrouted(), picture.join())
        });
        let (unrouted, picture) = (unrouted?, picture.map_err(|_| "Drawing the file failed unexpectedly")?);
        Ok((doc, scene, layers, unrouted, picture))
    }
    fn new((doc, scene, layers, unrouted, picture): Read) -> Self {
        let shown = doc.revision();
        let mut view = Viewport::default();
        view.fit(scene.bounds());
        if let Some(picture) = picture {
            view.adopt(picture);
        }
        let mut sheet = Self { unrouted, carried: None, figured: None, ghosted: vec![], pasting: None, laid: None, foreseen: None, aim: None, free_ends: None, lit: None, review_focus: None, focus_revision: 0, review: notices::Review::default(), doc, scene, view, tools: Tools::default(), layers, shared: Shared::default(), zones: HashMap::new(), held: Default::default(), stale: true, warned: false, look: true, shown, field_sources: None, mirrored: HashMap::new(), others: vec![], children: vec![], plan: Default::default(), planned: None };
        if sheet.doc.path().extension().is_some_and(|e| e == "kicad_sch") {
            sheet.tools.layer = super::tools::NOTES.into();
            sheet.tools.graphic_width = 0.;
        }
        sheet.show_unrouted(Default::default());
        sheet.show_origins();
        sheet
    }
    /// Fresh geometry from the engine under the same camera, selection and visibility.
    fn refresh(&mut self) -> Result<(), String> {
        self.shown = self.doc.revision();
        self.scene.refresh_from(self.doc.scene()?);
        self.unrouted = self.doc.unrouted()?;
        self.layers = self.doc.layers()?;
        self.show_origins();
        self.show_unrouted(Default::default());
        self.stale = true;
        // A variable of the project can have changed what a label is called.
        self.free_ends = None;
        let live: std::collections::HashSet<u64> = self.scene.items().iter().map(|i| i.id).chain(self.scene.pieces.iter().map(|p| p.1)).collect();
        self.tools.selection.retain(|id| live.contains(id));
        let doc = &mut self.doc;
        self.children = self.children.drain(..).filter_map(|c| doc.child(&c.address).ok()).collect();
        self.refresh_review_focus()
    }
    /// The layers for the panel beside the canvas.
    fn layer_entries(&self) -> Vec<ui::LayerEntry> {
        self
            .layers
            .iter()
            .map(|l| {
                let mut entry =
                    ui::LayerEntry::new(&l.name, l.copper, l.name.starts_with("F."), l.name.starts_with("B."));
                entry.color = l.color >> 8;
                entry.visible = !self.scene.hidden.contains(&l.id);
                entry
            })
            .collect()
    }
    /// Take in what agents did through the KiCad API. True when the canvas changed.
    fn catch_up(&mut self) -> Result<bool, String> {
        let news = self.doc.take_news();
        let changed = self.doc.take_redrawn() | (self.doc.revision() != self.shown);
        if changed {
            self.refresh()?;
        }
        for c in news.into_iter().filter(|c| !c.actor.is_empty()) {
            let op = if c.redo { "redo" } else if c.undo { "undo" } else if c.label.is_empty() { "edit" } else { &c.label };
            self.shared.record(&c.actor, op, c.ids);
            self.shared.mark(&c.actor, c.area);
        }
        self.receive_focus()?;
        Ok(changed)
    }
    /// Keep Blood's claims equal to the regions held here, so that KiCad API agents respect them
    /// and the other way round. An agent refused there loses its region here. Gives the agents
    /// the person took over.
    fn mirror(&mut self) -> (Vec<String>, Result<(), String>) {
        if !self.doc.served() {
            return (vec![], Ok(()));
        }
        let wanted: Vec<_> = self
            .shared
            .claims()
            .map(|l| (l.lease_id, l.actor_id.clone(), l.item_ids.clone(), l.bbox_mm))
            .collect();
        let gone: Vec<u64> = self.mirrored.keys().copied().collect();
        for id in gone {
            let (token, same) = &self.mirrored[&id];
            if wanted.contains(same) && token.1.elapsed() < CLAIM / 2 {
                continue;
            }
            let (token, actor) = (token.0, same.1.clone());
            // It may have been taken over already.
            let _ = self.doc.release(Some(actor.as_str()).filter(|a| *a != HUMAN_ACTOR_ID), token);
            self.mirrored.remove(&id);
        }
        let (mut taken, mut refused) = (vec![], Ok(()));
        for one in wanted {
            let (id, actor, ids, area) = &one;
            if self.mirrored.contains_key(id) {
                continue;
            }
            let who = Some(actor.as_str()).filter(|a| *a != HUMAN_ACTOR_ID);
            let ids: Vec<u64> = ids.iter().copied().filter(|&i| self.doc.uuid(i).is_ok()).collect();
            let areas: Vec<Rect> = Some(*area).filter(|a| a.iter().all(|v| v.is_finite())).into_iter().collect();
            if ids.is_empty() && areas.is_empty() {
                continue;
            }
            match self.doc.claim(who, &ids, &areas, CLAIM.as_millis() as u64) {
                Ok(token) => {
                    if who.is_none() {
                        let names: Vec<String> = ids.iter().filter_map(|&i| self.doc.uuid(i).ok()).collect();
                        let hit = |(c, _): &(Claim, Option<Rect>)| {
                            c.uuids.iter().any(|u| names.contains(u))
                                || c.areas.iter().any(|a| areas.iter().any(|b| overlap(*a, *b)))
                        };
                        let (lost, kept) = std::mem::take(&mut self.others).into_iter().partition(hit);
                        self.others = kept;
                        let lost: Vec<(Claim, Option<Rect>)> = lost;
                        self.doc.forget_claims(&lost.iter().map(|l| l.0.token).collect::<Vec<_>>());
                        taken.extend(lost.into_iter().map(|l| l.0.actor));
                    }
                    self.mirrored.insert(*id, ((token, Instant::now()), one));
                }
                Err(e) if who.is_some() => {
                    self.shared.coedit.leases.remove(id);
                    refused = Err(e);
                }
                Err(e) => refused = Err(e),
            }
        }
        (taken, refused)
    }
    /// The regions KiCad API agents hold.
    fn see_claims(&mut self) {
        let own: Vec<u64> = self.mirrored.values().map(|m| m.0.0).collect();
        let claims = self.doc.claims().into_iter().filter(|c| !c.human && !own.contains(&c.token));
        self.others = claims.collect::<Vec<_>>().into_iter().map(|c| {
            let ids: Vec<u64> = c.uuids.iter().filter_map(|u| self.doc.find(u).ok()).collect();
            let area = c.areas.iter().copied().chain(self.bounds_of(&ids)).reduce(shared::union);
            (c, area)
        }).collect();
    }
    fn others_presence(&mut self) -> Vec<canvas::Presence> {
        let now = Instant::now();
        self.others.retain(|(c, _)| c.expires > now);
        let color = |c: &Claim| actor_color_rgb(&c.actor) << 8 | 0xff;
        self.others
            .iter()
            .filter_map(|(c, area)| {
                Some(canvas::Presence { actor: c.actor.clone(), bounds: (*area)?, color: color(c), active: true })
            })
            .collect()
    }
    /// The items a caller names, all of them or an error.
    fn resolve(&mut self, named: Vec<Address>) -> Result<Vec<u64>, String> {
        named
            .into_iter()
            .map(|a| match a {
                // Asking for its kind is how an unknown number is caught.
                Address::Id(id) => self.doc.kind(id).map(|_| id),
                Address::Name(name) => self.doc.find(&name),
            })
            .collect()
    }
    /// Select what a caller names, all of it or nothing. A pad or pin is outlined and its part left alone.
    fn select(&mut self, named: Vec<Address>) -> Result<(), String> {
        let (mut ids, mut children) = (Vec::new(), Vec::new());
        for a in named {
            match self.resolve(vec![a.clone()]) {
                Ok(id) => ids.extend(id),
                Err(e) => match &a {
                    Address::Name(name) => children.push(self.doc.child(name).map_err(|_| e)?),
                    Address::Id(_) => return Err(e),
                },
            }
        }
        self.tools.choose(&ids);
        self.children = children;
        Ok(())
    }
    /// The same items by UUID, which outlive this session; null for one that has none.
    fn uuids(&self, ids: &[u64]) -> Vec<Option<String>> {
        ids.iter().map(|&id| self.doc.uuid(id).ok()).collect()
    }
    fn zone(&mut self, id: u64) -> bool {
        let doc = &mut self.doc;
        *self.zones.entry(id).or_insert_with(|| doc.kind(id).is_ok_and(|k| k.0 == "zone"))
    }
    /// Where these items are, for keeping out of each other's way. A pour can span the board while
    /// others work inside it, so zones are guarded by id and add no area.
    fn bounds_of(&mut self, ids: &[u64]) -> Option<Rect> {
        let ids: std::collections::HashSet<u64> = ids.iter().copied().filter(|&id| !self.zone(id)).collect();
        if ids.is_empty() {
            return None;
        }
        self.scene.among(&ids).map(|(_, i)| i.bounds()).reduce(shared::union)
    }
    /// The items an edit changes and the area it covers.
    fn reach(&mut self, edit: &Edit) -> (Vec<u64>, Option<Rect>) {
        let ids = shared::touches(edit).0;
        let area = shared::area(edit, self.bounds_of(&ids));
        (ids, area)
    }
    /// Tell the others what the person holds or is drawing.
    fn publish(&mut self) -> Option<String> {
        let editing = self.tools.busy() && !self.tools.selecting();
        let ids: Vec<u64> = self.tools.selection.iter().copied().collect();
        if (editing, &ids) != (self.held.0, &self.held.1) || self.stale {
            self.held = (editing, ids.clone(), self.bounds_of(&ids));
        }
        let mut area = self.held.2;
        // What is being drawn, or where a carried part would land.
        if editing && (area.is_some() || ids.is_empty()) {
            area = self.scene.overlay.iter().map(|i| i.bounds()).reduce(shared::union).or(area);
        }
        let held = area.is_some() || !ids.is_empty();
        let taken = self.shared.person(held.then(|| (area.unwrap_or(shared::NOWHERE), ids)), editing);
        let (also, refused) = self.mirror();
        if let Err(e) = refused {
            eprintln!("A region could not be claimed: {e}");
        }
        self.scene.presence = self.shared.presence();
        let others = self.others_presence();
        self.scene.presence.extend(others);
        taken.into_iter().map(|t| t.displaced_actor_id).chain(also).chain(self.doc.take_displaced()).next()
    }
    /// Has what is dragged on a board follow the cursor.
    fn drag_along(&mut self) -> Result<(), String> {
        if let Some((ids, at, free)) = self.tools.to_hold() {
            let held = self.doc.hold_track(&ids, at, free, self.tools.alone).and_then(|h| if free && h.is_none() { Err("Only one track or via at a time is dragged at a free angle".into()) } else { Ok(h) });
            // Footprints, and vias and tracks together.
            let held = match held {
                Ok(None) if self.tools.drags() => self.doc.hold_block(&ids, at),
                held => held,
            };
            // What cannot be dragged with its tracks is not torn off them either.
            match held {
                Ok(held) => {
                    let stays = held.as_ref().map_or(0, |h| h.stays());
                    self.tools.take_hold(held);
                    if stays > 0 {
                        return Err(format!("{} there: both ends are held", if stays == 1 { "A selected curve stays".into() } else { format!("{stays} selected curves stay") }));
                    }
                }
                Err(why) => {
                    self.tools.let_go();
                    return Err(why);
                }
            }
        }
        if let Some(held) = self.tools.has_hold() {
            let lead = self.doc.drag_lead(held, self.tools.at(), self.tools.way)?;
            self.tools.led(lead);
        }
        Ok(())
    }
    fn picking<'a>(&'a mut self, filter: &'a ui::SelectionFilterState) -> (&'a mut Tools, Pick<'a>) {
        let tolerance = 5. / self.view.px_per_mm();
        (&mut self.tools, Pick { free_ends: &mut self.free_ends, aim: self.aim.as_ref(), doc: &mut self.doc, scene: &self.scene, filter, tolerance, error: None })
    }
    /// What these turn about, or mirror at.
    fn pivot(&mut self, ids: &[u64], turn: bool) -> Result<Option<XY>, String> {
        Ok(match self.doc.pivot(ids, turn)? {
            Pivot::At(p) => Some(p),
            Pivot::Near(p) => Some(self.view.snap_to(p, 0.5)),
            Pivot::Middle(ids, part) => {
                self.scene.bounds_of(&ids).map(|[x, y, r, b]| self.view.snap_to([(x + r) / 2., (y + b) / 2.], part))
            }
        })
    }
    /// Highlight a net; its name again, or `None`, clears it.
    fn highlight(&mut self, net: Option<&str>) -> Result<(), String> {
        match net {
            Some(net) => {
                let lit = self.lit_by(&[net.to_owned()])?;
                self.light(lit);
            }
            None => self.light(Default::default()),
        }
        Ok(())
    }
    /// While a track is drawn its own net stands out, and this waits.
    fn light(&mut self, lit: Lit) {
        match &mut self.lit {
            Some((_, after)) => *after = lit,
            None => (self.scene.highlighted, self.scene.lit_nets) = lit,
        }
    }
    /// What stands out for `nets`. On a board a pad does so alone, not with its whole footprint.
    fn lit_by(&mut self, nets: &[String]) -> Result<Lit, String> {
        if self.scene.nets.is_empty() {
            let mut ids = HashSet::new();
            for net in nets {
                ids.extend(self.doc.net_items(net)?);
            }
            return Ok((ids, HashSet::new()));
        }
        Ok((HashSet::new(), nets.iter().map(|n| canvas::net_key(n)).collect()))
    }
    fn color(layers: &[LayerInfo], name: &str) -> u32 {
        layers
            .iter()
            .find(|l| l.name == name)
            .map_or((crate::theme::layer_color_u32(name) << 8) | 0xff, |l| l.color)
    }
    /// The missing connections, without those that end on something being carried.
    fn show_unrouted(&mut self, moving: HashSet<[u64; 2]>) {
        let still = |line: &&[XY; 2]| moving.is_empty() || !line.iter().any(|p| moving.contains(&p.map(f64::to_bits)));
        self.scene.airwires = self.unrouted.iter().flat_map(|u| u.lines.iter().filter(still).copied()).collect();
    }
    /// The nets being drawn stand out until they are done. Then what stood out before does again.
    fn light_drawn_nets(&mut self) -> Result<(), String> {
        let nets: Vec<String> = self.tools.drawing().into_iter().map(str::to_owned).collect();
        if self.lit.as_ref().map_or(nets.is_empty(), |l| l.0 == nets) {
            return Ok(());
        }
        let before = self.lit.take().map_or_else(|| (self.scene.highlighted.clone(), self.scene.lit_nets.clone()), |l| l.1);
        if nets.is_empty() {
            (self.scene.highlighted, self.scene.lit_nets) = before;
            return Ok(());
        }
        (self.scene.highlighted, self.scene.lit_nets) = self.lit_by(&nets)?;
        self.lit = Some((nets, before));
        Ok(())
    }
    /// Where the carried items connect, and what the drawn track still has to reach.
    fn show_guides(&mut self) -> Result<(), String> {
        self.scene.guides.clear();
        self.light_drawn_nets()?;
        let (revision, far) = (self.doc.revision(), |a: XY, b: XY| (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2));
        if self.tools.carried().is_some() {
            if !self.carried.as_ref().is_some_and(|c| c.0 == revision && c.1.iter().eq(&self.tools.selection)) {
                let ids: Vec<u64> = self.tools.selection.iter().copied().collect();
                let loose = self.doc.loose(&ids)?;
                self.show_unrouted(loose.iter().flat_map(|l| &l.here).map(|p| p.map(f64::to_bits)).collect());
                self.carried = Some((revision, ids, loose));
            }
            for l in self.carried.iter().flat_map(|c| &c.2) {
                let here = l.here.iter().map(|p| self.tools.lands(*p));
                let nearest = here.flat_map(|a| l.there.iter().map(move |&b| (far(a, b), [a, b]))).min_by(|a, b| a.0.total_cmp(&b.0));
                self.scene.guides.extend(nearest.map(|n| n.1));
            }
        } else if self.carried.take().is_some() {
            self.show_unrouted(Default::default());
        }
        match self.tools.heading() {
            Some((net, from, head)) => {
                if !self.aim.as_ref().is_some_and(|a| a.0 == revision && a.1 == net && a.2 == from) {
                    self.aim = Some((revision, net.into(), from, self.doc.route_targets(net, from)?));
                }
                let nearest = self.aim.as_ref().and_then(|a| nearest_target(a, head));
                self.scene.guides.extend(nearest.map(|p| [head, p.at]));
            }
            None => self.aim = None,
        }
        Ok(())
    }
    /// The points of the one selected item, unless it is locked.
    fn show_figure(&mut self) -> Result<(), String> {
        let one = self.tools.selection.first().copied().filter(|_| self.tools.selection.len() == 1);
        let now = one.map(|id| (self.doc.revision(), id));
        if self.figured != now {
            self.figured = now;
            let figure = match one {
                Some(id) if !self.doc.kind(id)?.1 => self.doc.figure(id)?.map(|f| (id, f)),
                _ => None,
            };
            self.tools.set_figure(figure);
        }
        Ok(())
    }
    fn show_tools(&mut self) -> Result<(), String> {
        self.show_figure()?;
        self.show_ghost();
        let layers = &self.layers;
        self.scene.selected = self.tools.selection.iter().copied().collect();
        self.scene.overlay =
            self.tools.preview(&self.scene, self.view.px_per_mm(), &|name| Self::color(layers, name));
        let gap = 2. / self.view.px_per_mm();
        self.scene.overlay.extend(self.children.iter().map(|c| {
            let [x, y, r, b] = [c.bounds[0] - gap, c.bounds[1] - gap, c.bounds[2] + gap, c.bounds[3] + gap];
            let outline = canvas::Shape::Polygon([[x, y], [r, y], [r, b], [x, b]].into(), gap);
            canvas::Item { id: 0, layer: 0, color: CHILD, shape: outline }
        }));
        self.show_guides()
    }
}

/// The outline around a pad or pin a caller pointed out.
const CHILD: u32 = 0xffe066ff;

/// What the one-line prompt is collecting.
#[derive(Clone, Debug, PartialEq)]
enum Ask {
    Label(LabelKind),
    SheetName,
    SheetFile { name: String },
    /// The labels inside the sheet that have no pin yet, with their shapes.
    SheetPin { inside: Vec<(String, String)> },
    /// The pattern of nets that get a class, out of all of these.
    ClassNets { nets: Vec<String> },
    ClassName { pattern: String },
    /// One of the nets in the bus at `at`.
    Unfold { at: XY, nets: Vec<String> },
    /// The pin whose place, or whose label, `from` gets, out of all these.
    SwapPin { from: crate::engine::Swappable, with: Vec<(String, crate::engine::Swappable)>, labels: bool },
    Text,
    /// The file of a picture, when there is no file chooser to ask.
    Picture,
    Part,
    /// Another footprint for these parts, which go by `names`.
    Footprint { names: String },
    SaveAs,
    /// The page of this copy of a sheet.
    SheetPage { instance: String, name: String },
    Find,
    /// All the text there is to replace in.
    Replace(Vec<replace::Line>),
    With { old: String, lines: Vec<replace::Line> },
    /// The item's editable properties, and which one is showing. Tab moves on.
    Property { id: u64, fields: Vec<(String, String)>, index: usize },
    /// A setting of the tool in hand.
    Option(Opt),
    /// What a corridor or plane just drawn is for, and a note on the routing plan.
    PlanNets { layer: String, path: Vec<XY> },
    PlanNet { layer: String, outline: Vec<XY> },
    PlanNote { layer: String, at: XY, target: String },
    PlanSplit { id: String },
    /// How large the corners become.
    Corner(super::tools::Corner),
    /// The layer a via goes to, from where the cursor was: as pointed at, and on the grid.
    ViaTo { sort: routing::Sort, raw: XY, at: XY },
    /// The preset of a microvia stack to place, or for the end of a track as `ViaTo`.
    Stack { routed: Option<(XY, XY)> },
    /// How near counts, or how far around.
    Mend(super::tools::Mend),
}
struct Prompt {
    ask: Ask,
    value: String,
    /// What it can be, when that is known: nets, layers.
    choices: Vec<String>,
    /// Typing narrows the choices; the value it opened with does not.
    typed: bool,
    /// The choice reached with the arrow keys.
    at: Option<usize>,
}
impl Prompt {
    /// Whether the choices are nets of the board, which are shown as they are read.
    fn of_nets(&self) -> bool {
        !self.choices.is_empty() && match &self.ask {
            Ask::Option(Opt::Net) | Ask::PlanNet { .. } | Ask::PlanNets { .. } | Ask::PlanSplit { .. } => true,
            Ask::Property { fields, index, .. } => fields[*index].0 == "Net",
            _ => false,
        }
    }
    fn said(&self, text: &str) -> String {
        if self.of_nets() { crate::engine::net_shown(text) } else { text.to_owned() }
    }
    fn matches(&self) -> Vec<&String> {
        match &self.ask {
            Ask::Find if self.typed => return find::ranked(&self.choices, &self.value),
            Ask::Part | Ask::Footprint { .. } if self.typed => return change_footprint::named(&self.choices, &self.value),
            Ask::Replace(lines) => {
                let old = self.value.trim();
                return lines.iter().zip(&self.choices).filter(|(l, _)| l.text.contains(old)).map(|(_, c)| c).collect();
            }
            Ask::With { .. } | Ask::ClassNets { .. } => return self.choices.iter().collect(),
            _ => {}
        }
        let want = if self.typed { self.said(self.value.trim()).to_lowercase() } else { String::new() };
        self.choices.iter().filter(|c| self.said(c).to_lowercase().contains(&want)).collect()
    }
    /// The net that is typed and not there yet, offered below those that are, as in KiCad.
    fn new_net(&self) -> Option<&str> {
        let takes = match &self.ask {
            Ask::Option(Opt::Net) => true,
            Ask::Property { fields, index, .. } => fields[*index].0 == "Net",
            _ => false,
        };
        let name = self.value.trim();
        let known = || self.choices.iter().any(|c| *c == name || crate::engine::net_shown(c) == name);
        (takes && self.typed && !name.is_empty() && !known()).then_some(name)
    }
    /// Whether Enter makes a new net.
    fn makes_net(&self) -> bool {
        self.new_net().is_some() && self.choice() == Some(self.matches().len())
    }
    /// The choice Enter takes. Emptied, it means none at all.
    fn choice(&self) -> Option<usize> {
        if matches!(self.ask, Ask::Replace(_) | Ask::With { .. } | Ask::ClassNets { .. }) {
            return None;
        }
        let value = self.value.trim();
        let found = self.matches();
        let rows = found.len() + usize::from(self.new_net().is_some());
        self.at.filter(|&i| i < rows).or_else(|| found.iter().position(|c| *c == value)).or_else(|| found.iter().position(|c| self.said(c) == self.said(value))).or_else(|| {
            // A figure is meant as it is typed, whatever it is the beginning of.
            let figure = matches!(&self.ask, Ask::Option(o) if o.is_size());
            (self.typed && !figure && !value.is_empty() && rows > 0).then_some(0)
        })
    }
    fn answer(&self) -> String {
        self.choice().and_then(|i| self.matches().get(i).map(|c| c.to_string())).unwrap_or_else(|| self.value.trim().to_string())
    }
    /// What would become of each text, as the new one is typed.
    fn preview(&mut self) {
        if let Ask::ClassNets { nets } = &self.ask {
            self.choices = net_classes::matching(nets, self.value.trim());
        }
        if let Ask::With { old, lines } = &self.ask {
            let new = self.value.trim();
            self.choices = lines.iter().map(|l| l.changed(old, new)).collect();
        }
    }
    fn step(&mut self, by: isize) {
        let n = (self.matches().len() + usize::from(self.new_net().is_some())) as isize;
        if n > 0 {
            let next = self.choice().map_or(if by > 0 { 0 } else { n - 1 }, |i| (i as isize + by).rem_euclid(n));
            self.at = Some(next as usize);
        }
    }
}

/// A staged schematic edit belongs to a file and an instance, regardless of
/// which sheet is visible when EndCommit arrives.
struct PendingEdit {
    path: PathBuf,
    instance: Option<(String, String)>,
    revision: u64,
    edit: Edit,
}

struct Transaction {
    actor: String,
    mode: EditorMode,
    /// The document it began on, which its pane may not show any more when it ends.
    on: u64,
    path: PathBuf,
    edits: usize,
    pending: Vec<PendingEdit>,
}

// Keep 360 logical pixels for the drawing after the 44 px rail. The
// inspector takes 248 px and the hierarchy another 216 px when docked.
const INSPECTOR_WIDTH: f32 = 44. + 360. + 248.;
const TREE_WIDTH: f32 = INSPECTOR_WIDTH + 216.;

pub struct KicadBloodPane {
    options: Options,
    me: WeakEntity<KicadBloodPane>,
    /// The panes beside this one, and the main one's own picture while there are any.
    group: Rc<super::split::Group>,
    own: Option<Entity<super::split::Own>>,
    tabs: tabs::Tabs,
    wanted: Option<tabs::Wanted>,
    /// A file that a view of another kind asked for: who, whether beside it, and the pane that has it.
    asked: Option<(EntityId, PathBuf, bool, Option<EntityId>)>,
    /// The state of the open files that the other panes know of.
    told: Vec<(PathBuf, (u64, u64))>,
    seen_tree: u64,
    hover: Option<u64>,
    /// Where the pointer went since the last picture, to be looked up once for the next.
    hover_at: Option<XY>,
    /// What the other panes light up.
    probed: (tabs::Shown, Option<u64>),
    probe_from: Option<(Option<EntityId>, live_probe::ProbeEvent)>,
    probe_clear: Option<live_probe::ProbeEvent>,
    focus: FocusHandle,
    theme: Theme,
    ui: UiState,
    sheets: HashMap<EditorMode, Sheet>,
    /// Other open `.kicad_sch` sheets kept alive (preserving dirty edits, undo stacks, viewports,
    /// and Blood handles) so switching or editing across a multi-sheet hierarchy never refuses.
    parked_schematics: HashMap<PathBuf, Sheet>,
    /// The symbol and footprint editors, which bring their own chrome and keys.
    libraries: HashMap<EditorMode, Entity<LibraryEditor>>,
    /// The other libraries and footprints that are open, each with a tab.
    parked_libraries: Vec<Entity<LibraryEditor>>,
    project: Entity<ProjectManager>,
    /// Give the keyboard back to the view on screen once no overlay has it.
    refocus: bool,
    /// UTF-16 length of the active IME preedit/composition string (0 when not composing).
    ime_marked_utf16: usize,
    watching_plan: bool,
    /// What the mouse is doing to the routing plan.
    plan_hand: Option<plan::Hand>,
    /// Where the mouse last was on the canvas, for a note.
    plan_at: XY,
    corners: reshape::Last,
    /// What the outset form was last given, by the names of its rows.
    outset_kept: Vec<(String, String)>,
    /// The same for Create from Selection.
    convert_kept: Vec<(String, String)>,
    editing: super::editing::Editing,
    /// The preset of the last microvia stack.
    stack_kept: String,
    /// For Repeat Last Item: what was last drawn on a sheet.
    last_made: Option<Edit>,
    viewer: Option<Entity<viewer3d::Viewer3dView>>,
    prompt: Option<Prompt>,
    found: find::Found,
    ipc: IpcBridge,
    transactions: HashMap<u64, Transaction>,
    /// Zones are being poured on another thread.
    filling: bool,
    /// A timer is waiting to clear marks and expired regions.
    expiring: bool,
    /// The canvas is behind the document.
    behind: bool,
    /// What the review banner was last filled from.
    reviewed: Option<Arc<canvas::Review>>,
    /// Another thread is reading it.
    reading: bool,
    /// The board changed since the 3D page last drew it.
    stale_3d: bool,
    studio_generation: u64,
    message: Option<String>,
    loading: Option<PathBuf>,
    /// Counts what was asked to be read: one file can be asked for twice.
    load_seq: u64,
    panning: Option<Point<Pixels>>,
    painted: bool,
    /// When the document now on its way to the screen was asked for, and its read time in ms.
    /// When a document still to be shown was asked for, its read time, and whether that was launch.
    opening: Option<(Instant, f64, bool)>,
    launching: bool,
    /// Where the canvas was last laid out, in the window.
    canvas_frame: Rc<Cell<Option<Rect>>>,
    pane_width: Rc<Cell<f32>>,
    compact_tree: bool,
    compact_inspector: bool,
    /// Multi-sheet schematic hierarchy navigation state.
    hierarchy: HierarchyNavState,
    /// Searchable Place Symbol / Place Power library browser modal.
    symbol_browser: SymbolBrowserState,
    footprints: chosen_footprint::Footprints,
    pictured: chosen_footprint::Pictured,
    /// Schematic Annotate dialog state.
    annotate_dialog: AnnotateDialogState,
    /// Interactive BOM editor modal state.
    fields: Option<symbol_fields::Table>,
    assign: Option<symbol_fields::assign::Assign>,
    variables: Option<text_variables::Variables>,
    sync_pins: Option<sync_pins::Sync>,
    printing: Option<print::Printing>,
    /// The window for a copy for an older KiCad.
    older: Option<Entity<OlderVersion>>,
    print_choice: print::Choice,
    /// The pages of the last preview, which its viewer may still read.
    print_preview: Option<tempfile::TempDir>,
    statistics: Option<statistics::Counted>,
    count_options: crate::engine::statistics::Options,
    /// The open schematic file and its sheets when the tree was last compared with them.
    seen_sheets: Option<(PathBuf, u64)>,
    /// Update PCB from Schematic (F8) & back-annotation dialog state.
    update_pcb_dialog: UpdatePcbDialogState,
    /// The sheets its list was made from.
    update_from: u64,
    back_annotation: Option<back_annotate::BackAnnotation>,
    /// SPICE simulation runner & waveform viewer modal state.
    spice_sim: SpiceSimState,
    spice_run_seq: u64,
    page_settings: Option<page_settings::Page>,
    /// The next click puts this origin.
    placing: Option<origins::Origin>,
    bulk: Option<bulk::Form>,
    board_setup: BoardSetup,
}

enum Loaded {
    Sheet(Box<Read>),
    Library(LibDoc),
}
/// What was read, and how long reading took in ms.
type Reading = std::thread::JoinHandle<(Vec<Result<(EditorMode, Loaded), String>>, f64)>;

/// A document being read on its own thread. The program starts this before the window exists, so
/// the file is ready by the time the GPU is.
pub struct Preload {
    path: PathBuf,
    paths: Vec<PathBuf>,
    asked: Instant,
    thread: Reading,
}
impl Preload {
    /// A project means its schematic and its board.
    /// `frame` is where the canvas will be, once a window has shown one.
    pub fn start(path: PathBuf, frame: Option<Rect>) -> Self {
        let paths: Vec<PathBuf> = if path.extension().is_some_and(|e| e == "kicad_pro") {
            ["kicad_sch", "kicad_pcb"].map(|e| path.with_extension(e)).into_iter().filter(|p| p.is_file()).collect()
        } else {
            vec![path.clone()]
        };
        let work = paths.clone();
        let read = move |p: &PathBuf| {
            let mode = editor_for(p)?;
            let loaded = match mode {
                EditorMode::Symbol | EditorMode::Footprint => LibDoc::open(p).map(Loaded::Library),
                _ => Sheet::load(p, frame).map(|s| Loaded::Sheet(Box::new(s))),
            };
            loaded.map(|l| (mode, l)).map_err(|e| format!("{}: {e}", p.display()))
        };
        let thread = std::thread::spawn(move || {
            if work.is_empty() {
                return (vec![Err("The project has no schematic or board".to_string())], 0.);
            }
            let began = Instant::now();
            // The board and the schematic do not wait for each other.
            let read = std::thread::scope(|scope| {
                let all: Vec<_> = work.iter().map(|p| scope.spawn(move || read(p))).collect();
                all.into_iter()
                    .map(|t| t.join().unwrap_or_else(|_| Err("Reading the file failed unexpectedly".into())))
                    .collect()
            });
            (read, began.elapsed().as_secs_f64() * 1e3)
        });
        Self { path, paths, asked: Instant::now(), thread }
    }
}

const FRONT: &str = "F.Cu";
const BACK: &str = "B.Cu";

/// An edit's name on the wire.
fn op_name(edit: &Edit) -> &'static str {
    match edit {
        Edit::Move { .. } => "move",
        Edit::Drag { .. } => "drag",
        Edit::DragTurned { .. } => "drag_turned",
        Edit::DragTrack { .. } => "drag_track",
        Edit::Rotate { .. } => "rotate",
        Edit::Flip { .. } => "flip",
        Edit::Delete { .. } => "delete",
        Edit::Duplicate { .. } => "duplicate",
        Edit::Paste { .. } => "paste",
        Edit::PlaceSymbol { .. } => "place_symbol",
        Edit::PlaceUnit { .. } => "place_unit",
        Edit::RenewFootprints { to: Some(_), .. } => "change_footprint",
        Edit::RenewFootprints { .. } => "update_footprints",
        Edit::PlaceFootprint { .. } => "place_footprint",
        Edit::Wire { .. } => "wire",
        Edit::Junction { .. } => "junction",
        Edit::NoConnect { .. } => "no_connect",
        Edit::Label { .. } => "label",
        Edit::BusEntry { .. } => "bus_entry",
        Edit::Unfold { .. } => "unfold_bus",
        Edit::ChangeText { .. } => "change_text",
        Edit::SwapPlaces { .. } => "swap",
        Edit::SwapPins { .. } => "swap_pins",
        Edit::PutOn { .. } => "pin_helper",
        Edit::SwapLabels { .. } => "swap_labels",
        Edit::Sheet { .. } => "sheet",
        Edit::SheetPin { .. } => "sheet_pin",
        Edit::SheetPins { .. } => "sheet_pins",
        Edit::DropPins { .. } => "drop_sheet_pins",
        Edit::Route { .. } => "route",
        Edit::RoutePair { .. } => "route_pair",
        Edit::Reshape { .. } => "tune_length",
        Edit::ReshapePair { .. } => "tune_pair",
        Edit::Zone { .. } => "zone",
        Edit::Graphic { .. } => "graphic",
        Edit::Text { .. } => "text",
        Edit::Plate { .. } => "text_box",
        Edit::SetProperty { .. } => "set_property",
        Edit::SetProperties { .. } => "set_properties",
        Edit::SwapLayers { .. } => "swap_layers",
        Edit::Arrange { .. } => "arrange",
        Edit::Redraw { .. } => "redraw",
        Edit::Unfill { .. } => "unfill",
        Edit::BreakTrack { .. } => "break_track",
        Edit::BreakWires { .. } => "break_wires",
        Edit::Autoplace { .. } => "autoplace_fields",
        Edit::CutCorners { .. } => "cut_corners",
        Edit::PutTogether { .. } => "put_together",
        Edit::Convert { .. } => "convert",
        Edit::Mend { .. } => "mend",
        Edit::Outset { .. } => "outset",
        Edit::Stack { .. } | Edit::StackFrom { .. } => "microvia_stack",
        Edit::MergeZones { .. } => "merge_zones",
        Edit::CutZone { .. } => "cut_zone",
        Edit::CopyZone { .. } => "copy_zone",
        Edit::CleanUp { .. } => "clean_up",
        Edit::TidyDrawings { .. } => "clean_up_graphics",
        Edit::Teardrops { .. } => "edit_teardrops",
        Edit::Pad { .. } => "edit_pad",
        Edit::Dimension { .. } => "dimension",
        Edit::Annotate => "annotate",
        Edit::FillZones => "fill_zones",
        Edit::UpdateFromSchematic { .. } => "update_from_schematic",
    }
}

/// The project file beside `path`, unless the folder has several.
fn only_project(path: &Path) -> Option<PathBuf> {
    let files = path.parent()?.read_dir().ok()?.flatten().map(|f| f.path());
    let mut projects = files.filter(|p| p.extension().is_some_and(|e| e == "kicad_pro"));
    projects.next().filter(|_| projects.next().is_none())
}
fn check_kind(mode: EditorMode) -> Option<ui::ViolationKind> {
    match mode {
        EditorMode::Schematic => Some(ui::ViolationKind::Erc),
        EditorMode::Pcb => Some(ui::ViolationKind::Drc),
        _ => None,
    }
}
fn editor_for(path: &Path) -> Result<EditorMode, String> {
    match path.extension().and_then(|e| e.to_str()) {
        Some("kicad_pcb") => Ok(EditorMode::Pcb),
        Some("kicad_sch") => Ok(EditorMode::Schematic),
        Some("kicad_sym") => Ok(EditorMode::Symbol),
        Some("kicad_mod") => Ok(EditorMode::Footprint),
        _ => Err(format!("{} is not a KiCad file this editor opens", path.display())),
    }
}

/// Whether both paths lead to the same file.
fn is_file(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

impl KicadBloodPane {
    pub fn new(options: Options, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let early = options.path.clone().map(|p| Preload::start(p, None));
        Self::preloaded(options, early, window, cx)
    }
    /// With the first document already on its way, read while the window was being made.
    pub fn preloaded(
        options: Options,
        early: Option<Preload>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let project = cx.new(ProjectManager::new);
        cx.subscribe(&project, |this, _, open: &project::Open, cx| this.open(open.0.clone(), None, cx)).detach();
        cx.subscribe(&project, |this, _, _: &project::Typing, cx| this.enter(EditorMode::Project, cx)).detach();
        cx.subscribe(&project, |this, _, _: &project::ExportOlder, cx| {
            let opened = this.open_older(cx);
            this.say(opened);
        })
        .detach();
        let focus = cx.focus_handle();
        focus.focus(window);
        let (mut ipc, mut message) = (IpcBridge::in_process(), None);
        if options.socket.is_some() {
            match IpcBridge::start(options.socket.clone()) {
                Ok(bridge) => ipc = bridge,
                Err(e) => message = Some(format!("IPC is off: {e}")),
            }
        }
        let (wake, woken) = async_channel::bounded(1);
        ipc.set_waker(Arc::new(move || {
            let _ = wake.try_send(());
        }));
        cx.spawn_in(window, async move |this, cx| {
            while woken.recv().await.is_ok() {
                if this.update_in(cx, |this, window, cx| this.serve(window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.on_focus_in(&focus, window, |this, _, cx| {
            let (group, me) = (this.group.clone(), this.me.entity_id());
            if group.active.replace(me) != me {
                App::notify(cx, group.main.entity_id());
            }
        })
        .detach();
        let me = cx.weak_entity();
        let mut pane = Self {
            group: super::split::Group::new(me.clone()),
            me,
            own: None,
            tabs: Default::default(),
            wanted: None,
            asked: None,
            told: vec![],
            seen_tree: 0,
            hover: None,
            hover_at: None,
            probed: Default::default(),
            probe_from: None,
            probe_clear: None,
            focus,
            theme: Theme::default(),
            ui: UiState::default(),
            sheets: HashMap::new(),
            parked_schematics: HashMap::new(),
            libraries: HashMap::new(),
            parked_libraries: vec![],
            project,
            refocus: false,
            ime_marked_utf16: 0,
            watching_plan: false,
            plan_hand: None,
            plan_at: [0.; 2],
            corners: reshape::Last::default(),
            outset_kept: vec![],
            convert_kept: vec![],
            editing: super::editing::Editing::kept(),
            stack_kept: String::new(),
            last_made: None,
            viewer: None,
            prompt: None,
            found: Default::default(),
            ipc,
            transactions: HashMap::new(),
            filling: false,
            expiring: false,
            behind: false,
            reviewed: None,
            reading: false,
            stale_3d: false,
            studio_generation: 0,
            message,
            loading: None,
            load_seq: 0,
            panning: None,
            painted: false,
            opening: None,
            launching: false,
            canvas_frame: Default::default(),
            pane_width: Default::default(),
            compact_tree: false,
            compact_inspector: false,
            hierarchy: HierarchyNavState::default(),
            symbol_browser: SymbolBrowserState::default(),
            footprints: Default::default(),
            pictured: Default::default(),
            annotate_dialog: AnnotateDialogState::default(),
            fields: None,
            assign: None,
            printing: None,
            older: None,
            print_choice: Default::default(),
            print_preview: None,
            statistics: None,
            count_options: Default::default(),
            variables: None,
            sync_pins: None,
            seen_sheets: None,
            update_pcb_dialog: UpdatePcbDialogState::default(),
            update_from: 0,
            back_annotation: None,
            page_settings: None,
            placing: None,
            bulk: None,
            board_setup: BoardSetup::default(),
            spice_sim: SpiceSimState::default(),
            spice_run_seq: 0,
            options,
        };
        pane.ui.status_bar.timings.t_window_ms = Some(pane.elapsed());
        pane.ui.status_bar.timings.t_ipc_ready_ms = Some(pane.elapsed());
        pane.report("window", pane.elapsed());
        if let Some((asked, path)) = early.as_ref().and_then(|e| Some((e.path.clone(), super::split::guest_file(&e.path)?))) {
            // Beside the page with all the files of the project.
            pane.ui.apply_local(&UiAction::SwitchMode(EditorMode::Project));
            pane.project.update(cx, |p, cx| p.load(asked, cx));
            pane.asked = Some((pane.id(), path, true, None));
        } else if let Some(early) = early {
            pane.launching = true;
            pane.receive(early, None, cx);
        }
        pane
    }

    /// Calls the editor directly, for a host in the same process.
    pub fn client(&self) -> IpcClient {
        self.ipc.in_process_client()
    }
    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }
    /// Documents with unsaved changes, in all panes.
    pub fn unsaved(&mut self, cx: &mut Context<Self>) -> Vec<PathBuf> {
        let mut all = self.unsaved_here(cx);
        for pane in self.other_panes() {
            all.extend(pane.update(cx, |p, cx| p.unsaved_here(cx)));
        }
        all.extend(self.group.guests().iter().filter(|g| g.unsaved(cx)).map(|g| g.path(cx)));
        let mut seen = HashSet::new();
        all.retain(|p| seen.insert(p.canonicalize().unwrap_or_else(|_| p.clone())));
        all
    }
    pub fn save_all(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        self.save_here(cx)?;
        for pane in self.other_panes() {
            pane.update(cx, |p, cx| p.save_here(cx))?;
        }
        self.group.guests().iter().try_for_each(|g| if g.unsaved(cx) { g.save(cx) } else { Ok(()) })
    }
    fn unsaved_sheets(&mut self) -> Vec<PathBuf> {
        self
            .sheets
            .values_mut()
            .chain(self.parked_schematics.values_mut())
            .filter_map(|s| {
                // It may have been saved in another pane.
                let _ = s.doc.turn();
                s.doc.dirty().then(|| s.doc.path().to_owned())
            })
            .collect()
    }
    fn unsaved_here(&mut self, cx: &App) -> Vec<PathBuf> {
        let libraries: Vec<_> = self.open_libraries().map(|l| l.read(cx)).filter(|l| l.dirty()).map(|l| l.doc.path.clone()).collect();
        self.unsaved_sheets().into_iter().chain(libraries).collect()
    }
    fn save_here(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        self.make_sheets()?;
        self.sheets
            .values_mut()
            .chain(self.parked_schematics.values_mut())
            .try_for_each(|s| {
                let _ = s.doc.turn();
                if s.doc.dirty() { s.doc.save() } else { Ok(()) }
            })?;
        self.save_libraries(None, cx)
    }
    /// Every sheet of the schematic that is open, the one on screen first.
    fn open_schematics(&mut self) -> impl Iterator<Item = &mut Sheet> {
        self.sheets.get_mut(&EditorMode::Schematic).into_iter().chain(self.parked_schematics.values_mut())
    }
    /// Unsaved changes in what is on screen. A schematic is all of its sheets.
    fn dirty(&mut self, mode: EditorMode) -> bool {
        match mode {
            EditorMode::Schematic => self.open_schematics().any(|s| s.doc.dirty()),
            _ => self.sheets.get_mut(&mode).is_some_and(|s| s.doc.dirty()),
        }
    }
    fn save(&mut self) -> Result<(), String> {
        self.sheet()?;
        if self.mode() != EditorMode::Schematic {
            return self.sheet()?.doc.save();
        }
        self.make_sheets()?;
        // One that cannot be written does not keep the others from it.
        let failed: Vec<String> = self
            .open_schematics()
            .filter_map(|s| {
                if !s.doc.dirty() {
                    return None;
                }
                let why = s.doc.save().err()?;
                Some(format!("{}: {why}", s.doc.path().file_name().unwrap_or_default().to_string_lossy()))
            })
            .collect();
        if failed.is_empty() { Ok(()) } else { Err(failed.join("; ")) }
    }
    fn unsaved_in(&mut self, mode: EditorMode) -> bool {
        self.sheets.get_mut(&mode).is_some_and(|s| s.doc.alone() && s.doc.dirty())
    }

    fn elapsed(&self) -> f64 {
        self.options.started.elapsed().as_secs_f64() * 1e3
    }
    fn report(&self, event: &str, ms: f64) {
        if self.options.timings {
            eprintln!("{}", json!({ "timing": event, "ms": ms }));
        }
    }
    fn mode(&self) -> EditorMode {
        self.ui.toolbar.mode
    }
    /// The sheet with the selection filter beside it, for picking.
    fn picked(&mut self) -> Result<(&mut Sheet, &ui::SelectionFilterState), String> {
        let mode = self.mode();
        let sheet = self.sheets.get_mut(&mode).ok_or_else(|| format!("No {} is open", mode.label()))?;
        Ok((sheet, &self.ui.selection_filter))
    }
    fn sheet(&mut self) -> Result<&mut Sheet, String> {
        let mode = self.mode();
        self.sheets.get_mut(&mode).ok_or_else(|| format!("No {} is open", mode.label()))
    }
    fn say(&mut self, result: Result<(), String>) {
        if let Err(e) = result {
            self.message = Some(e);
        }
    }

    // Documents

    /// Swap an already-open parked `.kicad_sch` into the active `EditorMode::Schematic` slot
    /// without dropping or refusing unsaved edits on the previously active sheet.
    fn activate_parked_schematic(&mut self, path: &Path) -> bool {
        if self
            .sheets
            .get(&EditorMode::Schematic)
            .is_some_and(|s| s.doc.path() == path)
        {
            // Written by someone else: it is read again when nothing is lost by it.
            if self.sheets.get_mut(&EditorMode::Schematic).is_some_and(|s| s.doc.written_elsewhere() && !s.doc.dirty()) {
                return false;
            }
            self.hierarchy.sync_open_file(path);
            return true;
        }
        let key = self
            .parked_schematics
            .keys()
            .find(|k| k.as_path() == path || k.file_name() == path.file_name() && path.parent().is_none())
            .cloned();
        let Some(key) = key else {
            return false;
        };
        // Its file was written by someone else, and nothing here is lost by reading it again.
        if self.parked_schematics.get_mut(&key).is_some_and(|s| s.doc.written_elsewhere() && !s.doc.dirty()) {
            if let Some(mut old) = self.parked_schematics.remove(&key) {
                old.doc.withdraw();
            }
            return false;
        }
        if let Some(next) = self.parked_schematics.remove(&key) {
            if let Some(prev) = self.sheets.insert(EditorMode::Schematic, next) {
                let prev_path = prev.doc.path().to_path_buf();
                self.parked_schematics.insert(prev_path, prev);
            }
            self.hierarchy.sync_open_file(path);
            return true;
        }
        false
    }

    /// Synchronously activate (or load and park the previous) `.kicad_sch` sheet for cross-probing.
    fn activate_schematic_sync(
        &mut self,
        path: &Path,
        instance_path: Option<&str>,
    ) -> Result<(), String> {
        if !self.activate_parked_schematic(path) {
            let loaded = Sheet::load(path, self.canvas_frame.get())?;
            if let Some(prev) = self.sheets.insert(EditorMode::Schematic, Sheet::new(loaded)) {
                let prev_path = prev.doc.path().to_path_buf();
                if prev_path != path {
                    self.parked_schematics.insert(prev_path, prev);
                }
            }
        }
        if let Some(inst) = instance_path {
            let _ = self.hierarchy.enter_sheet(inst);
        } else {
            self.hierarchy.sync_open_file(path);
        }
        self.follow_tab();
        Ok(())
    }

    /// Opens off the UI thread. A project opens its schematic and its board.
    pub fn open(&mut self, path: PathBuf, reply: Option<IpcEnvelope>, cx: &mut Context<Self>) {
        if path.extension().is_some_and(|e| e == "kicad_sch") && self.activate_parked_schematic(&path) {
            self.message = None;
            self.enter(EditorMode::Schematic, cx);
            if let Some(reply) = reply {
                reply.reply_ok(json!({ "path": path }));
            }
            return cx.notify();
        }
        if let Some(shown) = super::split::guest_file(&path) {
            if shown != path {
                // A project: its files are listed beside the system.
                self.message = None;
                self.project.update(cx, |p, cx| p.load(path, cx));
                self.enter(EditorMode::Project, cx);
            }
            self.asked = Some((self.id(), shown, true, None));
            return cx.notify();
        }
        if self.show_library(&path, cx) {
            self.message = None;
            if let Ok(mode) = editor_for(&path) {
                self.enter(mode, cx);
            }
            if let Some(reply) = reply {
                reply.reply_ok(json!({ "path": path }));
            }
            return cx.notify();
        }
        // The board that is open here already is only read again when someone else wrote it.
        let same = |s: &mut Sheet| is_file(s.doc.path(), &path) && (s.doc.dirty() || !s.doc.written_elsewhere());
        if editor_for(&path) == Ok(EditorMode::Pcb) && self.sheets.get_mut(&EditorMode::Pcb).is_some_and(same) {
            self.enter(EditorMode::Pcb, cx);
            if let Some(reply) = reply {
                reply.reply_ok(json!({ "path": path }));
            }
            return cx.notify();
        }
        self.receive(Preload::start(path, self.canvas_frame.get()), reply, cx);
    }
    fn receive(&mut self, early: Preload, reply: Option<IpcEnvelope>, cx: &mut Context<Self>) {
        let Preload { path, paths, asked, thread } = early;
        let modes: Vec<_> = paths.iter().filter_map(|p| editor_for(p).ok()).collect();
        // Sheets and libraries stay open beside each other, so only a board has to make room.
        let unsaved = modes
            .into_iter()
            .find(|&m| m != EditorMode::Schematic && self.unsaved_in(m));
        if let Some(mode) = unsaved {
            let e = format!("Save the open {} first", mode.label());
            self.message = Some(e.clone());
            if let Some(reply) = reply {
                reply.reply_err(e);
            }
            return cx.notify();
        }
        self.message = None;
        self.loading = Some(path.clone());
        self.load_seq += 1;
        let seq = self.load_seq;
        let project = path.with_extension("kicad_pro");
        if project.is_file() && self.project.read(cx).project().is_none_or(|p| p.file != project) {
            self.project.update(cx, |p, cx| p.load(project, cx));
        }
        let task = cx.background_executor().spawn(async move {
            thread.join().unwrap_or_else(|_| (vec![Err("Reading the file failed unexpectedly".into())], 0.))
        });
        cx.spawn(async move |this, cx| {
            let (loaded, read_ms) = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.loading.as_ref() != Some(&path) || this.load_seq != seq {
                    // A later open took over.
                    if let Some(reply) = reply {
                        reply.reply_err("Another file was opened meanwhile");
                    }
                    return;
                }
                this.loading = None;
                let mut errors = Vec::new();
                let mut last = None;
                for one in loaded {
                    match one {
                        Ok((mode, Loaded::Library(doc))) => {
                            if this.open_libraries().map(|l| l.read(cx)).any(|l| l.dirty() && is_file(&l.doc.path, &doc.path)) {
                                errors.push(format!("{} was changed here meanwhile, so it was not read again", doc.path.display()));
                                continue;
                            }
                            let editor = cx.new(|cx| LibraryEditor::new(doc, cx));
                            let theme = this.theme;
                            editor.update(cx, |l, cx| l.set_theme(theme, cx));
                            cx.subscribe(&editor, |this, _, event: &LibraryEvent, cx| {
                                match event {
                                    LibraryEvent::Created(path) => this.open(path.clone(), None, cx),
                                    LibraryEvent::Saved(path) => this.library_saved(path.clone(), cx),
                                    LibraryEvent::Changed => {}
                                }
                                this.title(cx);
                                cx.notify();
                            })
                            .detach();
                            this.add_library(mode, editor, cx);
                            last = Some(mode);
                        }
                        Ok((mode, Loaded::Sheet(loaded))) => {
                            let new_path = loaded.0.path().to_path_buf();
                            if mode == EditorMode::Schematic {
                                // Park any other open schematic sheet instead of refusing dirty edits.
                                if let Some(old) = this.sheets.remove(&EditorMode::Schematic) {
                                    let old_path = old.doc.path().to_path_buf();
                                    if old_path != new_path {
                                        this.parked_schematics.insert(old_path, old);
                                    } else {
                                        let mut old = old;
                                        old.doc.withdraw();
                                        cx.background_executor().spawn(async move { drop(old.doc) }).detach();
                                    }
                                }
                                this.parked_schematics.remove(&new_path);
                                this.sheets.insert(mode, Sheet::new(*loaded));
                            } else {
                                // An agent may have worked on it while the new one was being read.
                                if this.sheets.get_mut(&mode).is_some_and(|s| s.doc.alone() && s.doc.dirty()) {
                                    errors.push(format!("Save the open {} first: it was changed meanwhile", mode.label()));
                                    continue;
                                }
                                if let Some(old) = this.sheets.get_mut(&mode) {
                                    old.doc.withdraw();
                                }
                                if let Some(old) = this.sheets.insert(mode, Sheet::new(*loaded)) {
                                    // Freeing a large document is slow enough to miss a frame.
                                    cx.background_executor().spawn(async move { drop(old.doc) }).detach();
                                }
                            }
                            if mode == EditorMode::Pcb {
                                this.viewer = None;
                            }
                            if mode == EditorMode::Schematic {
                                if let Some(sch_sheet) = this.sheets.get(&EditorMode::Schematic) {
                                    let sch_path = sch_sheet.doc.path().to_path_buf();
                                    let already_in_tree = this
                                        .hierarchy
                                        .tree
                                        .as_ref()
                                        .is_some_and(|t| !t.find_by_file(&sch_path).is_empty());
                                    if already_in_tree {
                                        this.hierarchy.sync_open_file(&sch_path);
                                    } else {
                                        // A sheet opened by itself still belongs to its schematic.
                                        let root = std::fs::read_to_string(&sch_path).map_err(|e| e.to_string());
                                        let root = root.and_then(|t| crate::engine::root_sheet(&sch_path, &t));
                                        if root.is_ok_and(|r| this.hierarchy.load_root(&r).is_ok())
                                            && this.hierarchy.tree.as_ref().is_some_and(|t| !t.find_by_file(&sch_path).is_empty())
                                        {
                                            this.hierarchy.sync_open_file(&sch_path);
                                        } else {
                                            let _ = this.hierarchy.load_root(&sch_path);
                                        }
                                    }
                                }
                            }
                            // Findings about the document this one replaced.
                            if let Some(kind) = check_kind(mode) {
                                this.ui.forget_check(kind);
                            }
                            last = Some(mode);
                        }
                        Err(e) => errors.push(e),
                    }
                }
                if let Some(mode) = last {
                    this.enter(mode, cx);
                    this.as_wanted(cx);
                    if this.sheets.contains_key(&mode) {
                        this.opening = Some((asked, read_ms, std::mem::take(&mut this.launching)));
                    }
                }
                if last.is_none() {
                    this.ui.toolbar.project_title =
                        path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                }
                if !errors.is_empty() {
                    this.message = Some(errors.join("; "));
                }
                if last == Some(EditorMode::Pcb) {
                    this.announce_plan();
                }
                if let Some(reply) = reply {
                    if errors.is_empty() {
                        reply.reply_ok(json!({ "path": path }));
                    } else {
                        reply.reply_err(errors.join("; "));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        // Most files are up before a notice could be read, and drawing one delays them.
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(150)).await;
            let _ = this.update(cx, |this, cx| {
                if this.loading.is_some() {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn enter(&mut self, mode: EditorMode, cx: &mut Context<Self>) {
        self.prompt = None;
        self.drop_reread(cx);
        self.refocus = true;
        self.studio_generation += 1;
        if mode != EditorMode::Viewer3D {
            if let Some(viewer) = &self.viewer {
                viewer.update(cx, |v, _| v.hide());
            }
        }
        self.ui.apply_local(&UiAction::SwitchMode(mode));
        self.follow_tab();
        if let Some(kind) = check_kind(mode) {
            self.ui.show_check(kind);
        }
        self.open_partner(mode, cx);
        self.title(cx);
        if let Some(sheet) = self.sheets.get_mut(&mode) {
            self.ui.layers.layers = sheet.layer_entries();
            self.ui.layers.active_layer = sheet.tools.layer.clone();
            self.ui.layers.objects = ui::layers_panel::objects(mode == EditorMode::Pcb, sheet.scene.veiled);
            self.ui.layers.nets.clear();
            self.list_nets();
            self.count_unrouted();
        }
        if mode == EditorMode::Viewer3D {
            self.open_3d(cx);
        }
        self.sync();
    }

    /// Opens the project's schematic or board when its page is shown and nothing is open there.
    fn open_partner(&mut self, mode: EditorMode, cx: &mut Context<Self>) {
        let (other, extension) = match mode {
            EditorMode::Schematic => (EditorMode::Pcb, "kicad_sch"),
            EditorMode::Pcb => (EditorMode::Schematic, "kicad_pcb"),
            _ => return,
        };
        if self.sheets.contains_key(&mode) || self.loading.is_some() {
            return;
        }
        let Some(open) = self.sheets.get(&other).map(|s| s.doc.path().to_owned()) else { return };
        // A sub-sheet has no board of its own name. Its project does.
        let project = only_project(&open);
        let found = [Some(open), project].into_iter().flatten().map(|p| p.with_extension(extension)).find(|p| p.is_file());
        if let Some(path) = found {
            self.open(path, None, cx);
        }
    }

    /// Counting nets walks the whole board, so it waits until the Nets tab is on screen.
    fn list_nets(&mut self) {
        if self.ui.layers.tab != ui::AppearanceTab::Nets || !self.ui.layers.nets.is_empty() {
            return;
        }
        match self.sheet().and_then(|s| s.doc.nets()) {
            Ok(nets) => {
                self.ui.layers.nets =
                    nets.into_iter().map(|(name, pad_count)| ui::NetEntry { name, pad_count, color: None, unrouted: 0 }).collect();
                self.count_unrouted();
            }
            Err(e) => self.message = Some(e),
        }
    }

    fn count_unrouted(&mut self) {
        let mode = self.mode();
        let Some(sheet) = self.sheets.get(&mode) else { return };
        let open: HashMap<&str, usize> = sheet.unrouted.iter().map(|u| (u.net.as_str(), u.lines.len())).collect();
        self.ui.status_bar.unrouted = (mode == EditorMode::Pcb).then(|| open.values().sum());
        for net in &mut self.ui.layers.nets {
            net.unrouted = open.get(net.name.as_str()).copied().unwrap_or_default();
        }
        self.inspect_nets();
    }

    /// The net inspector's figures, while it is open.
    fn inspect_nets(&mut self) {
        if !self.ui.nets.is_open || self.mode() != EditorMode::Pcb {
            return;
        }
        let rows = self.sheets.get_mut(&EditorMode::Pcb).map_or(Ok(vec![]), |s| s.doc.net_rows());
        match rows {
            Ok(rows) => self.ui.nets.set_rows(rows),
            Err(e) => self.message = Some(e),
        }
    }

    /// The name and unsaved mark of what is on screen.
    fn title(&mut self, cx: &App) {
        let mode = self.mode();
        let project = self.project.read(cx).project().map(|p| p.file.clone());
        let (path, dirty) = match (self.sheets.get_mut(&mode), self.libraries.get(&mode)) {
            (Some(sheet), _) => (Some(sheet.doc.path().to_owned()), false),
            (_, Some(library)) => (Some(library.read(cx).doc.path.clone()), library.read(cx).dirty()),
            _ => (project, false),
        };
        if let Some(name) = path.as_deref().and_then(Path::file_name) {
            self.ui.toolbar.project_title = name.to_string_lossy().into_owned();
        }
        self.ui.toolbar.dirty = dirty || self.dirty(mode);
    }

    /// The board as it stands, unsaved edits included.
    fn board_3d(&mut self) -> Result<impl FnOnce() -> Result<viewer3d::Board3dSummary, String> + Send + use<>, String> {
        let sheet = self.sheets.get_mut(&EditorMode::Pcb).ok_or("No board is open")?;
        let highlight = sheet.whole_selection().first().copied()
            .and_then(|id| sheet.doc.properties(id).ok())
            .and_then(|props| props.into_iter().find(|p| p.0 == "Reference").map(|p| p.1));
        let (text, path) = (sheet.doc.text()?, sheet.doc.path().to_owned());
        Ok(move || {
            let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let mut board = viewer3d::Board3dSummary::from_text_named(&name, &text, Some(path))?;
            board.highlight = highlight;
            Ok(board)
        })
    }
    fn open_3d(&mut self, cx: &mut Context<Self>) {
        self.stale_3d = false;
        let generation = self.studio_generation;
        let read = match self.board_3d() {
            Ok(read) => read,
            Err(e) => return self.message = Some(format!("3D: {e}")),
        };
        let task = cx.background_executor().spawn(async move { read() });
        cx.spawn(async move |this, cx| {
            let board = task.await;
            let _ = this.update(cx, |this, cx| {
                if generation != this.studio_generation { return; }
                match board {
                    Ok(board) => match &this.viewer {
                        Some(viewer) => viewer.update(cx, |v, cx| v.sync_board_live(board, cx)),
                        None => this.viewer = Some(cx.new(|_| viewer3d::Viewer3dView::new(board))),
                    },
                    Err(e) => this.message = Some(format!("3D: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }
    /// After a change, while the 3D page is showing. A burst of edits makes one update.
    fn update_3d(&mut self, cx: &mut Context<Self>) {
        if self.mode() != EditorMode::Viewer3D || !std::mem::take(&mut self.stale_3d) {
            return;
        }
        self.studio_generation += 1;
        let generation = self.studio_generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(200)).await;
            let _ = this.update(cx, |this, cx| {
                if generation == this.studio_generation { this.open_3d(cx); }
            });
        })
        .detach();
    }

    /// Open-to-screen time, once every item of a newly opened document has been presented.
    fn time_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mode = self.mode();
        let (Some((asked, read_ms, launch)), Some(sheet)) = (self.opening, self.sheets.get(&mode)) else { return };
        let Some(shown) = sheet.view.frame_stats().first_complete else {
            // The canvas streams a dense board over several frames.
            return window.request_animation_frame();
        };
        self.opening = None;
        // At launch the wait began with the program; in a running editor, with the request.
        let (event, from) = if launch { ("launch_to_document", self.options.started) } else { ("document_shown", asked) };
        let ms = shown.duration_since(from).as_secs_f64() * 1e3;
        self.ui.status_bar.timings.t_board_loaded_ms = Some(ms);
        self.report("document_read", read_ms);
        self.report(event, ms);
        cx.notify();
    }

    // Edits

    /// The person's edits. An agent's region under one is taken over.
    fn apply_edits(&mut self, edits: &[Edit]) -> Result<Vec<u64>, String> {
        if edits.is_empty() {
            return Ok(vec![]);
        }
        let edits = &*self.numbered(edits)?;
        let mode = self.mode();
        let sheet = self.sheets.get_mut(&mode).ok_or_else(|| format!("No {} is open", mode.label()))?;
        let (mut changed, mut failed, mut displaced) = (vec![], None, None);
        for edit in edits {
            let (ids, area) = sheet.reach(edit);
            match sheet.doc.apply(edit) {
                Ok(made) => {
                    if matches!(edit, Edit::Dimension { .. } | Edit::Duplicate { .. } | Edit::Paste { .. } | Edit::Arrange { .. } | Edit::BreakTrack { .. } | Edit::BreakWires { .. } | Edit::ChangeText { .. } | Edit::PutTogether { .. } | Edit::Convert { .. } | Edit::Outset { .. } | Edit::Stack { .. } | Edit::MergeZones { .. } | Edit::CutZone { .. } | Edit::CopyZone { .. }) {
                        sheet.tools.selection = made.iter().copied().collect();
                    }
                    if let Edit::PutOn { what, .. } = edit {
                        // As in KiCad crosses are left alone, the rest is there to be moved on.
                        sheet.tools.choose(if *what == PutOn::NoConnects { &[] } else { &made });
                    }
                    if matches!(edit, Edit::CutCorners { .. }) {
                        // What could not be cut stays selected too.
                        sheet.tools.selection.extend(made.iter().copied());
                    }
                    if mode == EditorMode::Schematic {
                        if let Some(last) = Self::to_repeat(sheet, edit, &made) {
                            self.last_made = Some(last);
                        }
                    }
                    Self::drew(sheet, edit, &made, &mut self.hierarchy.new_files);
                    let taken = sheet.shared.person_edited(&ids, area);
                    sheet.shared.record(HUMAN_ACTOR_ID, op_name(edit), made.clone());
                    changed.extend(made);
                    displaced = displaced.or(taken.first().map(|t| t.displaced_actor_id.clone()));
                }
                Err(e) => {
                    failed = Some(e);
                    break;
                }
            }
        }
        if let Some(actor) = displaced {
            self.ui.status_bar.takeover_banner = Some(format!("Took over {actor}'s region"));
        }
        // Even after a failure, show what the document now holds.
        let refreshed = self.refresh(mode);
        failed.map_or(refreshed.map(|_| changed), Err)
    }
    /// An agent's edit, on the document it named, whatever the person has on screen.
    fn apply_agent(
        &mut self,
        mode: EditorMode,
        actor: &str,
        tx: Option<u64>,
        edit: &Edit,
    ) -> Result<Vec<u64>, String> {
        let on = self.sheets.get(&mode).ok_or("That document is not open")?.doc.handle();
        let open = self.open_transaction(actor, mode, on);
        if open != tx {
            return Err(match open {
                Some(id) => format!("Transaction {id} is open; pass its tx_id"),
                None => "No such transaction".into(),
            });
        }
        let sheet = self.sheets.get_mut(&mode).ok_or("That document is not open")?;
        let _turn = sheet.doc.turn()?;
        let (ids, area) = sheet.reach(edit);
        sheet.shared.allows(actor, &ids, area)?;
        if mode == EditorMode::Schematic && let Some(id) = tx {
            if matches!(edit, Edit::Annotate | Edit::UpdateFromSchematic { .. }) {
                return Err("Run project-wide operations outside the sheet transaction".into());
            }
            let transaction = self.transactions.get_mut(&id).ok_or("No such transaction")?;
            transaction.pending.push(PendingEdit {
                path: sheet.doc.path().to_owned(),
                instance: self.hierarchy.active_instance(),
                revision: sheet.doc.revision(),
                edit: edit.clone(),
            });
            transaction.edits += 1;
            return Ok(ids);
        }
        let before = sheet.doc.revision();
        let made = sheet.doc.apply_actor(actor, edit)?;
        // What changed nothing has no step to take back.
        let step = sheet.doc.revision() != before;
        sheet.shared.record(actor, op_name(edit), made.clone());
        if step && let Some(tx) = tx.and_then(|id| self.transactions.get_mut(&id)) {
            tx.edits += 1;
        }
        self.refresh(mode)?;
        let sheet = self.sheets.get_mut(&mode).ok_or("That document is not open")?;
        let after = sheet.bounds_of(&made);
        sheet.shared.mark(actor, after.or(area));
        Ok(made)
    }
    fn refresh(&mut self, mode: EditorMode) -> Result<(), String> {
        self.stale_3d |= mode == EditorMode::Pcb;
        let sheet = self.sheets.get_mut(&mode).ok_or("That document is not open")?;
        sheet.refresh()?;
        // The board may have more or fewer of them now.
        if mode == self.ui.toolbar.mode && !self.ui.layers.layers.iter().map(|l| &l.name).eq(sheet.layers.iter().map(|l| &l.name)) {
            self.ui.layers.layers = sheet.layer_entries();
            if mode == EditorMode::Pcb && !sheet.layers.iter().any(|l| l.name == sheet.tools.layer) {
                sheet.tools.layer = "F.Cu".into();
            }
            self.ui.layers.active_layer = sheet.tools.layer.clone();
        }
        Ok(())
    }
    fn commit(&mut self, edits: Vec<Edit>) {
        let result = self.apply(&edits);
        let done = result.is_ok();
        let made = result.as_deref().map(<[u64]>::to_vec).unwrap_or_default();
        self.say(result.map(|_| ()));
        if let Err(e) = self.go_on(&edits, &made) {
            self.message = Some(e);
        }
        // Its copper is as before until it is filled again.
        if let (true, [Edit::Redraw { id, .. }]) = (done, &edits[..]) {
            if self.sheet().is_ok_and(|s| s.doc.kind(*id).is_ok_and(|k| k.0 == "zone")) {
                self.message = Some("Zone changed. B fills it again".into());
            }
        }
        if done {
            if let Some(said) = self.net_kept(&edits) {
                self.message = Some(said);
            }
            self.after_zone(&edits);
        }
    }
    fn change_corner(&mut self, add: bool) -> Result<(), String> {
        let (sheet, filter) = self.picked()?;
        let (tools, pick) = sheet.picking(filter);
        if tools.busy() {
            return Err("Finish or cancel the drawing first".into());
        }
        let edits = if add { tools.add_corner() } else { tools.remove_corner(pick.tolerance) }?;
        self.commit(edits);
        Ok(())
    }
    fn align_selection(&mut self, op: AlignOp) {
        let mode = self.mode();
        if !matches!(mode, EditorMode::Pcb | EditorMode::Schematic) {
            self.message = Some("Align and Distribute are available on boards and schematics".into());
            return;
        }
        let planned = match self.sheet() {
            Ok(sheet) => {
                let ids: Vec<u64> = sheet.tools.selection.iter().copied().collect();
                let boxes = align::item_bounds(&sheet.scene, &ids);
                // A pad comes to the line with its footprint, and one of them moves that.
                let mut moved = std::collections::HashSet::new();
                align::plan_align(op, &boxes).and_then(|edits| {
                    let mut out = vec![];
                    for edit in edits {
                        match edit {
                            Edit::Move { ids, delta } if ids.iter().any(|id| is_pad(*id)) => {
                                let mut ids = sheet.doc.in_place_of_pins(&ids)?;
                                ids.retain(|id| moved.insert(*id));
                                if !ids.is_empty() {
                                    out.push(Edit::Move { ids, delta });
                                }
                            }
                            edit => out.push(edit),
                        }
                    }
                    Ok(out)
                })
            }
            Err(e) => Err(e),
        };
        match planned {
            Ok(edits) if edits.is_empty() => {
                self.message = Some(format!("{}: selection already aligned", op.label()));
            }
            Ok(edits) => {
                let moved = edits.len();
                match self.apply(&edits) {
                    Ok(_) => {
                        self.message = Some(format!(
                            "{}: moved {} item{}",
                            op.label(),
                            moved,
                            if moved == 1 { "" } else { "s" }
                        ));
                    }
                    Err(e) => self.message = Some(e),
                }
            }
            Err(e) => self.message = Some(e),
        }
    }
    /// The person's own undo and redo. Agents' work stays.
    fn history_agent(&mut self, mode: EditorMode, actor: &str, redo: bool) -> Result<(), String> {
        let sheet = self.sheets.get_mut(&mode).ok_or("That document is not open")?;
        if redo { sheet.doc.redo_actor(actor)? } else { sheet.doc.undo_actor(actor)? }
        sheet.shared.record(actor, if redo { "redo" } else { "undo" }, vec![]);
        self.refresh(mode)
    }

    /// Clears marks and expired regions when they are due, without a running clock.
    fn expire_later(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        let Some(wait) = self.sheets.values().filter_map(|s| {
            let claims = s.others.iter().map(|o| o.0.expires.saturating_duration_since(now).max(Duration::from_millis(50)));
            s.shared.next_expiry(now).into_iter().chain(claims).min()
        }).min() else { return };
        if std::mem::replace(&mut self.expiring, true) {
            return;
        }
        // A newer mark can fall due before a long region does.
        let wait = wait.min(shared::MARK);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |this, cx| {
                this.expiring = false;
                let now = Instant::now();
                let mut changed = false;
                for sheet in this.sheets.values_mut() {
                    changed |= sheet.shared.expire(now) || sheet.others.iter().any(|o| o.0.expires <= now);
                }
                if changed {
                    this.sync();
                    cx.notify();
                }
                this.expire_later(cx);
            });
        })
        .detach();
    }

    /// Bring the panels and the canvas in line with the document and the tools.
    fn sync(&mut self) {
        let mode = self.mode();
        if mode == EditorMode::Pcb {
            self.show_plan();
        }
        if matches!(mode, EditorMode::Schematic | EditorMode::Pcb) {
            self.ui.status_bar.show_grid_of(mode == EditorMode::Schematic);
        }
        if mode == EditorMode::Schematic {
            self.follow_sheets();
        }
        self.foresee();
        let place = self.hierarchy.tree.as_ref().and_then(|t| sheet_pages::place(t, &self.hierarchy.active_path));
        let sheet_steps = (mode == EditorMode::Schematic).then(|| self.sheet_steps());
        let copy = self.hierarchy.active_node().map(|n| n.file.clone()).zip(self.hierarchy.active_instance());
        let Some(sheet) = self.sheets.get_mut(&mode) else {
            self.ui.properties.clear();
            return;
        };
        sheet.view.grid_mm = self.ui.status_bar.grid_mm;
        sheet.tools.grid = self.ui.status_bar.grid_mm;
        sheet.tools.follow_layer();
        sheet.view.mil = self.ui.status_bar.use_mils;
        sheet.view.lines = self.ui.status_bar.grid_style == ui::GridStyle::Lines;
        // Drawing and the mouse never wait for an agent's request, nor for reading what it did.
        let turn = sheet.doc.turn_now();
        let mut caught = Ok(());
        if turn.is_some() {
            match sheet.catch_up() {
                Ok(changed) => self.stale_3d |= changed && mode == EditorMode::Pcb,
                Err(e) => caught = Err(e),
            }
            // While another file is still being opened, this one keeps the copy it shows.
            if let Some((_, (project, path))) = copy.filter(|(file, _)| mode == EditorMode::Schematic && is_file(file, sheet.doc.path())) {
                match sheet.doc.show_copy(&project, &path) {
                    Ok(true) => caught = caught.and(sheet.refresh()),
                    Ok(false) => {}
                    Err(e) => caught = Err(e),
                }
                match place.map(|p| sheet.doc.show_place(p)) {
                    Some(Ok(true)) => caught = caught.and(sheet.refresh()),
                    Some(Err(e)) => caught = Err(e),
                    _ => {}
                }
                if let Some(tree) = self.hierarchy.tree.as_ref() {
                    caught = caught.and(sheet_pages::follow_fields(tree, &project, sheet, &mut self.parked_schematics));
                }
                sheet.scene.set_page_instance(&self.hierarchy);
            }
            match sheet.doc.behind() {
                Ok(behind) => self.behind = behind || sheet.doc.classes_stale(),
                Err(e) => caught = Err(e),
            }
        } else {
            self.behind = true;
        }
        if let Err(e) = sheet.show_tools() {
            caught = Err(e);
        }
        if turn.is_some() {
            if std::mem::take(&mut sheet.look) {
                sheet.see_claims();
                sheet.review.update(sheet.doc.merge_history());
            }
            if let Some(actor) = sheet.publish() {
                self.ui.status_bar.takeover_banner = Some(format!("Took over {actor}'s region"));
            }
            let others = mode == EditorMode::Schematic && self.parked_schematics.values_mut().any(|s| s.doc.dirty());
            self.ui.toolbar.dirty = sheet.doc.dirty() || others;
        }
        (self.ui.toolbar.can_undo, self.ui.toolbar.can_redo) = sheet_steps.unwrap_or_else(|| sheet.doc.steps());
        let check = &mut self.ui.erc_drc;
        if check_kind(mode) == Some(check.kind) {
            check.outdated = check.checked.is_some_and(|r| sheet.doc.changed_since(r));
        }
        if let Err(e) = caught {
            self.message = Some(e);
        }
        self.ui.status_bar.active_actors = sheet
            .shared
            .coedit
            .remote_actor_badges()
            .into_iter()
            .map(|b| ui::status_bar::StatusActorPill { label: b.label, op_label: b.op_label, color_rgb: b.color_rgb })
            .collect();
        for (c, _) in &sheet.others {
            if !self.ui.status_bar.active_actors.iter().any(|a| a.label == c.actor) {
                self.ui.status_bar.active_actors.push(ui::status_bar::StatusActorPill {
                    label: c.actor.clone(),
                    op_label: String::new(),
                    color_rgb: actor_color_rgb(&c.actor),
                });
            }
        }
        self.ui.toolbar.active_tool = match sheet.tools.mode() {
            Mode::Select => ToolKind::Select,
            Mode::Wire { bus: false } | Mode::BusEntry | Mode::Unfold { .. } | Mode::Junction | Mode::NoConnect => ToolKind::Wire,
            Mode::Wire { bus: true } => ToolKind::Bus,
            Mode::Route => ToolKind::RouteTrack,
            Mode::Pair => ToolKind::RoutePair,
            Mode::Tune => ToolKind::TuneLength,
            Mode::Via | Mode::Stack(_) => ToolKind::PlaceVia,
            Mode::Zone if sheet.tools.zone.keepout.is_some() => ToolKind::RuleArea,
            Mode::Zone | Mode::ZoneFrom { .. } => ToolKind::DrawZone,
            Mode::Graphic(_) => ToolKind::DrawGraphic,
            Mode::Text(_) | Mode::Plate(..) => ToolKind::PlaceText,
            Mode::Label { .. } | Mode::Inside { .. } => ToolKind::Label,
            Mode::Sheet { .. } | Mode::SheetPin { .. } => ToolKind::Sheet,
            Mode::PlaceSymbol(_) | Mode::PlaceUnit { .. } => ToolKind::PlaceSymbol,
            Mode::PlaceFootprint(_) => ToolKind::PlaceFootprint,
            Mode::Measure => ToolKind::Measure,
            Mode::Dimension(_) => ToolKind::Dimension,
        };
        let status = &mut self.ui.status_bar;
        status.active_tool = match sheet.tools.measured() {
            Some((mm, angle)) => format!("{}  {angle:.1}°", ui::format_coord(mm, status.use_mils)),
            None => match sheet.tools.routed() {
                Some((net, mm)) => format!("{net}  {}  V via, / bend, Enter stop, Esc cancel", ui::format_coord(mm, status.use_mils)),
                None if matches!(sheet.tools.mode(), Mode::Stack(_)) => match sheet.tools.stepping() {
                    Some((n, of)) => format!("Microvia stack: click for via {} of {of} · Ctrl any direction, Backspace takes one back, Esc cancel", n + 1),
                    None => "Microvia stack: click where it starts, Esc to stop".into(),
                },
                None if sheet.tools.in_line().is_some() => {
                    let (name, at, of) = sheet.tools.in_line().expect("just looked");
                    format!("Click to place {name} ({at} of {of}) · Tab skip, Enter or double-click stop, Esc leave the rest")
                }
                None if sheet.tools.tuned().is_some() => {
                    let t = sheet.tools.tuned().expect("just looked");
                    let mm = |v| ui::format_coord(v, status.use_mils);
                    let net = t.mate.as_ref().map_or(t.net.clone(), |m| format!("{} {}", t.net, m.net));
                    match &t.why {
                        Some(why) => format!("{net}  {}  {why}", mm(t.now)),
                        None if t.reached() => format!("{net}  {} becomes {}  click to add bumps", mm(t.now), mm(t.then)),
                        None => format!("{net}  {} becomes {}, {} short  click to add these, then go on elsewhere", mm(t.now), mm(t.then), mm(t.target - t.then)),
                    }
                }
                None => match sheet.tools.paired() {
                    Some((nets, [p, n])) => format!(
                        "{} {}  {} {}  skew {}  V vias, / bend, Enter stop, Esc cancel",
                        nets[0], ui::format_coord(p, status.use_mils), nets[1], ui::format_coord(n, status.use_mils),
                        ui::format_coord(p - n, status.use_mils)
                    ),
                    None => match sheet.tools.mode() {
                        Mode::BusEntry => "Bus entry · Click where the bus is, R turns".into(),
                        Mode::Unfold { net, .. } => format!("{} · Click where its label goes, R turns it, then draw on", net.replace("{slash}", "/")),
                        Mode::Inside { left } if !left.is_empty() => format!("{} · Click where this label goes, R turns it ({} to place)", left[0].0.replace("{slash}", "/"), left.len()),
                        Mode::Plate(Plate::Table, _) => "Table · Click opposite corners, then edit cells in Properties".into(),
                        Mode::Plate(Plate::TextBox, _) => "Text box · Click opposite corners".into(),
                        Mode::Plate(Plate::Point, _) => "Point · Click where it goes".into(),
                        Mode::Zone if mode == EditorMode::Schematic => "Rule area · Click corners, Enter to close".into(),
                        Mode::ZoneFrom { cut: true, .. } => "Zone cutout · Click outline vertices, Enter to close".into(),
                        Mode::ZoneFrom { .. } => "Similar zone · Click outline vertices, Enter to close".into(),
                        _ => match sheet.tools.turning() {
                            Some(t) => format!("θ {:.2}°  Δθ {:+.2}°  type an angle, R next 90°, click or Enter done, Esc cancel", t.orientation(), t.delta()),
                            None => self.ui.toolbar.active_tool.status_hint().to_string(),
                        },
                    },
                },
            },
        };
        if mode == EditorMode::Pcb {
            self.ui.layers.active_layer = sheet.tools.layer.clone();
            status.active_layer = sheet.tools.layer.clone();
        }
        status.cursor_mm = sheet.view.cursor.map_or(status.cursor_mm, |c| sheet.view.magnet.unwrap_or(sheet.view.snap(c)));
        status.origin_mm = sheet.view.origin;
        status.zoom_pct = sheet.view.px_per_mm() / 4. * 100.;

        let shown = self.ui.properties.selected.as_ref().is_some_and(|s| s.selection.iter().eq(&sheet.tools.selection));
        let first = sheet.tools.selection.first().copied();
        let changed = !(shown || first.is_none() && self.ui.properties.selected.is_none()) || sheet.stale;
        if changed && turn.is_some() {
            let edited = std::mem::take(&mut sheet.stale);
            match first.map(|id| (id, several::fields(sheet))) {
                None => self.ui.properties.clear(),
                Some((id, Ok(fields))) => {
                    let title = fields.iter().find(|f| f.0 == "Reference").map_or(String::new(), |f| f.1.clone());
                    self.ui.properties.set_selection(
                        ui::SelectedItemSummary {
                            id,
                            kind: heading(&fields),
                            title,
                            selection_count: sheet.tools.selection.len(),
                            selection: sheet.tools.selection.iter().copied().collect(),
                        },
                        fields
                            .into_iter()
                            .map(|(key, value, editable)| ui::PropertyField {
                                group: "Properties".into(),
                                label: key.clone(),
                                key,
                                value: ui::PropertyValue::Text(value),
                                read_only: !editable,
                            })
                            .collect(),
                    );
                }
                Some((_, Err(e))) => {
                    self.ui.properties.clear();
                    self.message = Some(e);
                }
            }
            if edited {
                self.count_unrouted();
            }
        }
    }

    /// Pours every zone on a copy of the board, then puts the copper in as one step.
    /// `actor` is the agent that asked, or `None` for the person.
    fn fill_zones(&mut self, actor: Option<String>, reply: Option<IpcEnvelope>, tries: u32, cx: &mut Context<Self>) {
        const FILLING: &str = "Filling zones...";
        fn may(sheet: &mut Sheet, actor: &Option<String>) -> Result<(), String> {
            let Some(actor) = actor else { return Ok(()) };
            let (ids, area) = sheet.reach(&Edit::FillZones);
            sheet.shared.allows(actor, &ids, area)
        }
        let started = if tries == 0 && self.filling { Err("The zones are already being filled".to_string()) } else { Ok(()) }
            .and_then(|_| {
                let sheet = self.sheets.get_mut(&EditorMode::Pcb).ok_or("No board is open")?;
                may(sheet, &actor)?;
                Ok((sheet.doc.start_fill()?, sheet.doc.path().to_owned()))
            });
        let (fill, path) = match started {
            Ok(started) => started,
            Err(e) => {
                self.filling &= tries == 0;
                return match reply {
                    Some(reply) => reply.reply_err(e),
                    None => self.message = Some(e),
                };
            }
        };
        self.filling = true;
        self.message = Some(FILLING.into());
        cx.notify();
        let task = cx.background_executor().spawn(async move { fill.run() });
        cx.spawn(async move |this, cx| {
            let filled = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.message.as_deref() == Some(FILLING) {
                    this.message = None;
                }
                let ruled = filled.as_ref().is_ok_and(|f| f.ruled);
                let result = filled.and_then(|filled| {
                    let open = this.sheets.get_mut(&EditorMode::Pcb).filter(|s| s.doc.path() == path);
                    let sheet = open.ok_or("The board was closed while its zones were being filled")?;
                    may(sheet, &actor)?;
                    sheet.doc.finish_fill(actor.as_deref(), filled)
                });
                // Someone was quicker. Pour what the board is now.
                if result.as_ref().is_err_and(|e| e == FILL_STALE) && tries < 3 {
                    return this.fill_zones(actor, reply, tries + 1, cx);
                }
                this.filling = false;
                let result = result.and_then(|made| {
                    let who = actor.as_deref().unwrap_or(HUMAN_ACTOR_ID);
                    if let Some(sheet) = this.sheets.get_mut(&EditorMode::Pcb) {
                        sheet.shared.record(who, "fill_zones", made.clone());
                    }
                    this.refresh(EditorMode::Pcb)?;
                    Ok(made)
                });
                // Applying project rules does not verify the resulting connectivity.
                let warning = if ruled {
                    "Zones filled. Run DRC to check connections, thermal reliefs and keepouts."
                } else {
                    "Zones filled without project clearance rules. Refill in KiCad and run DRC before fabrication."
                };
                match (reply, result) {
                    (Some(reply), Ok(ids)) => {
                        let uuids = this.sheets.get(&EditorMode::Pcb).map(|s| s.uuids(&ids));
                        reply.reply_ok(json!({ "ids": ids, "uuids": uuids, "project_rules": ruled, "warning": warning }));
                    }
                    (Some(reply), Err(e)) => reply.reply_err(e),
                    (None, Err(e)) => this.message = Some(e),
                    (None, Ok(_)) => this.message = Some(warning.into()),
                }
                this.sync();
                cx.notify();
            });
        })
        .detach();
    }

    /// Runs KiCad's rules on a copy of the document, off the UI thread: it takes seconds.
    fn check(&mut self, mode: EditorMode, reply: Option<IpcEnvelope>, cx: &mut Context<Self>) {
        const CHECKING: &str = "Checking the design rules...";
        let started = self
            .sheets
            .get_mut(&mode)
            .ok_or_else(|| format!("No {} is open", mode.label()))
            .and_then(|sheet| Ok((sheet.doc.start_check()?, sheet.doc.path().to_owned())));
        let (check, path) = match started {
            Ok(started) => started,
            Err(e) => {
                return match reply {
                    Some(reply) => reply.reply_err(e),
                    None => self.message = Some(e),
                };
            }
        };
        self.message = Some(CHECKING.into());
        cx.notify();
        let task = cx.background_executor().spawn(async move { check.run() });
        cx.spawn(async move |this, cx| {
            let report = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.message.as_deref() == Some(CHECKING) {
                    this.message = None;
                }
                let result = report.and_then(|report| {
                    let open = this.sheets.get(&mode).filter(|s| s.doc.path() == path);
                    let outdated = open.ok_or("The document was closed during the check")?.doc.outdates(&report);
                    let count = this.show_report(mode, &report)?;
                    if outdated {
                        this.message = Some("The document changed during the check; run it again".into());
                    }
                    let found: Vec<_> = this
                        .ui
                        .erc_drc
                        .violations
                        .iter()
                        .map(|v| json!({ "message": v.message, "at": [v.x_mm, v.y_mm], "severity": format!("{:?}", v.severity) }))
                        .collect();
                    Ok(json!({ "count": count, "violations": found, "outdated": outdated }))
                });
                match (reply, result) {
                    (Some(reply), Ok(found)) => reply.reply_ok(found),
                    (Some(reply), Err(e)) => reply.reply_err(e),
                    (None, Err(e)) => this.message = Some(e),
                    (None, Ok(_)) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn show_report(&mut self, mode: EditorMode, report: &Report) -> Result<usize, String> {
        let kind = check_kind(mode).ok_or("Only schematics and boards are checked")?;
        let sheet = self.sheets.get_mut(&mode).ok_or_else(|| format!("No {} is open", mode.label()))?;
        let found = sheet.doc.markers(report)?;
        let excluded = sheet.doc.excluded_markers(report)?;
        sheet.scene.markers = found
            .iter()
            .filter(|m| m.sheet.is_none())
            .map(|m| canvas::Marker { at: m.at, color: if m.severity == "error" { 0xff5c5cff } else { 0xf2b84bff } })
            .collect();
        let count = found.len();
        let outdated = sheet.doc.outdates(report);
        self.ui.show_check(kind);
        self.ui.erc_drc.checked = Some(report.revision);
        self.ui.erc_drc.outdated = outdated;
        self.ui.erc_drc.selected_id = None;
        self.ui.erc_drc.violations = found
            .into_iter()
            .chain(excluded)
            .enumerate()
            .map(|(i, m)| ui::ViolationEntry {
                id: i as u64,
                severity: match m.severity.as_str() {
                    "error" => ui::ViolationSeverity::Error,
                    "unconnected" => ui::ViolationSeverity::Unconnected,
                    "excluded" => ui::ViolationSeverity::Excluded,
                    _ => ui::ViolationSeverity::Warning,
                },
                code: String::new(),
                message: m.message,
                x_mm: m.at[0],
                y_mm: m.at[1],
                layer: None,
                sheet: m.sheet,
            })
            .collect();
        self.ui.show_erc_drc = true;
        Ok(count)
    }

    /// Runs the Blood command-line exporter on the saved file.
    fn export(&mut self, format: ui::ExportFormat, dir: PathBuf, reply: Option<IpcEnvelope>, cx: &mut Context<Self>) {
        use ui::ExportFormat::*;
        let mode = match format {
            // The exporter reads one schematic file, so only the board has every sheet's parts.
            BomCsv if !self.sheets.contains_key(&EditorMode::Pcb) => EditorMode::Schematic,
            SchNetlist => EditorMode::Schematic,
            Pdf | Svg | Dxf if self.mode() == EditorMode::Schematic => EditorMode::Schematic,
            _ => EditorMode::Pcb,
        };
        let started = (|| {
            let root_sch = if mode == EditorMode::Schematic {
                self.schematic_root_path()
            } else {
                None
            };
            let hierarchy_files: Vec<PathBuf> = if mode == EditorMode::Schematic {
                self.hierarchy
                    .tree
                    .as_ref()
                    .map(|t| t.nodes.iter().map(|n| n.file.clone()).collect())
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            let tree_has_subsheets = self
                .hierarchy
                .tree
                .as_ref()
                .is_some_and(|t| t.nodes.len() > 1);
            let sheet = self.sheets.get_mut(&mode).ok_or_else(|| format!("No {} is open", mode.label()))?;
            if sheet.doc.dirty() {
                return Err("Save before exporting".to_string());
            }
            let layers = fabrication_layers(sheet.layers.iter().map(|l| (l.name.as_str(), l.copper)));
            let path = if mode == EditorMode::Schematic {
                root_sch.unwrap_or_else(|| sheet.doc.path().to_owned())
            } else {
                sheet.doc.path().to_owned()
            };
            if mode == EditorMode::Schematic {
                let target_set = schematic_export_target_set(&path, &hierarchy_files);
                let has_dirty_sheet =
                    has_dirty_schematic_in_target(&target_set, &crate::engine::unsaved_files());
                if has_dirty_sheet {
                    return Err("Save all open schematic sheets before exporting".to_string());
                }
                let has_subsheets = tree_has_subsheets
                    || target_set.len() > 1
                    || crate::engine::text_of(&path).is_ok_and(|t| t.contains("\"Sheetfile\""));
                if !matches!(format, Dxf | SchNetlist) && has_subsheets {
                    return Err("Open the board too: the schematic export would leave out the sub-sheets".into());
                }
            }
            let rel_dir = if dir.as_os_str().is_empty() {
                PathBuf::from(format.default_subdir())
            } else {
                dir
            };
            let dir = path.parent().unwrap_or(Path::new(".")).join(rel_dir);
            let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let domain = if mode == EditorMode::Pcb { "pcb" } else { "sch" };
            let (verb, out, is_dir_output) = export_output_target(format, domain, &stem, &dir);
            Ok((path, dir, out, domain, verb, layers, is_dir_output))
        })();
        let (path, dir, out, domain, verb, layers, is_dir_output) = match started {
            Ok(v) => v,
            Err(e) => {
                self.ui.export_dialog.last_status = Some(e.clone());
                if let Some(reply) = reply {
                    reply.reply_err(e);
                }
                return cx.notify();
            }
        };
        self.ui.export_dialog.busy = true;
        self.ui.export_dialog.last_status = None;
        let made = out.clone();
        let task = cx.background_executor().spawn(async move {
            std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            if verb == "render" {
                let parent = out.parent().unwrap_or(Path::new("."));
                let staging = tempfile::Builder::new()
                    .prefix(".kb-render-")
                    .tempdir_in(parent)
                    .map_err(|e| format!("Cannot create render staging dir: {e}"))?;
                let staged = staging.path().join("sexy.png");
                let sexy_err = match viewer3d::Board3dSummary::from_kicad_pcb(&path)
                    .map_err(|e| e.to_string())
                    .and_then(|board| {
                        viewer3d::Viewer3dView::new(board)
                            .capture_png(&staged, 1920, 1200)
                            .map_err(|e| e.to_string())
                    })
                    .and_then(|_| validate_and_persist_png(&staged, &out, 1920, 1200))
                {
                    Ok(()) => return Ok(()),
                    Err(e) => e,
                };
                let cli = find_blood_cli().ok_or_else(|| {
                    format!(
                        "3D render failed (SexyRendr: {sexy_err}; blood-kicad-cli not found for software fallback)"
                    )
                })?;
                return run_blood_pcb_render(&cli, &path, &out, 1920, 1200).map_err(|cli_err| {
                    format!("3D render failed (SexyRendr: {sexy_err}; software fallback: {cli_err})")
                });
            }
            let cli = find_blood_cli()
                .ok_or("blood-kicad-cli is not beside the editor (or set KICAD_BLOOD_CLI)")?;
            let export_to = |out: &Path| {
                let began = std::time::SystemTime::now() - std::time::Duration::from_secs(1);
                let before = export_snapshot(out, is_dir_output, format);
                let mut cmd = std::process::Command::new(&cli);
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    cmd.creation_flags(0x08000000);
                }
                let extra = export_cli_extra_args(domain, verb, &layers);
                let run = cmd
                    .args([domain, "export", verb, "-o"])
                    .arg(out)
                    .args(extra)
                    .arg(&path)
                    .env("BLOOD_KICAD_NO_BRIDGE", "1")
                    .output()
                    .map_err(|e| format!("{}: {e}", cli.display()))?;
                // The exporter reports a failure on stderr but can still exit 0, so ask for the output too.
                let said = String::from_utf8_lossy(&run.stderr);
                let written = fresh_export_written(out, is_dir_output, format, &before, began);
                if run.status.success() && !said.contains("exited with status") && written {
                    Ok(())
                } else {
                    Err(format!("{domain} export {verb} failed: {}", said.lines().next().unwrap_or("nothing was written")))
                }
            };
            if verb == "idf" {
                idf::export(&out, export_to)
            } else {
                export_to(&out)
            }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.ui.export_dialog.busy = false;
                this.ui.export_dialog.last_status =
                    Some(result.clone().map_or_else(|e| e, |_| format!("Wrote {}", made.display())));
                cx.notify();
            });
            if let Some(reply) = reply {
                match result {
                    Ok(()) => reply.reply_ok(json!({ "path": made })),
                    Err(e) => reply.reply_err(e),
                }
            }
        })
        .detach();
        cx.notify();
    }

    // Input

    fn ask(&mut self, ask: Ask, value: impl Into<String>) {
        let choices = match &ask {
            Ask::Property { id, fields, index } if self.mode() == EditorMode::Schematic => {
                let (key, now) = &fields[*index];
                self.sheet().map(|s| s.doc.sheet_choices(*id, key, now)).unwrap_or_default()
            }
            Ask::Property { id, fields, index } => {
                let key = &fields[*index].0;
                let own = if is_pad(*id) { crate::engine::pads::pad_choices(key) } else { vec![] };
                if own.is_empty() { self.choices(key) } else { own }
            }
            Ask::Option(Opt::Another) => self.sheet().map(|s| tool_options::other_layers(&s.tools, &s.layers)).unwrap_or_default(),
            Ask::Option(o) => self.choices(o.label()),
            Ask::PlanNets { .. } => self.plan_groups().into_iter().map(|g| g.0).chain(self.choices("Net")).collect(),
            Ask::PlanNet { .. } => self.choices("Net"),
            Ask::ViaTo { .. } => self.other_copper(),
            Ask::Stack { .. } => self.stack_names(),
            Ask::Label(LabelKind::Flag) => self.class_names(),
            Ask::SheetFile { .. } => self.sheet_files(),
            Ask::Unfold { nets, .. } => nets.clone(),
            Ask::SwapPin { with, .. } => with.iter().map(|w| w.0.clone()).collect(),
            Ask::ClassName { .. } => self.class_names().into_iter().chain(["Default".to_owned()]).collect(),
            Ask::SheetPin { inside } => inside.iter().map(|l| l.0.clone()).collect(),
            Ask::PlanSplit { id } => self.plan_nets(id),
            Ask::Part | Ask::Footprint { .. } => self.footprints(),
            _ => vec![],
        };
        self.prompt = Some(Prompt { ask, value: value.into(), choices, typed: false, at: None });
    }
    /// What a setting of this name can be.
    fn choices(&mut self, key: &str) -> Vec<String> {
        let board = self.mode() == EditorMode::Pcb;
        let mils = self.ui.status_bar.use_mils;
        let Ok(sheet) = self.sheet() else { return vec![] };
        match key {
            "Track width" | "Via size" | "Pair width" if board => board_setup::sizes(sheet.doc.path(), key)
                .into_iter()
                .map(|sizes| sizes.into_iter().map(|mm| tool_options::shown(mm, mils)).collect::<Vec<_>>().join(" / "))
                .collect(),
            "Net" if board => {
                let mut nets: Vec<String> = sheet.doc.nets().unwrap_or_default().into_iter().map(|n| n.0).collect();
                nets.retain(|n| !n.is_empty());
                nets.sort();
                nets
            }
            "Layer" if board => sheet.layers.iter().map(|l| l.name.clone()).collect(),
            "Pad connection" => {
                ["thermal", "solid", "thermal for through holes", "none"].map(String::from).to_vec()
            }
            _ => {
                let mut own = crate::engine::plate_choices(key);
                if own.is_empty() && board {
                    own = crate::engine::pads::via_choices(key, &sheet.copper());
                }
                if own.is_empty() { crate::engine::Dimension::choices(key).iter().map(|c| c.to_string()).collect() } else { own }
            }
        }
    }
    /// A click on a setting of the tool in hand.
    fn option(&mut self, option: Opt, window: &mut Window, cx: &mut Context<Self>) {
        self.message = None;
        self.focus.focus(window);
        let mils = self.ui.status_bar.use_mils;
        if let Ok(sheet) = self.sheet() {
            if option.press(&mut sheet.tools) {
                self.prompt = None;
            } else {
                let value = option.value(&mut sheet.tools, mils);
                self.ask(Ask::Option(option), value);
            }
        }
        self.sync();
        cx.notify();
    }
    /// The sizes in Board Setup for new texts and lines, as they are now.
    fn board_sizes(&mut self) -> Result<(), String> {
        let sheet = self.sheet()?;
        sheet.tools.dimensions = dimensions::Style::of(sheet.doc.path());
        sheet.tools.follow_layer();
        Ok(())
    }
    fn set_option(&mut self, option: &Opt, value: &str) {
        let result = self.sheet().and_then(|s| {
            if *option == Opt::Another && !value.is_empty() && !tool_options::other_layers(&s.tools, &s.layers).iter().any(|l| l == value) {
                return Err(format!("{value} is not another layer without copper"));
            }
            option.set(&mut s.tools, value)
        });
        self.say(result);
    }
    fn answer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = self.prompt.take() else { return };
        let new_net = prompt.makes_net();
        let (value, typed, ask) = (prompt.answer(), prompt.value, prompt.ask);
        if value.is_empty() && !matches!(ask, Ask::Property { .. } | Ask::Option(_) | Ask::With { .. }) {
            return;
        }
        let place = if self.mode() == EditorMode::Schematic { Mode::PlaceSymbol } else { Mode::PlaceFootprint };
        let mode = match ask {
            Ask::Label(kind) => Mode::Label { text: value, kind },
            Ask::Text => Mode::Text(value),
            Ask::ClassNets { .. } => return self.ask_class_name(value),
            Ask::ClassName { pattern } => {
                let result = self.assign_class(&pattern, &value);
                return self.say(result);
            }
            Ask::Picture => {
                let result = self.hold_picture(std::path::Path::new(value.trim()));
                return self.say(result);
            }
            Ask::Unfold { nets, .. } if !nets.contains(&value) => return self.say(Err(format!("{value} is not in this bus"))),
            Ask::SwapPin { from, with, labels } => {
                let result = self.swap_with(from, with, labels, &value);
                return self.say(result);
            }
            Ask::Unfold { at, .. } => {
                if let Ok(sheet) = self.sheet() {
                    sheet.tools.selection.clear();
                }
                Mode::Unfold { net: value, at, label: None }
            }
            Ask::SheetName => return self.ask_sheet_file(value),
            Ask::SheetFile { name } => {
                let result = self.draw_sheet(name, &value);
                return self.say(result);
            }
            Ask::SheetPin { inside } => {
                let result = self.place_sheet_pins(value, inside);
                return self.say(result);
            }
            Ask::Part => place(value),
            Ask::Footprint { .. } => {
                let result = self.open_parts(Some(value));
                return self.say(result);
            }
            Ask::Option(option) => return self.set_option(&option, &value),
            Ask::Replace(lines) => {
                let result = self.ask_with(value, lines);
                return self.say(result);
            }
            Ask::With { old, .. } => {
                let result = self.replace(&old, &value);
                return self.say(result);
            }
            Ask::Find => {
                let result = self.find(typed, value, cx);
                return self.say(result);
            }
            Ask::PlanNets { .. } | Ask::PlanNet { .. } | Ask::PlanNote { .. } | Ask::PlanSplit { .. } => return self.plan_answer(ask, value),
            Ask::Mend(how) => {
                let result = self.mend_answer(how, &value);
                return self.say(result);
            }
            Ask::ViaTo { sort, raw, at } => {
                let result = self.via_answer(sort, raw, at, &value);
                return self.say(result);
            }
            Ask::Stack { routed } => {
                let result = self.stack_answer(routed, &value);
                return self.say(result);
            }
            Ask::Corner(corner) => {
                let result = self.corner_answer(corner, &value);
                return self.say(result);
            }
            Ask::SheetPage { instance, .. } => {
                let result = self.set_page(&instance, &value);
                return self.say(result);
            }
            Ask::SaveAs => {
                let result = self.save_under(PathBuf::from(value));
                return self.say(result);
            }
            Ask::Property { id, fields, index } => {
                if fields[index].1 != value {
                    let key = if new_net { crate::engine::NEW_NET.to_owned() } else { fields[index].0.clone() };
                    self.set_property(id, key, value);
                }
                return;
            }
        };
        if let Ok(sheet) = self.sheet() {
            sheet.tools.set_mode(mode);
        }
        let _ = (window, cx);
    }
    /// Asks for the new name in the system's dialog. Without one it is typed in.
    fn ask_save_as(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let mode = self.mode();
        let old = self.sheet()?.doc.path().to_owned();
        let answer = cx.prompt_for_new_path(old.parent().unwrap_or(Path::new(".")), old.file_name().and_then(|n| n.to_str()));
        cx.spawn(async move |this, cx| {
            let chosen = project::chosen(answer.await.map(|r| r.map(|p| p.map(|p| vec![p]))));
            let _ = this.update(cx, |this, cx| {
                // Another document may have come up meanwhile.
                let same = this.mode() == mode && this.sheet().is_ok_and(|s| s.doc.path() == old);
                match chosen {
                    Ok(None) => return,
                    _ if !same => this.message = Some(format!("{} is no longer shown, so it was not saved under another name", old.display())),
                    Ok(Some(path)) => {
                        let result = this.save_under(path);
                        this.say(result);
                        this.sync();
                    }
                    Err(e) => {
                        this.ask(Ask::SaveAs, old.to_string_lossy());
                        this.message = Some(e);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }
    /// Saves the shown document under the name a person gave, which may leave out its ending.
    fn save_under(&mut self, path: PathBuf) -> Result<(), String> {
        let path = with_ending_of(path, self.sheet()?.doc.path());
        self.save_as(self.mode(), path)
    }
    fn save_as(&mut self, mode: EditorMode, path: PathBuf) -> Result<(), String> {
        let sheet = self.sheets.get_mut(&mode).ok_or("That document is not open")?;
        // By the name it has now, which another view may have changed.
        let _turn = sheet.doc.turn()?;
        let path = sheet.doc.path().parent().unwrap_or(Path::new(".")).join(path);
        if path.exists() && path != sheet.doc.path() {
            return Err(format!("{} exists, and Save As does not replace files. Choose another name", path.display()));
        }
        let plan = sheet.doc.path().with_extension("kicad_plan");
        sheet.doc.save_as(&path)?;
        let beside = path.with_extension("kicad_plan");
        if mode == EditorMode::Pcb && plan.is_file() && !beside.exists() {
            std::fs::copy(&plan, &beside).map_err(|e| format!("Saved, but not its routing plan: {e}"))?;
        }
        if mode == self.mode() {
            self.ui.toolbar.project_title = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        }
        Ok(())
    }

    fn new_footprint(&mut self, cx: &mut Context<Self>) {
        let dir = self.project.read(cx).project().and_then(|p| p.file.parent().map(Path::to_owned))
            .or_else(|| std::env::current_dir().ok()).unwrap_or_else(|| ".".into());
        let prompt = LibraryEditor::choose_footprint(&dir, cx);
        cx.spawn(async move |this, cx| {
            let choice = prompt.await;
            let _ = this.update(cx, |this, cx| {
                if this.mode() != EditorMode::Footprint || this.libraries.contains_key(&EditorMode::Footprint) { return; }
                match choice.and_then(|path| path.map(LibDoc::create_footprint).transpose()) {
                    Ok(Some(doc)) => this.open(doc.path, None, cx),
                    Ok(None) => return,
                    Err(e) => this.message = Some(e),
                }
                cx.notify();
            });
        }).detach();
    }

    fn ime_marked_range(&self) -> Option<std::ops::Range<usize>> {
        (self.accepts_text_input() && self.ime_marked_utf16 > 0)
            .then_some(0..self.ime_marked_utf16)
    }

    fn set_ime_marked(&mut self, text: &str) {
        self.ime_marked_utf16 = if self.accepts_text_input() {
            text.encode_utf16().count()
        } else {
            0
        };
    }

    fn clear_ime_marked(&mut self) {
        self.ime_marked_utf16 = 0;
    }

    fn accepts_text_input(&self) -> bool {
        self.page_settings.is_some()
            || self.variables.is_some()
            || self.bulk.is_some()
            || self.prompt.is_some()
            || self.ui.command_palette.is_open
            || self.symbol_browser.is_open
            || (self.ui.nets.is_open && self.ui.nets.typing && self.mode() == EditorMode::Pcb)
            || self.fields.is_some()
            || self.assign.is_some()
            || self.printing.is_some()
            || self.board_setup.is_open
            || self.sheets.get(&self.mode()).is_some_and(|s| s.tools.turning().is_some())
    }

    /// Routes committed text from GPUI's platform input handler (`WM_CHAR` / `VK_PACKET` on
    /// Windows, IME / key-repeat / dictation on macOS & Linux) into the active chooser or dialog.
    fn insert_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let clean = filter_ime_text(text);
        if clean.is_empty() || !self.accepts_text_input() {
            return false;
        }
        for ch in clean.chars() {
            let s = ch.to_string();
            if self.page_settings.is_some() {
                self.page_key("", false, false, Some(&s), cx);
            } else if self.variables.is_some() {
                self.variables_key("", false, false, Some(&s), cx);
            } else if self.bulk.is_some() {
                self.bulk_key("", false, false, Some(&s), cx);
            } else if self.prompt.is_some() {
                self.prompt_key("", Some(s), window, cx);
            } else if self.ui.command_palette.is_open {
                self.palette_key("", Some(s), window, cx);
            } else if self.symbol_browser.is_open {
                self.symbol_browser_key("", Some(s), window, cx);
            } else if self.ui.nets.is_open && self.ui.nets.typing && self.mode() == EditorMode::Pcb {
                let _ = self.ui.nets.key("", Some(&s));
            } else if self.fields.is_some() {
                self.fields_key("", false, false, Some(&s), cx);
            } else if self.assign.is_some() {
                self.assign_key("", false, false, Some(&s), cx);
            } else if self.printing.is_some() {
                self.print_key("", false, false, Some(&s), cx);
            } else if self.board_setup.is_open {
                let (action, _) = self.board_setup.key("", false, false, Some(&s));
                if let Some(action) = action {
                    self.handle_board_setup(action, cx);
                }
            } else {
                let _ = self.turn_key("", false, false, Some(&s));
            }
        }
        cx.notify();
        true
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        let m = k.modifiers;
        let cmd = if cfg!(target_os = "macos") { m.platform } else { m.control };
        let typed = k.key_char.clone().filter(|c| !cmd && !m.alt && !c.chars().any(char::is_control));
        cx.stop_propagation();
        cx.notify();
        if self.page_settings.is_some() {
            return self.page_key(&k.key, cmd, m.shift, typed.as_deref(), cx);
        }
        if self.sync_pins.is_some() {
            return self.sync_key(&k.key, cmd, m.shift, cx);
        }
        if self.variables.is_some() {
            return self.variables_key(&k.key, cmd, m.shift, typed.as_deref(), cx);
        }
        if self.bulk.is_some() {
            return self.bulk_key(&k.key, cmd, m.shift, typed.as_deref(), cx);
        }
        if self.prompt.is_some() {
            return self.prompt_key(&k.key, typed, window, cx);
        }
        if self.ui.command_palette.is_open {
            return self.palette_key(&k.key, typed, window, cx);
        }
        if self.ui.export_dialog.is_open {
            if k.key == "escape" {
                self.ui.apply_local(&UiAction::CloseExportDialog);
            }
            return;
        }
        if self.symbol_browser.is_open {
            return self.symbol_browser_key(&k.key, typed, window, cx);
        }
        if self.ui.nets.is_open && self.ui.nets.typing && self.mode() == EditorMode::Pcb && self.ui.nets.key(&k.key, typed.as_deref()) {
            return;
        }
        if self.annotate_dialog.is_open {
            if k.key == "escape" {
                self.annotate_dialog.is_open = false;
                self.refocus = true;
            }
            return;
        }
        if self.fields.is_some() {
            return self.fields_key(&k.key, cmd, m.shift, typed.as_deref(), cx);
        }
        if self.assign.is_some() {
            return self.assign_key(&k.key, cmd, m.shift, typed.as_deref(), cx);
        }
        if self.printing.is_some() {
            return self.print_key(&k.key, cmd, m.shift, typed.as_deref(), cx);
        }
        if self.statistics.is_some() {
            return self.statistics_key(&k.key, cmd, cx);
        }
        if self.back_annotation.is_some() {
            return self.back_annotation_key(&k.key, cx);
        }
        if self.update_pcb_dialog.is_open {
            if k.key == "escape" {
                self.update_pcb_dialog.is_open = false;
                self.refocus = true;
            }
            return;
        }
        if self.board_setup.is_open {
            let (action, clip) = self.board_setup.key(&k.key, cmd, m.shift, typed.as_deref());
            match clip {
                Some(board_setup::Clip::Copy(text)) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
                Some(board_setup::Clip::Paste) => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        self.board_setup.paste(&text);
                    }
                }
                None => {}
            }
            if let Some(action) = action {
                self.handle_board_setup(action, cx);
            }
            return;
        }
        if self.spice_sim.is_open {
            if k.key == "escape" {
                self.spice_sim.is_open = false;
                self.spice_sim.running = false;
                self.spice_run_seq = self.spice_run_seq.wrapping_add(1);
                self.refocus = true;
            }
            return;
        }
        if self.mode() == EditorMode::Schematic {
            if m.alt && k.key == "backspace" {
                if let Some(parent_file) = self.hierarchy.leave_sheet() {
                    self.open(parent_file, None, cx);
                }
                return;
            }
            if !cmd && !m.alt && !m.shift && k.key == "p" {
                self.open_symbol_browser(true, cx);
                return;
            }
        }
        if self.mode() == EditorMode::Footprint && !self.libraries.contains_key(&EditorMode::Footprint)
            && cmd && !m.shift && !m.alt && k.key == "n" {
            return self.new_footprint(cx);
        }
        if !m.alt && self.turn_key(&k.key, cmd, m.shift, typed.as_deref()) {
            return;
        }
        if !m.alt && self.plan_key(&k.key, cmd, m.shift, cx) {
            return;
        }
        let kind = if self.mode() == EditorMode::Schematic { Kind::Schematic } else { Kind::Pcb };
        // The other pages have keys of their own.
        let drawing = matches!(self.mode(), EditorMode::Schematic | EditorMode::Pcb);
        let command = keymap::command(kind, &k.key, cmd, m.shift, m.alt);
        // Esc first ends what the person is doing, then the review.
        if command == Some(Command::Cancel) && drawing && self.drop_origin() {
            return cx.notify();
        }
        if command == Some(Command::Cancel) && drawing && self.review_is_last() {
            return self.dismiss_review(cx);
        }
        match command {
            Some(command) if drawing || command.of_panes() || matches!(command, Command::Palette | Command::Page(_)) => self.run(command, window, cx),
            _ => cx.propagate(),
        }
    }
    /// Keys while something is turned by hand. False for those that mean what they always do.
    fn turn_key(&mut self, key: &str, cmd: bool, shift: bool, typed: Option<&str>) -> bool {
        let Ok(sheet) = self.sheet() else { return false };
        let Some(turn) = sheet.tools.turning_mut() else { return false };
        match turn.key(key, cmd, shift, typed) {
            Pressed::Pass => return false,
            Pressed::Edit => {}
            Pressed::Cancel => sheet.tools.cancel(),
            Pressed::Accept => {
                let edits = sheet.tools.end_turn();
                self.commit(edits);
            }
        }
        self.sync();
        true
    }
    fn prompt_key(&mut self, key: &str, typed: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = &mut self.prompt else { return };
        self.pictured.over = None;
        match key {
            "escape" => self.prompt = None,
            "enter" => {
                self.answer(window, cx);
                self.sync();
            }
            "backspace" => {
                prompt.value = prompt.said(&prompt.value);
                prompt.value.pop();
                (prompt.typed, prompt.at) = (true, None);
                prompt.preview();
            }
            "down" => prompt.step(1),
            "up" => prompt.step(-1),
            "tab" => {
                if let Ask::Option(option) = prompt.ask.clone() {
                    let value = prompt.answer();
                    self.set_option(&option, &value);
                    let (board, mils) = (self.mode() == EditorMode::Pcb, self.ui.status_bar.use_mils);
                    let Ok(sheet) = self.sheet() else { return };
                    let all = tool_options::typed(&sheet.tools, board);
                    let next = all.iter().position(|o| *o == option).map_or(0, |i| (i + 1) % all.len());
                    if let Some(next) = all.get(next).cloned() {
                        let value = next.value(&mut sheet.tools, mils);
                        self.ask(Ask::Option(next), value);
                    }
                    self.sync();
                } else if let Ask::Property { id, fields, index } = prompt.ask.clone() {
                    let (value, new_net) = (prompt.answer(), prompt.makes_net());
                    let mut fields = fields;
                    if fields[index].1 != value {
                        let key = if new_net { crate::engine::NEW_NET.to_owned() } else { fields[index].0.clone() };
                        self.set_property(id, key, value.clone());
                        fields[index].1 = value;
                    }
                    let index = (index + 1) % fields.len();
                    let value = fields[index].1.clone();
                    self.ask(Ask::Property { id, fields, index }, value);
                    self.sync();
                }
            }
            _ => {
                if let Some(typed) = typed {
                    // The first key replaces the value there was. Backspace edits it instead.
                    if matches!(prompt.ask, Ask::Option(_) | Ask::Property { .. } | Ask::SheetPage { .. } | Ask::SheetFile { .. } | Ask::SheetPin { .. } | Ask::Unfold { .. } | Ask::SwapPin { .. } | Ask::ClassName { .. }) && !prompt.typed {
                        prompt.value.clear();
                    }
                    prompt.value.push_str(&typed);
                    (prompt.typed, prompt.at) = (true, None);
                    prompt.preview();
                }
            }
        }
    }
    fn palette_key(&mut self, key: &str, typed: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let palette = &mut self.ui.command_palette;
        let count = palette.filtered().len();
        match key {
            "escape" => {
                palette.close();
                self.refocus = true;
            }
            "enter" => {
                let id = palette.filtered().get(palette.selected_index).map(|c| c.id.clone());
                if let Some(id) = id {
                    self.act(UiAction::ExecuteCommand(id), window, cx);
                }
            }
            "down" if count > 0 => palette.selected_index = (palette.selected_index + 1) % count,
            "up" if count > 0 => palette.selected_index = (palette.selected_index + count - 1) % count,
            "backspace" => {
                let mut query = palette.query.clone();
                query.pop();
                palette.set_query(query);
            }
            _ => {
                if let Some(c) = typed {
                    palette.set_query(format!("{}{c}", palette.query));
                }
            }
        }
    }

    pub fn run(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        self.message = None;
        self.ui.status_bar.takeover_banner = None;
        // Anything but a step or a look around gives up a turn by hand.
        let goes_on = matches!(command, Command::Rotate | Command::RotateBack | Command::RotateFreely | Command::ZoomIn | Command::ZoomOut | Command::Fit
            | Command::FitSelection | Command::GridNext | Command::GridPrevious | Command::Units | Command::ResetOrigin | Command::Comment);
        if !goes_on && let Ok(sheet) = self.sheet() && sheet.tools.turning().is_some() {
            sheet.tools.cancel();
        }
        let result = self.run_inner(command, window, cx);
        self.say(result);
        self.sync();
        cx.notify();
    }
    fn run_inner(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        use Command::*;
        if let Some(library) = self.libraries.get(&self.mode()).cloned() {
            match command {
                Save => return {
                    // It shows its own reason when it cannot.
                    library.update(cx, |l, cx| l.save(cx));
                    Ok(())
                },
                Undo => return {
                    library.update(cx, |l, cx| l.undo(cx));
                    Ok(())
                },
                Redo => return {
                    library.update(cx, |l, cx| l.redo(cx));
                    Ok(())
                },
                ImportGraphics => return {
                    library.update(cx, |l, cx| l.open_import(cx));
                    Ok(())
                },
                _ => {}
            }
        }
        match command {
            Palette => {
                self.focus.focus(window);
                self.ui.command_palette.open();
            }
            Print => self.open_print(cx)?,
            Export => {
                self.ui.apply_local(&UiAction::OpenExportDialog);
            }
            Units => {
                self.ui.apply_local(&UiAction::ToggleUnits);
            }
            GridNext => self.ui.status_bar.cycle_grid(),
            GridPrevious => self.ui.status_bar.step_grid(false),
            Page(mode) => self.enter(mode, cx),
            SplitRight | SplitDown => self.show_beside(tabs::Beside::Same, command == SplitDown, window, cx)?,
            Beside(mode) => self.show_beside(tabs::Beside::Partner(mode), false, window, cx)?,
            ClosePane => {
                let id = self.id();
                self.close_leaf(id, window, cx);
            }
            NextPane => self.next_pane(window, cx),
            NextTab | PreviousTab => self.step_tab(command == PreviousTab, cx),
            CloseTab => {
                let at = self.tab_at();
                self.close_tab(at, window, cx);
            }
            Undo => self.history(false)?,
            Redo => self.history(true)?,
            Open => self.project.update(cx, |p, cx| p.ask_file(cx)),
            Save => self.save()?,
            SaveAs => self.ask_save_as(cx)?,
            Cut | Copy => {
                self.copy(command == Cut, cx)?;
            }
            CopyText => self.copy_text(cx)?,
            SelectGroup => self.select_group()?,
            SelectConnection => self.select_connection()?,
            SelectUnconnected => self.select_unconnected()?,
            RepeatLast => self.repeat_last()?,
            AutoplaceFields => self.autoplace_fields()?,
            GrabUnconnected => self.grab_unconnected()?,
            MoveEach => self.move_each()?,
            UnfillAll => self.unfill(true)?,
            MergeZones => self.merge_zones()?,
            CutZone | SimilarZone => self.zone_from(command == CutZone)?,
            CopyZone => self.copy_zone()?,
            AddCorner | RemoveCorner => self.change_corner(command == AddCorner)?,
            MoveExactly => self.open_bulk(bulk::Kind::Move)?,
            PositionRelative => self.open_bulk(bulk::Kind::Relative)?,
            CreateArray => self.open_bulk(bulk::Kind::Array)?,
            ImportGraphics => {
                self.open_bulk(bulk::Kind::Import)?;
                self.ask_drawing(cx);
            }
            SelectNet | DeselectNet => self.select_net(command == SelectNet)?,
            Unroute => self.unroute()?,
            DeleteFull => self.delete_full()?,
            ToggleLock => self.lock(None)?,
            Lock | Unlock => self.lock(Some(command == Lock))?,
            WidthNext | WidthPrevious => self.step_size(false, command == WidthNext)?,
            ViaNext | ViaPrevious => self.step_size(true, command == ViaNext)?,
            LayerNext | LayerPrevious => self.step_layer(command == LayerNext)?,
            // Ctrl+V is the micro via while a track is drawn, as in KiCad.
            Paste | MicroVia if self.sheet()?.tools.routing() => self.via_by(routing::Sort::Micro, None)?,
            MicroVia | BlindVia => self.via_by(if command == BlindVia { routing::Sort::Blind } else { routing::Sort::Micro }, None)?,
            ViaTo(sort) => self.ask_via(sort)?,
            StackHere => self.stack_at_end()?,
            StackPlace => self.place_stack()?,
            StackFrom => self.stack_from()?,
            Paste => self.paste(cx)?,
            Label => self.ask(Ask::Label(LabelKind::Local), ""),
            GlobalLabel => self.ask(Ask::Label(LabelKind::Global), ""),
            HierLabel => self.ask(Ask::Label(LabelKind::Hier), ""),
            ClassFlag => self.ask(Ask::Label(LabelKind::Flag), ""),
            Sheet => self.ask_sheet()?,
            SheetPin => self.ask_sheet_pin()?,
            AllSheetPins => self.all_sheet_pins()?,
            CleanSheetPins => self.clean_sheet_pins()?,
            SyncSheetPins => self.open_sync()?,
            NetClass => self.ask_class()?,
            NextUnit => self.place_next_unit()?,
            BusEntry => {
                self.schematic_only()?;
                self.sheet()?.tools.set_mode(Mode::BusEntry);
            }
            Unfold => self.ask_unfold()?,
            SwapPlaces => self.swap_places()?,
            SwapPins => self.ask_swap(false)?,
            OnPins(what) => self.put_on_pins(what)?,
            Delete if self.drop_sheet_pins()? => {}
            SwapPinLabels => self.ask_swap(true)?,
            SwapUnitLabels => self.swap_unit_labels()?,
            ChangeText(to) => self.change_texts(to)?,
            Text => {
                self.board_sizes()?;
                self.ask(Ask::Text, "");
            }
            Picture => self.ask_picture(cx)?,
            DrillMap => self.add_drill_map()?,
            DrillChart => self.hold_table("drill_chart", "drill chart")?,
            StackupTable => self.hold_table("stackup_table", "stackup table")?,
            TextBox | Table | Barcode | Point => {
                match self.mode() {
                    EditorMode::Pcb => self.board_sizes()?,
                    EditorMode::Schematic if !matches!(command, Barcode | Point) => { self.sheet()?; }
                    _ => return Err("Open a board first".into()),
                }
                match command {
                    Table => self.sheet()?.tools.set_mode(Mode::Plate(Plate::Table, String::new())),
                    Point => self.sheet()?.tools.set_mode(Mode::Plate(Plate::Point, String::new())),
                    TextBox => self.ask(Ask::Option(Opt::Written(Some(Plate::TextBox))), ""),
                    _ => self.ask(Ask::Option(Opt::Written(Some(Plate::Barcode))), ""),
                }
            }
            Place => {
                self.sheet()?;
                if self.mode() == EditorMode::Schematic {
                    self.open_symbol_browser(false, cx);
                } else {
                    self.ask(Ask::Part, "");
                }
            }
            UpdatePcb => self.open_update_pcb_dialog(),
            UpdateSchematic => self.open_back_annotation(),
            PlanView => self.plan_action(UiAction::TogglePlanView, cx),
            Comment => self.comment_key(cx)?,
            Find => self.open_find()?,
            FindNext => self.find_next(cx)?,
            Replace => self.open_replace()?,
            ChangeSymbol => self.open_change_symbol(cx)?,
            UpdateSymbols => self.open_symbols(None)?,
            ChangeFootprint => self.open_change_footprint()?,
            UpdateFootprints => self.open_parts(None)?,
            PlanCorridor => self.plan_action(UiAction::DrawPlan { plane: false }, cx),
            PlanPlane => self.plan_action(UiAction::DrawPlan { plane: true }, cx),
            Highlight => {
                let sheet = self.sheet()?;
                let id = match sheet.view.cursor {
                    Some(at) => sheet.doc.hit_seen(at, 5. / sheet.view.px_per_mm(), &sheet.scene)?,
                    None => None,
                };
                // Over empty space it clears.
                let net = match id {
                    Some(id) => sheet.doc.properties(id)?.into_iter().find(|p| p.0 == "Net").map(|p| p.1),
                    None => None,
                };
                sheet.highlight(net.as_deref())?;
                self.ui.layers.highlighted_net = net;
            }
            FillZones => {
                if self.mode() != EditorMode::Pcb {
                    return Err("Only a board has zones".into());
                }
                self.fill_zones(None, None, 0, cx);
            }
            Properties => self.open_bulk(bulk::Kind::Own)?,
            _ => {
                if command == StepBack && self.unroute_segment()? {
                    return Ok(());
                }
                if matches!(command, Delete | Move | Drag | DragFree | Rotate | RotateBack | RotateFreely | Flip | FlipVertical) {
                    self.leave_locked()?;
                }
                let edits = self.tool_command(command, window)?;
                self.apply(&edits)?;
                self.after_zone(&edits);
            }
        }
        Ok(())
    }
    /// Commands that act on the open sheet's tools or camera.
    fn tool_command(&mut self, command: Command, window: &Window) -> Result<Vec<Edit>, String> {
        use Command::*;
        let schematic = self.mode() == EditorMode::Schematic;
        // A symbol has only quarter turns.
        let own = if schematic { Default::default() } else { self.editing };
        let (sheet, filter) = self.picked()?;
        let turn = matches!(command, Rotate | RotateBack | RotateFreely);
        let mut stands = None;
        let center = if (turn || matches!(command, Flip | FlipVertical)) && *sheet.tools.mode() == Mode::Select && !sheet.tools.holding() && sheet.tools.turning().is_none() {
            let (tools, mut pick) = sheet.picking(filter);
            let ids = tools.chosen(&mut pick);
            let ordered = tools.in_order();
            if turn && !schematic && !ids.is_empty() {
                stands = Some(sheet.doc.orientation(&ordered)?);
            }
            if ids.is_empty() { None } else { sheet.pivot(&ids, turn)? }
        } else {
            None
        };
        if command == Command::Cancel {
            sheet.children.clear();
        }
        let net = match sheet.tools.selection.first().copied().filter(|_| command == Zone) {
            Some(id) => sheet.doc.properties(id)?.into_iter().find(|p| p.0 == "Net").map(|p| p.1).filter(|n| !n.is_empty()),
            None => None,
        };
        if matches!(command, Flip | FlipVertical) {
            let other = |l: &str| l.strip_prefix("F.").map(|r| format!("B.{r}")).or_else(|| Some(format!("F.{}", l.strip_prefix("B.")?)));
            sheet.tools.far = sheet.layers.iter().filter_map(|l| {
                let far = other(&l.name)?;
                Some((l.id, sheet.layers.iter().find(|l| l.name == far)?.color))
            }).collect();
        }
        let (seen, near) = (sheet.view.cursor, 3. / sheet.view.px_per_mm());
        let cursor = seen.unwrap_or_default();
        let style = matches!(command, Dimension | Line).then(|| dimensions::Style::of(sheet.doc.path()));
        let (tools, mut pick) = sheet.picking(filter);
        let mut edits = vec![];
        match command {
            Cancel if tools.bending() => edits = tools.finish(),
            Cancel => tools.cancel(),
            Finish => edits = tools.finish(),
            StepBack => tools.step_back(),
            Skip => _ = tools.skip(),
            Delete => edits = tools.delete(&mut pick),
            Move => tools.pick_up(false, false, &mut pick),
            Drag => tools.pick_up(true, false, &mut pick),
            DragFree => tools.pick_up_free(&mut pick),
            Duplicate => tools.pick_up(false, true, &mut pick),
            Rotate => edits = tools.rotate(own.step, center, stands, &mut pick),
            RotateBack => edits = tools.rotate(-own.step, center, stands, &mut pick),
            RotateFreely => {
                if let (Some(pivot), Some(at)) = (center, stands) {
                    // Nearer than that a pixel would swing it wildly.
                    tools.turn_freely(pivot, at, seen.filter(|p| (p[0] - pivot[0]).hypot(p[1] - pivot[1]) > near));
                }
            }
            Flip => edits = tools.flip(center, own.flip, &mut pick),
            FlipVertical => edits = tools.flip(center, Mirror::Vertical, &mut pick),
            Wire => tools.set_mode(Mode::Wire { bus: false }),
            Bus => tools.set_mode(Mode::Wire { bus: true }),
            Junction => tools.set_mode(Mode::Junction),
            NoConnect => tools.set_mode(Mode::NoConnect),
            Route => tools.set_mode(Mode::Route),
            RoutePair => tools.set_mode(Mode::Pair),
            TuneLength | TunePair | TuneSkew => {
                tools.tune.partner = command == TuneSkew;
                tools.tune.pair = command == TunePair;
                tools.set_mode(Mode::Tune);
                tools.guide(cursor, &mut pick);
            }
            Via => tools.via(cursor, &mut pick),
            // While a track is drawn the key puts a via and goes on, as in KiCad.
            LayerToggle if tools.routing() => tools.via(cursor, &mut pick),
            LayerToggle => tools.layer = if tools.layer == FRONT { BACK } else { FRONT }.into(),
            Posture => {
                tools.swap_posture();
                tools.guide(cursor, &mut pick);
            }
            RuleArea if schematic => {
                tools.zone.keepout = Some(Keepout::default());
                tools.set_mode(Mode::Zone);
            }
            Zone | RuleArea => {
                // On the active layer, whatever it is. On copper it takes the net of what is selected.
                tools.zone.layers.retain(|l| *l != tools.layer);
                if command == Zone {
                    tools.zone.net = net.unwrap_or_else(|| std::mem::take(&mut tools.zone.net));
                }
                tools.zone.keepout = (command == RuleArea).then(|| tools.zone.keepout.take().unwrap_or_else(Keepout::default));
                tools.set_mode(Mode::Zone);
            }
            Line => {
                tools.dimensions = style.unwrap_or_default();
                tools.follow_layer();
                tools.set_mode(Mode::Graphic(GraphicKind::Line));
            }
            Measure => tools.set_mode(Mode::Measure),
            Dimension => {
                tools.dimensions = style.unwrap_or_default();
                tools.set_mode(Mode::Dimension(dimensions::Kind::Aligned));
            }
            FrontLayer | BackLayer => {
                let next = if command == FrontLayer { FRONT } else { BACK };
                if tools.routing() {
                    tools.go_to(next.into(), cursor, &mut pick);
                } else {
                    tools.layer = next.into();
                }
            }
            SelectAll => {
                let all = [f64::NEG_INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::INFINITY];
                tools.selection = pick.within(all, true).into_iter().collect();
            }
            _ => {}
        }
        if let Some(e) = pick.error.take() {
            return Err(e);
        }
        match command {
            Fit => sheet.view.fit(sheet.scene.bounds()),
            FitSelection => sheet.view.fit(sheet.scene.selection_bounds().unwrap_or(sheet.scene.bounds())),
            ZoomIn | ZoomOut => {
                let factor = if command == ZoomIn { 1.3 } else { 1. / 1.3 };
                sheet.view.zoom(window.mouse_position(), factor);
            }
            ResetOrigin => sheet.view.origin = sheet.view.cursor.map_or([0.; 2], |c| sheet.view.snap(c)),
            _ => {}
        }
        Ok(edits)
    }

    /// A click in the chrome.
    fn act(&mut self, action: UiAction, window: &mut Window, cx: &mut Context<Self>) {
        self.message = None;
        self.focus.focus(window);
        self.refocus = true;
        match action {
            UiAction::SwitchMode(mode) => self.enter(mode, cx),
            UiAction::SelectTool(tool) => return self.run(tool_command(tool), window, cx),
            UiAction::ExecuteCommand(id) => {
                self.ui.command_palette.close();
                match id.as_str() {
                    "sch.place_power" => {
                        self.open_symbol_browser(true, cx);
                        cx.notify();
                        return;
                    }
                    "sch.hierarchy" => {
                        self.toggle_tree();
                        cx.notify();
                        return;
                    }
                    _ => {}
                }
                match palette(&id) {
                    Some(Entry::Spice) => {
                        let root = self.schematic_root_path();
                        if self.spice_sim.source_schematic.as_ref() != root.as_ref() {
                            self.spice_run_seq = self.spice_run_seq.wrapping_add(1);
                            self.spice_sim.source_schematic = root;
                            self.spice_sim.analysis_overridden = false;
                            self.spice_sim.deck.clear();
                            self.spice_sim.result = None;
                            self.spice_sim.error = None;
                            self.spice_sim.running = false;
                        }
                        if self.spice_sim.open() {
                            let check = cx.background_executor().spawn(async { SpiceSimState::check_ngspice() });
                            cx.spawn(async move |this, cx| {
                                let ready = check.await;
                                let _ = this.update(cx, |this, cx| {
                                    this.spice_sim.checked(ready);
                                    if this.spice_sim.is_open {
                                        cx.notify();
                                    }
                                });
                            }).detach();
                        }
                        cx.notify();
                        return;
                    }
                    Some(Entry::PageSettings) => return self.open_page(cx),
                    Some(Entry::Fields) => {
                        let opened = self.open_fields();
                        self.say(opened);
                        cx.notify();
                        return;
                    }
                    Some(Entry::OlderVersion) => {
                        let opened = self.open_older(cx);
                        self.say(opened);
                        cx.notify();
                        return;
                    }
                    Some(Entry::Calculator) => {
                        self.refocus = false;
                        let guest = crate::editors::split::calculator_guest(self.theme, cx);
                        self.group.put(self.id(), false, crate::editors::split::Leaf::Guest(guest), cx);
                        let (group, shown) = (self.group.clone(), self.group.active.get());
                        window.defer(cx, move |window, cx| group.focus(shown, window, cx));
                        cx.notify();
                        return;
                    }
                    Some(Entry::Statistics) => {
                        let opened = self.open_statistics(cx);
                        self.say(opened);
                        cx.notify();
                        return;
                    }
                    Some(Entry::Assign) => {
                        let opened = self.open_assign(cx);
                        self.say(opened);
                        cx.notify();
                        return;
                    }
                    Some(Entry::SheetPage) => {
                        let asked = self.ask_page(None);
                        self.say(asked);
                        cx.notify();
                        return;
                    }
                    Some(Entry::Variables) => {
                        let opened = self.open_variables();
                        self.say(opened);
                        cx.notify();
                        return;
                    }
                    Some(Entry::Bulk(kind)) => {
                        let opened = self.open_bulk(kind);
                        self.say(opened);
                        cx.notify();
                        return;
                    }
                    Some(Entry::Origin(origin, back)) => {
                        let done = if back { self.put_origin(origin, [0.; 2]) } else { self.take_origin(origin) };
                        self.say(done);
                        self.sync();
                        cx.notify();
                        return;
                    }
                    Some(Entry::Reshape(act)) => {
                        let done = self.reshape(act);
                        self.say(done);
                        self.sync();
                        cx.notify();
                        return;
                    }
                    Some(entry @ (Entry::Zone(_) | Entry::Unfill)) => {
                        let done = if let Entry::Zone(to) = entry { self.order_zone(to) } else { self.unfill(false) };
                        self.say(done);
                        self.sync();
                        cx.notify();
                        return;
                    }
                    Some(Entry::Align(op)) => {
                        self.align_selection(op);
                        cx.notify();
                        return;
                    }
                    Some(Entry::Run(command)) => return self.run(command, window, cx),
                    Some(Entry::Act(action)) => return self.act(action, window, cx),
                    None => self.message = Some(format!("{id} is not available")),
                }
            }
            UiAction::Undo => return self.run(Command::Undo, window, cx),
            UiAction::Redo => return self.run(Command::Redo, window, cx),
            UiAction::Save => return self.run(Command::Save, window, cx),
            UiAction::SaveAs => return self.run(Command::SaveAs, window, cx),
            UiAction::ZoomFit => return self.run(Command::Fit, window, cx),
            UiAction::UpdatePcbFromSchematic => {
                self.open_update_pcb_dialog();
                cx.notify();
                return;
            }
            UiAction::NextTheme => {
                let preset = self.theme.preset.next();
                self.set_theme(Theme::from_preset(preset), cx);
                self.message = Some(match preset.remember() {
                    Ok(()) => format!("{} theme", preset.label()),
                    Err(why) => format!("{} theme, for now only: {why}", preset.label()),
                });
                return;
            }
            UiAction::CrossProbe => {
                self.cross_probe(cx);
                cx.notify();
                return;
            }
            UiAction::OpenBoardSetup => {
                self.open_board_setup();
                cx.notify();
                return;
            }
            UiAction::ZoomIn | UiAction::ZoomOut => {
                if let Ok(sheet) = self.sheet() {
                    let ([x, y], scale) = sheet.view.camera();
                    let factor = if action == UiAction::ZoomIn { 1.3 } else { 1. / 1.3 };
                    sheet.view.set_camera([x, y], scale * factor);
                }
            }
            UiAction::Annotate => {
                self.open_annotate_dialog();
                cx.notify();
                return;
            }
            UiAction::RunErc | UiAction::RunDrc => {
                let mode = if action == UiAction::RunErc { EditorMode::Schematic } else { EditorMode::Pcb };
                self.enter(mode, cx);
                self.check(mode, None, cx);
            }
            UiAction::Export(format) => {
                self.ui.export_dialog.is_open = true;
                return self.export(format, PathBuf::from(self.ui.export_dialog.output_dir.clone()), None, cx);
            }
            UiAction::SetProperty { item_id, key, value } => {
                let value = value.display(false);
                self.set_property(item_id, key, value);
            }
            UiAction::HighlightNet(ref net) => {
                let result = self.sheet().and_then(|s| s.highlight(net.as_deref()));
                if result.is_ok() {
                    self.ui.apply_local(&action);
                }
                self.say(result);
            }
            UiAction::EditProperty { item_id, key, value } => {
                let value = if value == several::DIFFERENT { String::new() } else { value };
                let ask = Ask::Property { id: item_id, fields: vec![(key, value.clone())], index: 0 };
                self.ask(ask, value);
            }
            UiAction::FocusViolation { id, x_mm, y_mm } => {
                self.ui.apply_local(&action);
                let panel = &self.ui.erc_drc;
                let mode = if panel.kind == ui::ViolationKind::Erc { EditorMode::Schematic } else { EditorMode::Pcb };
                if let Some(sheet) = panel.violations.iter().find(|v| v.id == id).and_then(|v| v.sheet.as_ref()) {
                    self.message = Some(format!("This is on sheet {sheet}: open it from the Project page"));
                    return cx.notify();
                }
                if self.mode() != mode {
                    self.enter(mode, cx);
                }
                if let Ok(sheet) = self.sheet() {
                    let scale = sheet.view.px_per_mm().max(20.);
                    sheet.view.set_camera([x_mm, y_mm], scale);
                }
            }
            UiAction::ClearReviewFocus
            | UiAction::ZoomToReviewFocus
            | UiAction::CycleReviewDim
            | UiAction::ToggleReviewNet(_)
            | UiAction::FocusReviewCallout { .. } => self.review_action(action, cx),
            UiAction::TogglePlanView | UiAction::PickPlanItem { .. } | UiAction::DecidePlan(_) | UiAction::DrawPlan { .. } | UiAction::AddPlanNote
            | UiAction::SplitPlanGroup | UiAction::StepPlan { .. } | UiAction::RunPlan(_) => self.plan_action(action, cx),
            UiAction::SetActiveLayer(ref name) => {
                if let Ok(sheet) = self.sheet() {
                    sheet.tools.layer = name.clone();
                }
                self.ui.apply_local(&action);
            }
            _ => {
                self.ui.apply_local(&action);
                self.list_nets();
                if matches!(action, UiAction::TogglePanel(ui::PanelId::NetInspector)) {
                    self.inspect_nets();
                }
                self.watch_plan(cx);
                if matches!(action, UiAction::ToggleObjectVisibility(_)) {
                    let veiled = ui::layers_panel::veiled(&self.ui.layers.objects);
                    if let Ok(sheet) = self.sheet() {
                        sheet.scene.veiled = veiled;
                    }
                }
                if matches!(action, UiAction::ToggleLayerVisibility(_) | UiAction::ApplyLayerPreset(_)) {
                    let panel = &self.ui.layers;
                    let mode = self.ui.toolbar.mode;
                    if let Some(sheet) = self.sheets.get_mut(&mode) {
                        sheet.scene.hidden = sheet
                            .layers
                            .iter()
                            .filter(|l| !panel.is_layer_visible(&l.name))
                            .map(|l| l.id)
                            .collect();
                    }
                }
            }
        }
        self.sync();
        cx.notify();
    }

    /// Keeps agents out from finding what is under the mouse until it has been changed, and starts
    /// from what is really there.
    fn my_turn(&mut self) -> Option<agents::Turn> {
        let sheet = self.sheet().ok()?;
        let result = sheet.doc.turn().and_then(|turn| Ok((turn, sheet.catch_up()?)));
        match result {
            Ok((turn, changed)) => {
                self.stale_3d |= changed && self.mode() == EditorMode::Pcb;
                Some(turn)
            }
            Err(e) => {
                self.message = Some(e);
                None
            }
        }
    }
    /// Bring the canvas up to date with agents' edits, off this thread.
    fn follow_later(&mut self, cx: &mut Context<Self>) {
        let mode = self.mode();
        if self.reading || !std::mem::take(&mut self.behind) {
            return;
        }
        let Some(sheet) = self.sheets.get_mut(&mode) else { return };
        // Net class colours can wait until the person has finished an edit.
        let colours_only = !sheet.doc.behind().unwrap_or(true);
        self.reading = true;
        cx.spawn(async move |this, cx| {
            if colours_only {
                cx.background_executor().timer(Duration::from_millis(250)).await;
            }
            let Ok(Some(reader)) = this.update(cx, |this, _| {
                let sheet = this.sheets.get(&mode);
                this.reading = sheet.is_some();
                sheet.map(|s| s.doc.reader())
            }) else { return };
            let began = Instant::now();
            let read = cx.background_executor().spawn(async move { reader.read() }).await;
            let took = began.elapsed();
            let _ = this.update(cx, |this, cx| {
                match (read, this.sheets.get_mut(&mode)) {
                    (Ok(read), Some(sheet)) => sheet.doc.install(read),
                    // Closed meanwhile, or the next look says what is wrong.
                    (Err(e), _) => eprintln!("Reading agents' edits: {e}"),
                    _ => {}
                }
                this.sync();
                this.update_3d(cx);
                this.expire_later(cx);
                cx.notify();
            });
            // Agents waited for the read; leave them as long again.
            cx.background_executor().timer(took.max(Duration::from_millis(4))).await;
            let _ = this.update(cx, |this, cx| {
                this.reading = false;
                this.follow_later(cx);
            });
        })
        .detach();
    }
    fn mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window);
        cx.notify();
        if e.button != MouseButton::Left {
            if e.button == MouseButton::Right && let Ok(sheet) = self.sheet() && sheet.tools.turning().is_some() {
                sheet.tools.cancel();
                return self.sync();
            }
            self.panning = Some(e.position);
            return;
        }
        let _turn = self.my_turn();
        let Ok(sheet) = self.sheet() else { return };
        let raw = sheet.view.pointer(e.position);
        let at = sheet.meant(raw, Mods { shift: e.modifiers.shift, ctrl: e.modifiers.secondary() });
        let mods = Mods { shift: e.modifiers.shift, ctrl: e.modifiers.secondary() };
        sheet.children.clear();
        if self.aim_origin(raw, mods, true) {
            return self.sync();
        }
        if self.click_plan(raw, at, mods.shift, e.click_count) {
            return self.sync();
        }
        let Ok((sheet, filter)) = self.picked() else { return };
        let (tools, mut pick) = sheet.picking(filter);
        let edits = tools.down(raw, at, e.click_count, mods, &mut pick);
        let error = pick.error;
        self.message = error;
        self.commit(edits);
        self.sync();
    }
    fn mouse_move(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let from = if matches!(e.pressed_button, Some(MouseButton::Middle | MouseButton::Right)) {
            self.panning.replace(e.position)
        } else {
            self.panning = None;
            None
        };
        let Ok(sheet) = self.sheet() else { return };
        if let Some(from) = from {
            let d = e.position - from;
            sheet.view.pan([f32::from(d.x) as f64, f32::from(d.y) as f64]);
        }
        let raw = sheet.view.pointer(e.position);
        let at = sheet.meant(raw, Mods { shift: e.modifiers.shift, ctrl: e.modifiers.secondary() });
        let threshold = 4. / sheet.view.px_per_mm();
        if self.aim_origin(raw, Mods { shift: e.modifiers.shift, ctrl: e.modifiers.secondary() }, false) {
            self.sync();
            return cx.notify();
        }
        if self.drag_plan(raw, at, threshold, e.pressed_button == Some(MouseButton::Left)) {
            self.sync();
            return cx.notify();
        }
        let schematic = self.mode() == EditorMode::Schematic;
        let Ok(sheet) = self.sheet() else { return };
        sheet.tools.keeps_wires = schematic;
        self.see_start(raw, at, Mods { shift: e.modifiers.shift, ctrl: e.modifiers.secondary() }, e.pressed_button.is_none());
        let Ok(sheet) = self.sheet() else { return };
        sheet.tools.moved_to(raw, at, threshold);
        if let Some(turn) = sheet.tools.turning_mut() {
            turn.point(raw);
        }
        if let Some(ids) = sheet.tools.dragged() {
            match sheet.doc.pulled(&ids) {
                Ok(pulled) => sheet.tools.pull(pulled),
                Err(why) => self.message = Some(why),
            }
        }
        let Ok(sheet) = self.sheet() else { return };
        if !schematic && let Err(why) = sheet.drag_along() {
            self.message = Some(why);
        }
        let Ok(sheet) = self.sheet() else { return };
        if sheet.tools.guided() {
            if let Ok((sheet, filter)) = self.picked() {
                let (tools, mut pick) = sheet.picking(filter);
                tools.any_way = e.modifiers.secondary();
                tools.guide(raw, &mut pick);
                if pick.error.is_some() {
                    self.message = pick.error;
                }
            }
        }
        self.see_hover(raw, e.pressed_button.is_none());
        self.sync();
        cx.notify();
    }
    /// Shows where a click would start a wire.
    fn see_start(&mut self, raw: XY, at: XY, mods: Mods, up: bool) {
        let on = self.editing.start_wires && self.mode() == EditorMode::Schematic;
        let Ok((sheet, filter)) = self.picked() else { return };
        let (tools, mut pick) = sheet.picking(filter);
        tools.self_starting = on;
        let idle = on && up && mods == Mods::default() && tools.mode() == &Mode::Select && !tools.busy() && !tools.on_grip(raw, pick.tolerance);
        tools.start = if idle { pick.start_at(raw, at) } else { None };
    }
    fn mouse_up(&mut self, e: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.drop_plan() {
            self.sync();
            return cx.notify();
        }
        let _turn = self.my_turn();
        let Ok((sheet, filter)) = self.picked() else { return };
        let raw = sheet.view.pointer(e.position);
        let at = sheet.meant(raw, Mods { shift: e.modifiers.shift, ctrl: e.modifiers.secondary() });
        let (tools, mut pick) = sheet.picking(filter);
        let edits = tools.up(at, &mut pick);
        if pick.error.is_some() {
            self.message = pick.error;
        }
        self.commit(edits);
        self.say_pins();
        self.sync();
        cx.notify();
    }
    /// The angle of what is turned by hand, beside it. A click marks it to type another.
    fn angle_field(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let sheet = self.sheets.get(&self.mode())?;
        let turn = sheet.tools.turning()?;
        let theme = &self.theme;
        let [w, h] = sheet.view.size_px()?;
        let at = sheet.view.seen_at(turn.pivot);
        // As far off as what turns reaches at any angle, so that the field stays where it is.
        let far = sheet.scene.bounds_of(&turn.ids).map_or(0., |[x, y, r, b]| {
            [[x, y], [r, y], [r, b], [x, b]].iter().map(|c| (c[0] - turn.pivot[0]).hypot(c[1] - turn.pivot[1])).fold(0., f64::max)
        });
        let off = (far * sheet.view.px_per_mm() / 2f64.sqrt() + 8.).clamp(32., 144.);
        let place = |at: f64, wide: f64, all: f64| {
            let most = (all - wide - 2.).max(2.);
            let first = if at + off > most && at > all / 2. { at - off - wide } else { at + off };
            first.round().clamp(2., most)
        };
        let text = div().flex().items_center().text_color(theme.text());
        let text = match turn.parts() {
            None => text.child(turn.readout()),
            Some([before, marked, after]) => {
                let caret = || div().w(px(1.)).h(px(16.)).bg(theme.accent());
                text.child(before)
                    .child(if marked.is_empty() { caret() } else { div().bg(theme.accent()).text_color(theme.canvas_bg()).child(marked) })
                    .child(after)
            }
        };
        Some(
            div()
                .id("angle-field")
                .absolute()
                .left(px(place(at[0], 88., w) as f32))
                .top(px(place(at[1], 28., h) as f32))
                .min_w(px(88.))
                .h(px(28.))
                .px_2()
                .flex()
                .items_center()
                .justify_center()
                .occlude()
                .cursor_text()
                .bg(theme.raise())
                .border_1()
                .border_color(if turn.valid() && !turn.typing() { theme.line() } else if turn.valid() { theme.accent() } else { theme.warn() })
                .child(text.child("°"))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    if let Ok(sheet) = this.sheet() && let Some(turn) = sheet.tools.turning_mut() {
                        turn.select_all();
                    }
                    cx.notify();
                })),
        )
    }
    /// KiCad's defaults: the wheel zooms, Shift scrolls up and down, Ctrl sideways. A trackpad pans.
    fn scroll(&mut self, e: &ScrollWheelEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Ok(sheet) = self.sheet() else { return };
        let (dx, dy, wheel) = match e.delta {
            ScrollDelta::Lines(d) => (d.x as f64 * 40., d.y as f64 * 40., true),
            ScrollDelta::Pixels(d) => (f32::from(d.x) as f64, f32::from(d.y) as f64, false),
        };
        match (wheel, e.modifiers.shift, e.modifiers.secondary()) {
            (true, true, _) => sheet.view.pan([0., dy + dx]),
            (true, _, true) => sheet.view.pan([dy + dx, 0.]),
            (true, ..) | (false, _, true) => sheet.view.zoom(e.position, 1.0035f64.powf(dy)),
            _ => sheet.view.pan([dx, dy]),
        }
        self.sync();
        cx.notify();
    }

    // IPC

    fn serve(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let requests = self.ipc.drain_requests();
        // Redrawing the old document would hold up the new one.
        let only_opening =
            !requests.is_empty() && requests.iter().all(|r| matches!(r.command, IpcCommand::Open { .. }));
        for request in requests {
            self.handle(request, window, cx);
        }
        if only_opening {
            return;
        }
        for sheet in self.sheets.values_mut() {
            if sheet.doc.changed_on_disk() && !std::mem::replace(&mut sheet.warned, true) {
                let name = sheet.doc.path().display();
                self.message = Some(format!("{name} changed on disk. Use Save As to keep your edits, or reopen the file to load the changes."));
            }
            sheet.look = true;
        }
        self.sync();
        self.expire_later(cx);
        self.update_3d(cx);
        cx.notify();
        // Agents may have changed what another pane shows.
        let peers = self.other_panes();
        cx.defer(move |cx| peers.iter().for_each(|p| p.update(cx, |p, cx| p.look_again(cx))));
    }
    /// A dialog, a list or a question is over the page.
    fn overlaid(&self) -> bool {
        self.prompt.is_some()
            || self.ui.command_palette.is_open
            || self.ui.export_dialog.is_open
            || self.symbol_browser.is_open
            || self.annotate_dialog.is_open
            || self.fields.is_some()
            || self.assign.is_some()
            || self.printing.is_some()
            || self.older.is_some()
            || self.statistics.is_some()
            || self.update_pcb_dialog.is_open
            || self.back_annotation.is_some()
            || self.spice_sim.is_open
            || self.page_settings.is_some()
            || self.bulk.is_some()
            || self.variables.is_some()
            || self.sync_pins.is_some()
            || self.board_setup.is_open
    }
    fn handle(&mut self, request: IpcEnvelope, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(&request.command, IpcCommand::Raw { cmd, .. } if matches!(cmd.as_str(), "plan.select" | "plan.view_state")) {
            return self.route_plan(request, cx);
        }
        if matches!(&request.command, IpcCommand::Raw { cmd, .. } if cmd == "action.run") {
            return self.route_action(request, window, cx);
        }
        if let IpcCommand::Raw { cmd, params } = &request.command
            && let Some(cmd) = crate::ipc::review::command(cmd)
        {
            return self.review_request(cmd, params.clone(), request, cx);
        }
        let Some((request, settled)) = self.for_transaction(request, window, cx) else { return };
        // A document that only another pane has open.
        if !settled
            && let Some(name) = request.document.as_deref()
            && self.target(Some(name), false).is_err()
            && let Some(pane) = self.other_panes().into_iter().find(|p| p.read(cx).target(Some(name), false).is_ok())
        {
            return window.defer(cx, move |window, cx| pane.update(cx, |p, cx| p.handle(request, window, cx)));
        }
        let result = match request.command.clone() {
            IpcCommand::Open { path } => return self.open(path, Some(request), cx),
            IpcCommand::Export { format, output_dir } => {
                let Some(format) = export_format(&format) else {
                    return request.reply_err(format!("Unknown export format {format}"));
                };
                return self.export(format, output_dir, Some(request), cx);
            }
            // Pouring takes seconds, so nobody waits for it unless it belongs to a transaction.
            IpcCommand::EditApply { op, .. } if op == "fill_zones" && request.tx_id.is_none() => {
                let actor = request.actor.clone().unwrap_or_else(|| "agent".into());
                if self.target(request.document.as_deref(), true) == Ok(EditorMode::Pcb) && actor != HUMAN_ACTOR_ID {
                    return self.fill_zones(Some(actor), Some(request), 0, cx);
                }
                let from = (request.actor.clone(), request.document.clone(), None);
                self.answer_ipc(request.command.clone(), from)
            }
            IpcCommand::RunErc => return self.check(EditorMode::Schematic, Some(request), cx),
            IpcCommand::RunDrc => return self.check(EditorMode::Pcb, Some(request), cx),
            IpcCommand::RenderCapture { mode, out_path, width, height } => {
                return self.capture(&mode, out_path, width, height, request, cx);
            }
            command => {
                let from = (request.actor.clone(), request.document.clone(), request.tx_id);
                self.answer_ipc(command, from)
            }
        };
        match result {
            Ok(value) => request.reply_ok(value),
            Err(e) => request.reply_err(e),
        }
    }
    /// Hold the same reentrant turn as the native IPC bridge across all sheets.
    /// A person may have edited a sheet or taken a lease since staging.
    fn commit_sheets(&mut self, tx: &Transaction) -> Result<(), String> {
        if tx.pending.is_empty() {
            return Ok(());
        }
        let _turn = self.sheets.get_mut(&EditorMode::Schematic).ok_or("Schematic closed")?.doc.turn()?;
        let mut sheets: HashMap<_, _> = self.open_schematics()
            .map(|s| (s.doc.path().to_owned(), s)).collect();
        for p in &tx.pending {
            let sheet = sheets.get_mut(&p.path).ok_or("A transaction sheet was closed")?;
            let _guard = sheet.doc.turn()?;
            if sheet.doc.revision() != p.revision || sheet.doc.written_elsewhere() {
                return Err(format!("{} changed during the transaction", p.path.display()));
            }
            let (ids, area) = sheet.reach(&p.edit);
            sheet.shared.allows(&tx.actor, &ids, area)?;
        }
        let mut applied = Vec::new();
        let result = (|| -> Result<(), String> {
            for p in &tx.pending {
                let sheet = sheets.get_mut(&p.path).unwrap();
                if let Some((project, instance)) = &p.instance {
                    sheet.doc.show_copy(project, instance)?;
                }
                let before = sheet.doc.revision();
                let made = sheet.doc.apply_actor(&tx.actor, &p.edit)?;
                // A no-op created no history entry. Undoing it would pop an earlier edit.
                if sheet.doc.revision() != before {
                    applied.push((p, made));
                }
            }
            Ok(())
        })();
        let mut failures = Vec::new();
        if let Err(reason) = result {
            failures.push(reason);
            for (p, _) in applied.iter().rev() {
                if let Err(e) = sheets.get_mut(&p.path).unwrap().doc.undo_actor(&tx.actor) {
                    failures.push(format!("Rollback failed on {}: {e}", p.path.display()));
                }
            }
        } else {
            for (p, made) in applied {
                let sheet = sheets.get_mut(&p.path).unwrap();
                let area = sheet.reach(&p.edit).1;
                sheet.shared.record(&tx.actor, op_name(&p.edit), made);
                sheet.shared.mark(&tx.actor, area);
            }
        }
        for path in tx.pending.iter().map(|p| &p.path).collect::<HashSet<_>>() {
            if let Err(e) = sheets.get_mut(path).unwrap().refresh() {
                failures.push(format!("Refresh failed on {}: {e}", path.display()));
            }
        }
        if failures.is_empty() { Ok(()) } else { Err(failures.join("; ")) }
    }
    fn close(&mut self, id: u64, actor: &str) -> Result<Transaction, String> {
        match self.transactions.get(&id) {
            Some(tx) if tx.actor == actor => Ok(self.transactions.remove(&id).expect("just found")),
            _ => Err("No such transaction".into()),
        }
    }
    /// The document a request means. One that changes a document must name it when two are open,
    /// so an agent never edits whichever tab the person has turned to.
    fn target(&self, document: Option<&str>, changes: bool) -> Result<EditorMode, String> {
        let modes = [EditorMode::Schematic, EditorMode::Pcb];
        let open = |m: &EditorMode| self.sheets.contains_key(m);
        if let Some(name) = document {
            return modes
                .into_iter()
                .filter(open)
                .find(|m| {
                    let path = self.sheets[m].doc.path();
                    Path::new(name) == path
                        || path.file_name().is_some_and(|f| f == name)
                        || match m {
                            EditorMode::Pcb => matches!(name, "pcb" | "board"),
                            _ => matches!(name, "sch" | "schematic"),
                        }
                })
                .ok_or_else(|| format!("{name} is not open"));
        }
        let mut found = modes.into_iter().filter(open);
        match (found.next(), found.next()) {
            (None, _) => Err("No document is open".into()),
            (Some(only), None) => Ok(only),
            _ if changes => Err("Two documents are open: name one in \"document\"".into()),
            _ if open(&self.mode()) => Ok(self.mode()),
            _ => Ok(EditorMode::Pcb),
        }
    }
    fn answer_ipc(
        &mut self,
        command: IpcCommand,
        (actor, document, tx): (Option<String>, Option<String>, Option<u64>),
    ) -> Result<Value, String> {
        use IpcCommand::*;
        let done = || Ok(json!({}));
        let changes = !matches!(
            command,
            CameraGet | CameraSet { .. } | CameraFit | SelectionGet | SelectionSet { .. } | HighlightSet { .. }
                | HighlightClear | MarkersSet { .. } | MarkersClear | SubscribeEvents { .. }
        );
        // Resolve only known hierarchy nodes, never a caller-supplied file on disk.
        let mut document = document;
        if let EditApply { params, .. } = &command
            && let Some(path) = params.get("sheet_path")
        {
            let path = path.as_str().ok_or("Expected a schematic sheet path")?;
            let tree = self.hierarchy.tree.as_ref().ok_or("No schematic hierarchy is open")?;
            let mut matches = tree.nodes.iter().filter(|n| n.instance_path == path
                || tree.kicad_instance_path(n) == path || n.name == path || n.file == Path::new(path)
                || n.file.file_name().is_some_and(|f| f == path));
            let node = matches.next().ok_or("Unknown schematic sheet")?;
            if matches.next().is_some() {
                return Err("Ambiguous sheet name, specify the instance path".into());
            }
            if let Some(name) = document.as_deref()
                && !sheet_document_matches(tree, node, name)
            {
                return Err("The sheet does not match the requested document".into());
            }
            let (file, instance) = (node.file.clone(), node.instance_path.clone());
            self.activate_schematic_sync(&file, Some(&instance))?;
            document = Some(file.to_string_lossy().into_owned());
        }
        // If IPC names a parked schematic sheet, swap it into the active Schematic slot transparently.
        if let Some(doc_name) = document.as_deref() {
            let parked_match = self
                .parked_schematics
                .keys()
                .find(|p| Path::new(doc_name) == p.as_path() || p.file_name().is_some_and(|f| f == doc_name))
                .cloned();
            if let Some(parked_path) = parked_match {
                let _ = self.activate_parked_schematic(&parked_path);
            }
        }
        let target = self.target(document.as_deref(), changes);
        macro_rules! sheet {
            () => {{
                let mode = target.clone()?;
                self.sheets.get_mut(&mode).ok_or("That document is not open")?
            }};
        }
        // An agent that gives no name still has its own undo, apart from the person's.
        let actor = actor.unwrap_or_else(|| "agent".into());
        if actor == HUMAN_ACTOR_ID {
            return Err("\"human\" is the person at the editor; use another actor name".into());
        }
        match command {
            Ping => Ok(json!("pong")),
            Version => Ok(json!({ "editor": env!("CARGO_PKG_VERSION"), "format": 10, "capabilities": ["review-view"] })),
            Timings => {
                let t = self.ui.status_bar.timings;
                Ok(json!({
                    "window_ms": t.t_window_ms, "first_frame_ms": t.t_first_frame_ms,
                    "loaded_ms": t.t_board_loaded_ms, "ipc_ready_ms": t.t_ipc_ready_ms,
                }))
            }
            Save => sheet!().doc.save().and_then(|_| done()),
            SaveAs { path } => {
                let mode = target?;
                self.save_as(mode, path).and_then(|_| done())
            }
            CameraGet => {
                let view = &sheet!().view;
                let (center, scale) = view.camera();
                Ok(json!({ "center_mm": center, "px_per_mm": scale, "viewport_px": view.size_px() }))
            }
            CameraSet { center_mm, px_per_mm } => {
                if sheet!().view.set_camera(center_mm, px_per_mm) {
                    done()
                } else {
                    Err("The camera is out of range".into())
                }
            }
            CameraFit => {
                let sheet = sheet!();
                sheet.view.fit(sheet.scene.bounds());
                done()
            }
            SelectionGet => {
                let sheet = sheet!();
                let ids = sheet.tools.in_order();
                let children: Vec<_> = sheet.children.iter()
                    .map(|c| json!({ "uuid": c.uuid, "number": c.number, "parent": sheet.doc.uuid(c.parent).ok() })).collect();
                Ok(json!({ "uuids": sheet.uuids(&ids), "ids": ids, "children": children }))
            }
            SelectionSet { ids } => {
                let mode = target?;
                let first_try = self
                    .sheets
                    .get_mut(&mode)
                    .ok_or("That document is not open")?
                    .select(ids.clone());
                if let Err(err) = first_try {
                    // Root-to-child schematic cross-probing (including multi-instance sheets):
                    if mode == EditorMode::Schematic && ids.len() == 1 {
                        if let Address::Name(raw) = &ids[0] {
                            let (ref_part, _pin_part) = raw
                                .split_once('.')
                                .map_or((raw.as_str(), None), |(r, p)| (r, Some(p)));
                            let found = self
                                .hierarchy
                                .tree
                                .as_ref()
                                .and_then(|t| t.resolve_reference(ref_part).into_iter().next());
                            if let Some(loc) = found {
                                self.activate_schematic_sync(&loc.sheet_file, Some(&loc.instance_path))?;
                                let sheet = self
                                    .sheets
                                    .get_mut(&EditorMode::Schematic)
                                    .ok_or("That document is not open")?;
                                // Try original address first, then symbol UUID fallback for multi-instance refs.
                                let selected = sheet.select(ids.clone()).or_else(|_| {
                                    sheet.select(vec![Address::Name(loc.symbol_uuid.clone())])
                                });
                                selected?;
                                if let Some(bounds) = sheet.scene.selection_bounds() {
                                    sheet.view.fit(bounds);
                                }
                                return done();
                            }
                        }
                    }
                    return Err(err);
                }
                done()
            }
            HighlightSet { net: Some(net), .. } => {
                sheet!().highlight(Some(&net))?;
                self.ui.layers.highlighted_net = Some(net);
                done()
            }
            HighlightSet { ids, net: None } => {
                let sheet = sheet!();
                let ids = sheet.resolve(ids)?.into_iter().collect();
                sheet.light((ids, Default::default()));
                done()
            }
            HighlightClear => {
                sheet!().highlight(None)?;
                self.ui.layers.highlighted_net = None;
                done()
            }
            MarkersSet { markers } => {
                sheet!().scene.markers =
                    markers.iter().map(|m| canvas::Marker { at: m.at, color: m.color }).collect();
                done()
            }
            MarkersClear => {
                sheet!().scene.markers.clear();
                done()
            }
            TxBegin { .. } => {
                let mode = target?;
                let doc = &self.sheets.get(&mode).ok_or("That document is not open")?.doc;
                let (on, path) = (doc.handle(), doc.path().to_owned());
                if self.open_transaction(&actor, mode, on).is_some() {
                    return Err(format!("{actor} already has a transaction open"));
                }
                let id = transactions::next_number();
                self.transactions.insert(id, Transaction { actor, mode, on, path, edits: 0, pending: Vec::new() });
                Ok(json!({ "tx_id": id }))
            }
            TxCommit { tx_id } => {
                let tx = self.close(if tx_id == 0 { tx.unwrap_or(0) } else { tx_id }, &actor)?;
                self.commit_sheets(&tx)?;
                Ok(json!({ "edits": tx.edits }))
            }
            TxRollback { tx_id } => {
                let tx = self.close(if tx_id == 0 { tx.unwrap_or(0) } else { tx_id }, &actor)?;
                // Schematic edits are still pending. Only board edits have live history.
                if tx.mode != EditorMode::Schematic {
                    for _ in 0..tx.edits {
                        self.history_agent(tx.mode, &actor, false)?;
                    }
                }
                Ok(json!({ "undone": tx.edits }))
            }
            UndoActor { actor_id } | RedoActor { actor_id } if actor_id != actor => {
                Err(format!("{actor} cannot undo {actor_id}'s work"))
            }
            Undo | UndoActor { .. } | Redo | RedoActor { .. } => {
                let mode = target?;
                self.history_free(mode, &actor)?;
                self.history_agent(mode, &actor, matches!(command, Redo | RedoActor { .. }))?;
                done()
            }
            SubscribeEvents { since_seq } => Ok(sheet!().shared.since(since_seq)),
            LeaseAcquire { label, bbox_mm, item_ids, op_label, .. } => {
                let sheet = sheet!();
                let ids = sheet.resolve(item_ids)?;
                let id = sheet.shared.lease(&actor, &label, bbox_mm, ids, &op_label)?;
                sheet.mirror().1?;
                Ok(json!({ "lease_id": id, "seconds": shared::LEASE.as_secs() }))
            }
            LeaseRelease { .. } => Ok(json!({ "released": sheet!().shared.coedit.release_lease(None, Some(&actor)) })),
            PresenceUpdate { label, cursor_mm, op_label, .. } => {
                sheet!().shared.cursor(ActorPresence {
                    actor_id: actor,
                    label,
                    cursor_mm,
                    op_label,
                    color_rgb: None,
                    updated_at: Instant::now(),
                });
                done()
            }
            // The document changed underneath, through the engine's own server.
            DeltaApply { op, added_ids, updated_ids, removed_ids, affected_bbox_mm, .. } => {
                let mode = target?;
                self.refresh(mode)?;
                let sheet = self.sheets.get_mut(&mode).ok_or("That document is not open")?;
                let ids = sheet.resolve(added_ids.into_iter().chain(updated_ids).collect())?;
                // These are gone, so only their old numbers can still mean anything.
                let removed = removed_ids.into_iter().filter_map(|a| if let Address::Id(id) = a { Some(id) } else { None });
                let area = affected_bbox_mm.or_else(|| sheet.bounds_of(&ids));
                sheet.shared.mark(&actor, area);
                sheet.shared.record(&actor, &op, ids.into_iter().chain(removed).collect());
                done()
            }
            EditApply { op, mut params } => {
                let fields = params.as_object_mut().ok_or("params must be an object")?;
                fields.insert("op".into(), op.into());
                let mode = target?;
                let sheet = self.sheets.get_mut(&mode).ok_or("That document is not open")?;
                if mode == EditorMode::Schematic && let Some((project, path)) = self.hierarchy.active_instance() {
                    sheet.doc.show_copy(&project, &path)?;
                }
                let bad = |e: serde_json::Error| e.to_string();
                if let Some(ids) = fields.get_mut("ids") {
                    *ids = json!(sheet.resolve(serde_json::from_value(ids.take()).map_err(bad)?)?);
                }
                if let Some(id) = fields.get_mut("id") {
                    *id = json!(sheet.resolve(vec![serde_json::from_value(id.take()).map_err(bad)?])?[0]);
                }
                let edit: Edit = serde_json::from_value(params).map_err(bad)?;
                let ids = self.apply_agent(mode, &actor, tx, &edit)?;
                let uuids = self.sheets.get(&mode).map(|s| s.uuids(&ids));
                let mut reply = json!({ "ids": ids, "uuids": uuids });
                if tx.is_some() && mode == EditorMode::Schematic {
                    reply["staged"] = json!(true);
                }
                Ok(reply)
            }
            // What and where the named items are.
            Raw { cmd, params } if cmd == "items.get" => {
                let sheet = sheet!();
                let named = params.get("ids").cloned().unwrap_or_default();
                let ids = sheet.resolve(serde_json::from_value(named).map_err(|e| e.to_string())?)?;
                let mut found = Vec::new();
                for id in ids {
                    let (kind, locked) = sheet.doc.kind(id)?;
                    let fields: serde_json::Map<String, Value> =
                        sheet.doc.properties(id)?.into_iter().map(|(k, v, _)| (k, v.into())).collect();
                    let area = sheet.scene.items().iter().filter(|i| i.id == id).map(|i| i.bounds());
                    let uuid = sheet.doc.uuid(id).ok();
                    found.push(json!({
                        "id": id, "uuid": uuid, "kind": kind, "locked": locked,
                        "bbox_mm": area.reduce(shared::union), "properties": fields,
                    }));
                }
                Ok(json!({ "items": found }))
            }
            Raw { cmd, .. } => Err(format!("Unknown command {cmd}")),
            Open { .. } | Export { .. } | RenderCapture { .. } | RunErc | RunDrc => unreachable!("answered in handle"),
        }
    }
    fn capture(
        &mut self,
        mode: &str,
        out: PathBuf,
        width: u32,
        height: u32,
        request: IpcEnvelope,
        cx: &mut Context<Self>,
    ) {
        if mode == "3d" {
            let read = match self.board_3d() {
                Ok(read) => read,
                Err(e) => return request.reply_err(e),
            };
            cx.background_executor()
                .spawn(async move {
                    let made = read().and_then(|b| viewer3d::Viewer3dView::new(b).capture_png(&out, width, height));
                    match made {
                        Ok(_) => request.reply_ok(json!({ "path": out })),
                        Err(e) => request.reply_err(e),
                    }
                })
                .detach();
            return;
        }
        let shown = self.target(request.document.as_deref(), false).map(|m| &self.sheets[&m]);
        let (scene, camera) = match shown {
            Ok(sheet) => (sheet.scene.clone(), sheet.view.camera()),
            Err(e) => return request.reply_err(e),
        };
        cx.background_executor()
            .spawn(async move {
                let made = canvas::capture_png(&scene, camera, width, height)
                    .and_then(|png| std::fs::write(&out, png).map_err(|e| format!("{}: {e}", out.display())));
                match made {
                    Ok(()) => request.reply_ok(json!({ "path": out })),
                    Err(e) => request.reply_err(e),
                }
            })
            .detach();
    }

    fn note(&self) -> Option<String> {
        if let Some(path) = &self.loading {
            return Some(format!("Opening {}", path.display()));
        }
        match self.mode() {
            EditorMode::Schematic | EditorMode::Pcb if !self.sheets.contains_key(&self.mode()) => {
                Some(format!("No {} is open", self.mode().label()))
            }
            EditorMode::Viewer3D if self.viewer.is_none() => Some("No board is open".into()),
            EditorMode::Symbol | EditorMode::Footprint if !self.libraries.contains_key(&self.mode()) => {
                let kind = if self.mode() == EditorMode::Symbol { "symbol library" } else { "footprint" };
                Some(format!("Open a {kind} from the Project page"))
            }
            _ => None,
        }
    }
}

/// `path` with the ending of `old`, unless it has that already.
fn with_ending_of(mut path: PathBuf, old: &Path) -> PathBuf {
    if let Some(ending) = old.extension().filter(|e| path.extension() != Some(e)) {
        path.as_mut_os_string().push(".");
        path.as_mut_os_string().push(ending);
    }
    path
}

fn tool_command(tool: ToolKind) -> Command {
    match tool {
        ToolKind::Select => Command::Cancel,
        ToolKind::Move => Command::Move,
        ToolKind::Drag => Command::Drag,
        ToolKind::Rotate => Command::Rotate,
        ToolKind::Flip => Command::Flip,
        ToolKind::Delete => Command::Delete,
        ToolKind::PlaceSymbol | ToolKind::PlaceFootprint => Command::Place,
        ToolKind::Wire => Command::Wire,
        ToolKind::Bus => Command::Bus,
        ToolKind::Label => Command::Label,
        ToolKind::Sheet => Command::Sheet,
        ToolKind::RouteTrack => Command::Route,
        ToolKind::RoutePair => Command::RoutePair,
        ToolKind::TuneLength => Command::TuneLength,
        ToolKind::PlaceVia => Command::Via,
        ToolKind::DrawZone => Command::Zone,
        ToolKind::RuleArea => Command::RuleArea,
        ToolKind::FillZones => Command::FillZones,
        ToolKind::DrawGraphic => Command::Line,
        ToolKind::PlaceText => Command::Text,
        ToolKind::Duplicate => Command::Duplicate,
        ToolKind::Properties => Command::Properties,
        ToolKind::Measure => Command::Measure,
        ToolKind::Dimension => Command::Dimension,
    }
}

enum Entry {
    Spice,
    PageSettings,
    Fields,
    Assign,
    OlderVersion,
    Calculator,
    Statistics,
    Bulk(bulk::Kind),
    Variables,
    SheetPage,
    Zone(zones::Order),
    Reshape(reshape::Act),
    /// Put an origin with the next click, or back in the corner.
    Origin(origins::Origin, bool),
    Unfill,
    Align(AlignOp),
    Run(Command),
    Act(UiAction),
}
/// The command palette's ids.
fn palette(id: &str) -> Option<Entry> {
    use Entry::*;
    if let Some(op) = AlignOp::from_palette_id(id) {
        return Some(Align(op));
    }
    let mode = |m| Some(Act(UiAction::SwitchMode(m)));
    let export = |f| Some(Act(UiAction::Export(f)));
    Some(Run(match id {
        "file.open" => Command::Open,
        "file.save" => Command::Save,
        "file.save_as" => Command::SaveAs,
        "tools.bom" => return Some(Fields),
        "tools.assign_footprints" => return Some(Assign),
        "file.export_older" => return Some(OlderVersion),
        "tools.board_statistics" => return Some(Statistics),
        "tools.text_variables" => return Some(Variables),
        "tools.spice" | "sch.spice" | "sim.run" => return Some(Spice),
        "tools.pcb_calculator" => return Some(Calculator),
        "edit.sheet_page" => return Some(SheetPage),
        "file.print" => Command::Print,
        "file.export" => Command::Export,
        "file.export_gerbers" => return export(ui::ExportFormat::Gerbers),
        "file.export_drill" => return export(ui::ExportFormat::ExcellonDrill),
        "file.export_bom" => return export(ui::ExportFormat::BomCsv),
        "file.export_pos" => return export(ui::ExportFormat::PositionCpl),
        "file.export_ipc2581" => return export(ui::ExportFormat::Ipc2581),
        "file.export_ipcd356" => return export(ui::ExportFormat::IpcD356),
        "file.export_gencad" => return export(ui::ExportFormat::GenCad),
        "file.export_dxf" => return export(ui::ExportFormat::Dxf),
        "file.export_stats" => return export(ui::ExportFormat::Stats),
        "file.export_stackup" => return export(ui::ExportFormat::Stackup),
        "file.export_netlist" => return export(ui::ExportFormat::SchNetlist),
        "file.export_step" => return export(ui::ExportFormat::Step3d),
        "file.export_vrml" => return export(ui::ExportFormat::Vrml),
        "file.export_glb" => return export(ui::ExportFormat::Glb),
        "file.export_brep" => return export(ui::ExportFormat::Brep),
        "file.export_stl" => return export(ui::ExportFormat::Stl),
        "file.export_ply" => return export(ui::ExportFormat::Ply),
        "file.export_xao" => return export(ui::ExportFormat::Xao),
        "file.export_idf" => return export(ui::ExportFormat::Idf),
        "edit.undo" => Command::Undo,
        "edit.redo" => Command::Redo,
        "view.fit" => Command::Fit,
        "view.3d" => Command::Page(EditorMode::Viewer3D),
        "view.split_right" => Command::SplitRight,
        "view.split_down" => Command::SplitDown,
        "view.schematic_beside" => Command::Beside(EditorMode::Schematic),
        "view.board_beside" => Command::Beside(EditorMode::Pcb),
        "view.3d_beside" => Command::Beside(EditorMode::Viewer3D),
        "view.close_pane" => Command::ClosePane,
        "view.next_pane" => Command::NextPane,
        "view.next_tab" => Command::NextTab,
        "view.previous_tab" => Command::PreviousTab,
        "view.close_tab" => Command::CloseTab,
        "view.nets" => return Some(Act(UiAction::TogglePanel(ui::PanelId::NetInspector))),
        "view.plan" => return Some(Act(UiAction::TogglePanel(ui::PanelId::Plan))),
        "view.plan_view" => Command::PlanView,
        "plan.corridor" => Command::PlanCorridor,
        "plan.plane" => Command::PlanPlane,
        "file.page_settings" => return Some(PageSettings),
        "select.unconnected" => Command::SelectUnconnected,
        "edit.repeat" => Command::RepeatLast,
        "edit.autoplace" => Command::AutoplaceFields,
        "select.grab" => Command::GrabUnconnected,
        "tool.move_each" => Command::MoveEach,
        "layer.toggle" => Command::LayerToggle,
        "via.blind" => Command::BlindVia,
        "via.micro" => Command::MicroVia,
        "via.stack" => Command::StackPlace,
        "via.stack_here" => Command::StackHere,
        "via.stack_from" => Command::StackFrom,
        "via.to" => Command::ViaTo(routing::Sort::Through),
        "via.blind_to" => Command::ViaTo(routing::Sort::Blind),
        "via.micro_to" => Command::ViaTo(routing::Sort::Micro),
        "board.drill_origin" => return Some(Entry::Origin(origins::Origin::Drill, false)),
        "board.drill_origin_reset" => return Some(Entry::Origin(origins::Origin::Drill, true)),
        "board.grid_origin" => return Some(Entry::Origin(origins::Origin::Grid, false)),
        "board.grid_origin_reset" => return Some(Entry::Origin(origins::Origin::Grid, true)),
        "route.break" => return Some(Reshape(reshape::Act::Break)),
        "wire.slice" => return Some(Reshape(reshape::Act::Slice)),
        "shape.to_polygon" => return Some(Reshape(reshape::Act::Convert(reshape::To::Polygon))),
        "shape.to_outline" => return Some(Reshape(reshape::Act::Convert(reshape::To::Outline))),
        "shape.to_zone" => return Some(Reshape(reshape::Act::Convert(reshape::To::Zone))),
        "shape.to_rule_area" => return Some(Reshape(reshape::Act::Convert(reshape::To::RuleArea))),
        "shape.to_lines" => return Some(Reshape(reshape::Act::Convert(reshape::To::Lines))),
        "shape.to_tracks" => return Some(Reshape(reshape::Act::Convert(reshape::To::Tracks))),
        "shape.to_arc" => return Some(Reshape(reshape::Act::Convert(reshape::To::Arc))),
        "shape.simplify" => return Some(Reshape(reshape::Act::Mend(crate::editors::tools::Mend::Simplify { tolerance: 0.1 }))),
        "shape.heal" => return Some(Reshape(reshape::Act::Mend(crate::editors::tools::Mend::Heal { tolerance: 0.5 }))),
        "shape.create" => return Some(Bulk(bulk::Kind::Convert)),
        "shape.outset" => return Some(Bulk(bulk::Kind::Outset)),
        "shape.keep" => return Some(Reshape(reshape::Act::Keep)),
        "shape.fillet" => return Some(Reshape(reshape::Act::Corner(crate::editors::tools::Corner::Fillet { radius: 1. }))),
        "shape.chamfer" => return Some(Reshape(reshape::Act::Corner(crate::editors::tools::Corner::Chamfer { setback: 1. }))),
        "shape.dogbone" => return Some(Reshape(reshape::Act::Corner(crate::editors::tools::Corner::Dogbone { radius: 1. }))),
        "shape.extend" => return Some(Reshape(reshape::Act::Corner(crate::editors::tools::Corner::Extend))),
        "shape.merge" => return Some(Reshape(reshape::Act::Together(crate::editors::tools::Together::Merge))),
        "shape.subtract" => return Some(Reshape(reshape::Act::Together(crate::editors::tools::Together::Subtract))),
        "shape.intersect" => return Some(Reshape(reshape::Act::Together(crate::editors::tools::Together::Intersect))),
        "zone.raise" => return Some(Entry::Zone(zones::Order::Raise)),
        "zone.lower" => return Some(Entry::Zone(zones::Order::Lower)),
        "zone.top" => return Some(Entry::Zone(zones::Order::Top)),
        "zone.bottom" => return Some(Entry::Zone(zones::Order::Bottom)),
        "zone.unfill" => return Some(Entry::Unfill),
        "zone.unfill_all" => Command::UnfillAll,
        "zone.merge" => Command::MergeZones,
        "zone.cutout" => Command::CutZone,
        "zone.similar" => Command::SimilarZone,
        "zone.duplicate" => Command::CopyZone,
        "edit.add_corner" => Command::AddCorner,
        "edit.remove_corner" => Command::RemoveCorner,
        "edit.move_exactly" => Command::MoveExactly,
        "edit.position_relative" => Command::PositionRelative,
        "edit.array" => Command::CreateArray,
        "file.import_graphics" => Command::ImportGraphics,
        "edit.array_circle" => return Some(Bulk(bulk::Kind::Ring)),
        "edit.tracks_vias" => return Some(Bulk(bulk::Kind::Tracks)),
        "edit.text_graphics" => return Some(Bulk(bulk::Kind::Ink)),
        "edit.global_delete" => return Some(Bulk(bulk::Kind::Delete)),
        "edit.cleanup_graphics" => return Some(Bulk(bulk::Kind::Neaten)),
        "edit.cleanup_tracks" => return Some(Bulk(bulk::Kind::CleanUp)),
        "edit.pad" => return Some(Bulk(bulk::Kind::Pad)),
        "edit.teardrops" => return Some(Bulk(bulk::Kind::Drops)),
        "edit.swap_layers" => return Some(Bulk(bulk::Kind::Layers)),
        "file.editing_options" => return Some(Bulk(bulk::Kind::Options)),
        "file.board_setup" => return Some(Act(UiAction::OpenBoardSetup)),
        "edit.find" => Command::Find,
        "edit.find_next" => Command::FindNext,
        "edit.replace" => Command::Replace,
        "edit.change_symbol" => Command::ChangeSymbol,
        "tools.update_symbols" => Command::UpdateSymbols,
        "edit.change_footprint" => Command::ChangeFootprint,
        "tools.update_footprints" => Command::UpdateFootprints,
        "view.cross_probe" => return Some(Act(UiAction::CrossProbe)),
        "view.theme" => return Some(Act(UiAction::NextTheme)),
        "view.units" => Command::Units,
        "view.grid_style" => return Some(Act(UiAction::ToggleGridStyle)),
        "mode.project" => return mode(EditorMode::Project),
        "mode.schematic" => return mode(EditorMode::Schematic),
        "mode.pcb" => return mode(EditorMode::Pcb),
        "mode.symbol" => return mode(EditorMode::Symbol),
        "mode.footprint" => return mode(EditorMode::Footprint),
        "tool.select" => Command::Cancel,
        "tool.move" => Command::Move,
        "tool.drag" => Command::Drag,
        "tool.drag_free" => Command::DragFree,
        "tool.rotate" => Command::Rotate,
        "tool.rotate_freely" => Command::RotateFreely,
        "tool.flip" => Command::Flip,
        "tool.delete" => Command::Delete,
        "tool.place" => Command::Place,
        "tool.wire" => Command::Wire,
        "tool.label" => Command::Label,
        "tool.global_label" => Command::GlobalLabel,
        "tool.hier_label" => Command::HierLabel,
        "tool.class_flag" => Command::ClassFlag,
        "tool.sheet" => Command::Sheet,
        "tool.sheet_pin" => Command::SheetPin,
        "tool.sheet_pins" => Command::AllSheetPins,
        "edit.clean_sheet_pins" => Command::CleanSheetPins,
        "edit.sync_sheet_pins" => Command::SyncSheetPins,
        "edit.net_class" => Command::NetClass,
        "tool.next_unit" => Command::NextUnit,
        "tool.bus_entry" => Command::BusEntry,
        "tool.unfold_bus" => Command::Unfold,
        "edit.swap" => Command::SwapPlaces,
        "edit.swap_pins" => Command::SwapPins,
        "edit.swap_pin_labels" => Command::SwapPinLabels,
        "edit.swap_unit_labels" => Command::SwapUnitLabels,
        "pins.wire" => Command::OnPins(Helper::Wires),
        "pins.no_connect" => Command::OnPins(Helper::NoConnects),
        "pins.label" => Command::OnPins(Helper::Labels(LabelKind::Local)),
        "pins.hier_label" => Command::OnPins(Helper::Labels(LabelKind::Hier)),
        "pins.global_label" => Command::OnPins(Helper::Labels(LabelKind::Global)),
        "edit.to_label" => Command::ChangeText(Becomes::Label(LabelKind::Local)),
        "edit.to_global_label" => Command::ChangeText(Becomes::Label(LabelKind::Global)),
        "edit.to_hier_label" => Command::ChangeText(Becomes::Label(LabelKind::Hier)),
        "edit.to_class_flag" => Command::ChangeText(Becomes::Label(LabelKind::Flag)),
        "edit.to_text" => Command::ChangeText(Becomes::Text),
        "edit.to_text_box" => Command::ChangeText(Becomes::TextBox),
        "tool.bus" => Command::Bus,
        "tool.route" => Command::Route,
        "tool.route_pair" => Command::RoutePair,
        "tool.tune_length" => Command::TuneLength,
        "tool.tune_pair" => Command::TunePair,
        "tool.tune_skew" => Command::TuneSkew,
        "tool.via" => Command::Via,
        "tool.zone" => Command::Zone,
        "tool.rule_area" => Command::RuleArea,
        "tool.fill_zones" => Command::FillZones,
        "tool.graphic" => Command::Line,
        "tool.text" => Command::Text,
        "tool.text_box" => Command::TextBox,
        "tool.table" => Command::Table,
        "tool.barcode" => Command::Barcode,
        "tool.point" => Command::Point,
        "tool.drill_map" => Command::DrillMap,
        "tool.drill_chart" => Command::DrillChart,
        "tool.stackup_table" => Command::StackupTable,
        "tool.picture" => Command::Picture,
        "tool.duplicate" => Command::Duplicate,
        "edit.cut" => Command::Cut,
        "edit.copy" => Command::Copy,
        "edit.copy_text" => Command::CopyText,
        "edit.paste" => Command::Paste,
        "select.group" => Command::SelectGroup,
        "select.connection" => Command::SelectConnection,
        "select.net" => Command::SelectNet,
        "select.not_net" => Command::DeselectNet,
        "route.unroute" => Command::Unroute,
        "route.delete_full" => Command::DeleteFull,
        "edit.toggle_lock" => Command::ToggleLock,
        "edit.lock" => Command::Lock,
        "edit.unlock" => Command::Unlock,
        "route.width_next" => Command::WidthNext,
        "route.width_previous" => Command::WidthPrevious,
        "route.via_next" => Command::ViaNext,
        "route.via_previous" => Command::ViaPrevious,
        "view.layer_next" => Command::LayerNext,
        "view.layer_previous" => Command::LayerPrevious,
        "tool.measure" => Command::Measure,
        "tool.dimension" => Command::Dimension,
        "tool.mirror_vertical" => Command::FlipVertical,
        "tool.properties" => Command::Properties,
        "tools.annotate" => return Some(Act(UiAction::Annotate)),
        "tools.update_pcb" => Command::UpdatePcb,
        "tools.update_schematic" => Command::UpdateSchematic,
        "inspect.erc" => return Some(Act(UiAction::RunErc)),
        "inspect.drc" => return Some(Act(UiAction::RunDrc)),
        "review.clear_focus" => return Some(Act(UiAction::ClearReviewFocus)),
        "review.zoom_focus" => return Some(Act(UiAction::ZoomToReviewFocus)),
        "review.cycle_dim" => return Some(Act(UiAction::CycleReviewDim)),
        "review.toggle_callouts" => return Some(Act(UiAction::ToggleReviewCallouts)),
        _ => return None,
    }))
}

/// Every layer a fab needs: all copper, and both sides' mask, paste and silkscreen.
fn fabrication_layers<'a>(layers: impl Iterator<Item = (&'a str, bool)>) -> String {
    let made = |name: &str| name == "Edge.Cuts" || [".Mask", ".Paste", ".SilkS"].iter().any(|e| name.ends_with(e));
    layers.filter(|(name, copper)| *copper || made(name)).map(|l| l.0).collect::<Vec<_>>().join(",")
}

fn export_output_target(
    format: ui::ExportFormat,
    domain: &str,
    stem: &str,
    dir: &Path,
) -> (&'static str, PathBuf, bool) {
    use ui::ExportFormat::*;
    match format {
        Gerbers => ("gerbers", dir.to_path_buf(), true),
        ExcellonDrill => ("drill", dir.to_path_buf(), true),
        BomCsv => ("bom", dir.join(format!("{stem}.csv")), false),
        PositionCpl => ("pos", dir.join(format!("{stem}.pos")), false),
        Ipc2581 => ("ipc2581", dir.join(format!("{stem}.xml")), false),
        IpcD356 => ("ipcd356", dir.join(format!("{stem}.d356")), false),
        GenCad => ("gencad", dir.join(format!("{stem}.cad")), false),
        Pdf => (
            "pdf",
            if domain == "pcb" {
                dir.join(format!("{stem}.pcb.pdf"))
            } else {
                dir.join(format!("{stem}.pdf"))
            },
            false,
        ),
        Svg => {
            if domain == "pcb" {
                ("svg", dir.join(format!("{stem}.pcb.svg")), false)
            } else {
                ("svg", dir.to_path_buf(), true)
            }
        }
        Dxf => {
            if domain == "pcb" {
                ("dxf", dir.join(format!("{stem}.pcb.dxf")), false)
            } else {
                ("dxf", dir.to_path_buf(), true)
            }
        }
        Stats => ("stats", dir.join(format!("{stem}.stats.json")), false),
        Stackup => ("stackup", dir.join(format!("{stem}.stackup.csv")), false),
        SchNetlist => ("netlist", dir.join(format!("{stem}.net")), false),
        Step3d => ("step", dir.join(format!("{stem}.step")), false),
        Vrml => ("vrml", dir.join(format!("{stem}.wrl")), false),
        Glb => ("glb", dir.join(format!("{stem}.glb")), false),
        Brep => ("brep", dir.join(format!("{stem}.brep")), false),
        Stl => ("stl", dir.join(format!("{stem}.stl")), false),
        Ply => ("ply", dir.join(format!("{stem}.ply")), false),
        Xao => ("xao", dir.join(format!("{stem}.xao")), false),
        Idf => ("idf", dir.join(format!("{stem}.emn")), false),
        Render3dPng => ("render", dir.join(format!("{stem}.png")), false),
    }
}

fn schematic_export_target_set(
    root_path: &Path,
    cached_files: &[PathBuf],
) -> std::collections::HashSet<PathBuf> {
    let files: Vec<PathBuf> = if !cached_files.is_empty() {
        cached_files.to_vec()
    } else if let Ok(tree) = super::schematic_hierarchy::HierarchyTree::from_root(root_path) {
        tree.unique_files()
    } else {
        vec![root_path.to_path_buf()]
    };
    files
        .into_iter()
        .map(|p| std::fs::canonicalize(&p).unwrap_or(p))
        .collect()
}

fn has_dirty_schematic_in_target(
    target_set: &std::collections::HashSet<PathBuf>,
    unsaved: &[PathBuf],
) -> bool {
    unsaved.iter().any(|p| {
        let canon = std::fs::canonicalize(p).unwrap_or_else(|_| p.clone());
        target_set.contains(&canon)
    })
}

fn export_cli_extra_args<'a>(domain: &str, verb: &str, layers: &'a str) -> Vec<&'a str> {
    match (domain, verb) {
        // Left to itself gerbers writes outer copper only.
        ("pcb", "gerbers") => vec!["--layers", layers],
        // PCB PDF writes one inspectable layer per page into a single .pcb.pdf.
        ("pcb", "pdf") => vec!["--mode-multipage", "--layers", layers],
        // Explicit --mode-single keeps .pcb.svg / .pcb.dxf as single files rather than directories.
        ("pcb", "svg" | "dxf") => vec!["--mode-single", "--layers", layers],
        // Boards whose footprints reference .wrl models fail non-mesh/solid 3D export without --subst-models.
        ("pcb", "step" | "brep" | "stl" | "ply" | "xao") => vec!["--subst-models"],
        ("pcb", "stats") => vec!["--format", "json"],
        ("pcb", "stackup") => vec!["--format", "csv"],
        ("sch", "netlist") => vec!["--format", "kicadsexpr"],
        _ => vec![],
    }
}

type ExportSnapshot =
    std::collections::BTreeMap<std::ffi::OsString, (u64, Option<std::time::SystemTime>)>;

fn export_matches_ext(format: ui::ExportFormat, path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    match format {
        ui::ExportFormat::Gerbers => {
            matches!(
                ext.as_str(),
                "gbr" | "gbrjob" | "gtl" | "gbl" | "gts" | "gbs" | "gto" | "gbo" | "gtp" | "gbp"
            ) || ext
                .strip_prefix("gm")
                .or_else(|| ext.strip_prefix('g'))
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        }
        ui::ExportFormat::ExcellonDrill => matches!(ext.as_str(), "drl" | "xln" | "txt"),
        ui::ExportFormat::Svg => ext == "svg",
        ui::ExportFormat::Dxf => ext == "dxf",
        _ => true,
    }
}

fn export_snapshot(out: &Path, is_dir: bool, format: ui::ExportFormat) -> ExportSnapshot {
    let mut snap = ExportSnapshot::new();
    if !is_dir {
        if let Ok(m) = std::fs::metadata(out) {
            if m.is_file() {
                if let Some(name) = out.file_name() {
                    snap.insert(name.to_os_string(), (m.len(), m.modified().ok()));
                }
            }
        }
        return snap;
    }
    if let Ok(entries) = std::fs::read_dir(out) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !export_matches_ext(format, &path) {
                continue;
            }
            if let Ok(m) = entry.metadata() {
                if m.is_file() {
                    snap.insert(entry.file_name(), (m.len(), m.modified().ok()));
                }
            }
        }
    }
    snap
}

fn fresh_export_written(
    out: &Path,
    is_dir: bool,
    format: ui::ExportFormat,
    before: &ExportSnapshot,
    began: std::time::SystemTime,
) -> bool {
    let after = export_snapshot(out, is_dir, format);
    after.iter().any(|(name, &(len, mtime))| match before.get(name) {
        None => true,
        Some(&(old_len, old_mtime)) => {
            len != old_len || (mtime != old_mtime && mtime.is_some_and(|t| t >= began))
        }
    })
}

fn validate_and_persist_png(
    staged: &Path,
    out: &Path,
    width: u32,
    height: u32,
) -> Result<(), String> {
    let bytes = std::fs::read(staged)
        .map_err(|_| "render failed: no output PNG was written".to_string())?;
    let img = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
        .map_err(|e| format!("render produced invalid PNG: {e}"))?;
    if img.width() != width || img.height() != height {
        return Err(format!(
            "render produced {}x{} PNG, expected {}x{}",
            img.width(),
            img.height(),
            width,
            height
        ));
    }
    #[cfg(windows)]
    if out.exists() {
        let _ = std::fs::remove_file(out);
    }
    std::fs::rename(staged, out)
        .map_err(|e| format!("Cannot move rendered PNG to {}: {e}", out.display()))
}

fn run_blood_pcb_render(
    cli: &Path,
    board: &Path,
    out: &Path,
    width: u32,
    height: u32,
) -> Result<(), String> {
    let parent = out.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    let staging = tempfile::Builder::new()
        .prefix(".kb-render-")
        .tempdir_in(parent)
        .map_err(|e| format!("Cannot create render staging dir: {e}"))?;
    let staged = staging.path().join("render.png");

    let mut cmd = std::process::Command::new(cli);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let w = width.to_string();
    let h = height.to_string();
    let run = cmd
        .args(["pcb", "render", "-o"])
        .arg(&staged)
        .args(["--width", &w, "--height", &h])
        .arg(board)
        .env("BLOOD_KICAD_NO_BRIDGE", "1")
        .output()
        .map_err(|e| format!("{}: {e}", cli.display()))?;
    let said = String::from_utf8_lossy(&run.stderr);
    if !run.status.success() || said.contains("exited with status") {
        return Err(format!(
            "pcb render failed: {}",
            said.lines().next().unwrap_or("non-zero exit")
        ));
    }
    validate_and_persist_png(&staged, out, width, height)
}

fn export_format(name: &str) -> Option<ui::ExportFormat> {
    use ui::ExportFormat::*;
    Some(match name {
        "gerbers" | "gerber" => Gerbers,
        "drill" | "excellon" => ExcellonDrill,
        "bom" => BomCsv,
        "pos" => PositionCpl,
        "ipc2581" | "ipc-2581" => Ipc2581,
        "ipcd356" | "ipc-d-356" | "d356" => IpcD356,
        "gencad" | "cad" => GenCad,
        "pdf" => Pdf,
        "svg" => Svg,
        "dxf" => Dxf,
        "stats" => Stats,
        "stackup" => Stackup,
        "netlist" | "net" => SchNetlist,
        "step" => Step3d,
        "vrml" | "wrl" => Vrml,
        "glb" | "gltf" => Glb,
        "brep" => Brep,
        "stl" => Stl,
        "ply" => Ply,
        "xao" => Xao,
        "idf" | "emn" => Idf,
        "render" | "png" => Render3dPng,
        _ => return None,
    })
}

impl EntityInputHandler for KicadBloodPane {
    fn text_for_range(
        &mut self,
        _: std::ops::Range<usize>,
        _: &mut Option<std::ops::Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        self.accepts_text_input()
            .then_some(UTF16Selection { range: 0..0, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<std::ops::Range<usize>> {
        self.ime_marked_range()
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.ime_marked_utf16 > 0 {
            self.clear_ime_marked();
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_ime_marked();
        self.insert_text(text, window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        new_text: &str,
        _: Option<std::ops::Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_ime_marked(new_text);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _: std::ops::Range<usize>,
        element_bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(Bounds::new(element_bounds.origin, size(px(1.), px(18.))))
    }

    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}

fn filter_ime_text(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).collect()
}

impl Render for KicadBloodPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.draw_group(window, cx)
    }
}
impl KicadBloodPane {
    /// This pane without those beside it.
    pub(super) fn alone(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        self.keep_up(cx);
        if !self.painted {
            self.painted = true;
            let weak = cx.weak_entity();
            window.after_present(move |_, cx| {
                let _ = weak.update(cx, |this, cx| {
                    let ms = this.elapsed();
                    this.ui.status_bar.timings.t_first_frame_ms = Some(ms);
                    this.report("first_frame", ms);
                    cx.notify();
                });
            });
        }
        self.time_document(window, cx);
        self.follow_later(cx);
        if let Some(sheet) = self.sheets.get(&self.mode()) {
            // A document just opened has not been on the canvas, so it does not know the size yet.
            if let Some(frame) = self.canvas_frame.get() {
                sheet.view.measure(frame);
            }
            self.ui.status_bar.zoom_pct = sheet.view.px_per_mm() / 4. * 100.;
        }
        self.show_review();
        let overlay = self.overlaid();
        if let Some(older) = self.older.as_ref().map(|o| o.focus_handle(cx)).filter(|o| !o.contains_focused(window, cx)) {
            older.focus(window);
        }
        if !overlay && std::mem::take(&mut self.refocus) {
            match (self.mode(), self.libraries.get(&self.mode())) {
                (EditorMode::Project, _) => self.project.focus_handle(cx).focus(window),
                (_, Some(library)) => library.focus_handle(cx).focus(window),
                _ => self.focus.focus(window),
            }
        }
        self.ui.status_bar.drawing = matches!(self.mode(), EditorMode::Schematic | EditorMode::Pcb);
        // The main pane answers for all.
        let answers = if self.group.main.entity_id() == self.id() { None } else { self.group.main.upgrade() };
        self.ui.status_bar.ipc = match answers.as_ref().map_or(&self.ipc, |p| &p.read(cx).ipc).socket_path() {
            Some(p) => ui::status_bar::IpcStatus::Listening {
                socket: p.display().to_string(),
                tx_count: self.ipc.tx_count(),
            },
            None => ui::status_bar::IpcStatus::Disconnected,
        };
        let weak = cx.weak_entity();
        let cb: UiCallback = Rc::new(move |action, window, cx| {
            let _ = weak.update(cx, |this, cx| this.act(action, window, cx));
        });
        let tab_row = self.tab_row(cx);
        let tab_row_hidden = self.tab_count() == 0 && !self.group.is_split();
        let theme = &self.theme;
        let mode = self.mode();
        let strip = |text: String, color: Rgba| {
            div().px_2().py_1().bg(theme.raise()).border_1().border_color(theme.line()).text_color(color).child(text)
        };
        let mut middle = div().relative().flex_1().h_full().overflow_hidden().bg(theme.canvas_bg());
        if matches!(mode, EditorMode::Schematic | EditorMode::Pcb) {
            let frame = self.canvas_frame.clone();
            let measure = move |b: Bounds<Pixels>, window: &mut Window, _: &mut App| {
                let [x, y, w, h] = [b.origin.x, b.origin.y, b.size.width, b.size.height].map(|p| f32::from(p) as f64);
                // The zoom readout follows a fitted view, whose scale is known once this has a size.
                if frame.replace(Some([x, y, w, h])) != Some([x, y, w, h]) {
                    window.on_next_frame(|window, _| window.refresh());
                }
            };
            middle = middle.child(gpui::canvas(measure, |_, _, _, _| {}).absolute().size_full());
        }
        if let (EditorMode::Viewer3D, Some(viewer)) = (mode, &self.viewer) {
            // A native child surface would otherwise cover GPUI dialogs.
            viewer.update(cx, |v, _| {
                v.theme = *theme;
                if overlay { v.hide(); }
            });
            if !overlay {
                middle = middle.child(viewer.clone());
            }
        } else if mode == EditorMode::Project {
            middle = middle.child(self.project.clone());
        } else if let Some(library) = self.libraries.get(&mode) {
            middle = middle.child(library.clone());
        } else if let Some(sheet) = self.sheets.get(&mode) {
            middle = middle
                .cursor(CursorStyle::Crosshair)
                .child(canvas::render_themed(&sheet.view, &sheet.scene, theme))
                .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
                .on_mouse_down(MouseButton::Middle, cx.listener(Self::mouse_down))
                .on_mouse_down(MouseButton::Right, cx.listener(Self::mouse_down))
                .on_mouse_move(cx.listener(Self::mouse_move))
                .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
                .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
                .on_scroll_wheel(cx.listener(Self::scroll));
        }
        if !overlay {
            if let Some(panel) = self.sheets.get(&mode).and_then(|s| s.review.panel(mode, theme, cx)) {
                middle = middle.child(panel);
            }
        }
        if let Some(note) = self.note() {
            middle = middle.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(theme.dim())
                    .flex_col()
                    .gap_2()
                    .child(note)
                    .when(mode == EditorMode::Footprint && self.loading.is_none(), |d| {
                        d.child(div().id("new-footprint").flex().items_center().gap_2().px_3().py_2()
                            .bg(theme.raise()).text_color(theme.text()).cursor_pointer()
                            .hover(|d| d.bg(theme.hover()))
                            .tooltip(ui::icons::tooltip("New footprint", "Ctrl+N", theme))
                            .child(ui::icons::icon(ui::icons::Icon::New).text_color(theme.accent()))
                            .child("New footprint")
                            .on_click(cx.listener(|this, _, _, cx| this.new_footprint(cx))))
                    }),
            );
        }
        if let Some(message) = &self.message {
            middle = middle
                .child(div().absolute().left_2().right_2().bottom_2().child(strip(message.clone(), theme.warn())));
        }
        // Over the canvas, so that the drawing does not move under the pointer when a tool starts.
        let mils = self.ui.status_bar.use_mils;
        let weak_opt = cx.weak_entity();
        let cb_opt: tool_options::OptCallback = Rc::new(move |option, window, cx| {
            let _ = weak_opt.update(cx, |this, cx| this.option(option, window, cx));
        });
        let options = self.sheets.get_mut(&mode).and_then(|s| {
            tool_options::render(&mut s.tools, &s.layers, mode == EditorMode::Pcb, mils, theme, &cb_opt)
        });
        middle = middle.children(self.angle_field(cx));
        let mut top = div().absolute().top_0().left_0().right_0().children(options);
        if self.ui.review_banner.active && matches!(mode, EditorMode::Schematic | EditorMode::Pcb) {
            top = top.child(div().occlude().child(ui::render_review_banner(&self.ui.review_banner, mils, theme, &cb)));
        }
        if let Some(prompt) = &self.prompt {
            let title = match &prompt.ask {
                Ask::Label(LabelKind::Local) => "Label".to_string(),
                Ask::Label(LabelKind::Global) => "Global label".to_string(),
                Ask::Label(LabelKind::Hier) => "Hierarchical label".to_string(),
                Ask::Label(LabelKind::Flag) => "Net class for the net it stands on".to_string(),
                Ask::SheetName => "Name of the sheet".to_string(),
                Ask::SheetFile { name } => format!("File of {name}"),
                Ask::SheetPin { .. } => "Pin of the sheet".to_string(),
                Ask::ClassNets { .. } => format!("Nets for a net class · {} match", prompt.choices.len()),
                Ask::ClassName { pattern } => format!("Net class for {pattern}"),
                Ask::Unfold { .. } => "Net to lead out of the bus".to_string(),
                Ask::SwapPin { from, labels: true, .. } => format!("Swap the label of {} pin {} with that of", from.reference, from.number),
                Ask::SwapPin { from, .. } => format!("Swap pin {} of {} with", from.number, from.reference),
                Ask::Text => "Text".to_string(),
                Ask::Picture => "Picture file".to_string(),
                Ask::Part if mode == EditorMode::Schematic => "Symbol (library:name)".to_string(),
                Ask::Part => "Footprint".to_string(),
                Ask::Footprint { names } => format!("Another footprint for {names}"),
                Ask::SheetPage { name, .. } => format!("Page of {name}"),
                Ask::SaveAs => "Save as".to_string(),
                Ask::Find => "Find".to_string(),
                Ask::Replace(_) => "Replace (capitals count)".to_string(),
                Ask::With { old, lines } => format!("Replace {old} in {} place{} with", lines.len(), if lines.len() == 1 { "" } else { "s" }),
                Ask::Property { fields, index, .. } => fields[*index].0.clone(),
                Ask::Option(option) => option.label().to_string(),
                Ask::PlanNets { .. } => "Corridor for a group, or for nets like DDR_DQ*".to_string(),
                Ask::PlanNet { .. } => "Net of the plane".to_string(),
                Ask::Corner(corner) => reshape::asks(*corner).to_string(),
                Ask::Stack { .. } => "Microvia stack".to_string(),
                Ask::ViaTo { sort, .. } => format!("{} to layer", sort.name()),
                Ask::Mend(how) => reshape::mend_asks(*how).to_string(),
                Ask::PlanNote { .. } => "Note for the agent".to_string(),
                Ask::PlanSplit { .. } => "Nets for a corridor of their own, like *_N".to_string(),
            };
            let (found, chosen) = (prompt.matches(), prompt.choice());
            let pictures = mode == EditorMode::Pcb && matches!(prompt.ask, Ask::Part | Ask::Footprint { .. }) && self.pane_width.get() > 640.;
            if pictures {
                self.pictured.show(chosen.and_then(|i| found.get(i).copied()));
            }
            // A window of the list that keeps the chosen one in it.
            const ROWS: usize = 12;
            let names: Vec<String> = found.iter().map(|n| prompt.said(n)).chain(prompt.new_net().map(|n| format!("Create net: {n}"))).collect();
            let from = chosen.unwrap_or(0).saturating_sub(ROWS / 2).min(names.len().saturating_sub(ROWS));
            let listed = !names.is_empty() || !prompt.choices.is_empty();
            let more = names.len().saturating_sub(ROWS);
            let list = names.into_iter().enumerate().skip(from).take(ROWS).map(|(i, name)| {
                let looked = name.clone();
                div()
                    .id(("choice", i))
                    .when(pictures, |d| d.on_hover(cx.listener(move |this, on: &bool, _, cx| {
                        if *on {
                            this.pictured.over = Some(looked.clone());
                        } else if this.pictured.over.as_ref() == Some(&looked) {
                            this.pictured.over = None;
                        }
                        cx.notify();
                    })))
                    .px_2()
                    .py(px(2.))
                    .cursor_pointer()
                    .when(chosen == Some(i), |d| d.bg(theme.active()).text_color(theme.accent()))
                    .hover(|d| d.bg(theme.hover()))
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        let Some(prompt) = &mut this.prompt else { return };
                        // These rows only show what would change.
                        if matches!(prompt.ask, Ask::Replace(_) | Ask::With { .. } | Ask::ClassNets { .. }) {
                            return;
                        }
                        prompt.at = Some(i);
                        this.answer(window, cx);
                        this.sync();
                        cx.notify();
                    }))
                    .child(name)
            });
            let list = div()
                .bg(theme.raise())
                .border_1()
                .border_color(theme.line())
                .text_color(theme.text())
                .children(list)
                .when(more > 0, |d| {
                    d.child(div().px_2().py(px(2.)).text_color(theme.faint()).child(format!("{more} more. Type to narrow the list")))
                });
            top = top.child(
                div().occlude().px_2().pt_2().child(
                    strip(String::new(), theme.text())
                        .flex()
                        .gap_2()
                        .child(div().text_color(theme.dim()).child(title))
                        .child(format!("{}|", prompt.said(&prompt.value))),
                )
                .when(listed, |d| d.child(if pictures {
                    div().flex().items_start().child(list.flex_1().min_w_0()).child(self.pictured.view(theme))
                } else {
                    list
                })),
            );
        }
        middle = middle.child(top);
        let editing = matches!(mode, EditorMode::Schematic | EditorMode::Pcb);
        // Measure the host allocation, not the enclosing desktop window.
        // Compact panels float above the drawing without changing its camera.
        let width = self.pane_width.get();
        let dock_tree = width >= TREE_WIDTH;
        // Panes beside each other leave the room to their drawings.
        let dock_inspector = width >= INSPECTOR_WIDTH + if self.group.is_split() { 200. } else { 0. };
        let schematic = mode == EditorMode::Schematic;
        if dock_tree || !schematic {
            self.compact_tree = false;
        }
        if dock_inspector || !editing {
            self.compact_inspector = false;
        }
        let pane_width = self.pane_width.clone();
        let measure_width = gpui::canvas(move |b: Bounds<Pixels>, window: &mut Window, _: &mut App| {
            let w = f32::from(b.size.width);
            if pane_width.replace(w) != w {
                window.on_next_frame(|window, _| window.refresh());
            }
        }, |_, _, _, _| {}).absolute().size_full();
        let mut side = div().flex().flex_col().h_full().overflow_hidden();
        if editing && self.ui.show_layers {
            side = side.child(ui::layers_panel::render_layers_panel(&self.ui.layers, theme, &cb));
        }
        if editing && self.ui.show_properties {
            side = side.child(ui::properties_panel::render_properties_panel(&self.ui.properties, mils, theme, &cb));
        }
        if editing && self.ui.show_selection_filter {
            side =
                side.child(ui::selection_filter::render_selection_filter(&self.ui.selection_filter, mode, theme, &cb));
        }
        if editing && !dock_inspector {
            let button = ui::icons::icon_button("compact-inspector", ui::icons::Icon::PanelRight,
                "Layers and properties", "", self.compact_inspector, theme)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.compact_tree = false;
                    this.compact_inspector = !this.compact_inspector;
                    cx.notify();
                }));
            middle = middle.child(div().absolute().bottom_2().right_2().occlude().bg(theme.panel()).child(button));
        }
        let weak_hier = cx.weak_entity();
        let cb_hier: schematic_hierarchy::HierarchyCallback = Rc::new(move |action, window, cx| {
            let _ = weak_hier.update(cx, |this, cx| this.handle_hierarchy_action(action, window, cx));
        });
        let weak_sym = cx.weak_entity();
        let cb_sym: symbol_browser::SymbolBrowserCallback = Rc::new(move |action, window, cx| {
            let _ = weak_sym.update(cx, |this, cx| this.handle_symbol_browser_action(action, window, cx));
        });
        let weak_ann = cx.weak_entity();
        let cb_ann: schematic_dialogs::AnnotateCallback = Rc::new(move |action, window, cx| {
            let _ = weak_ann.update(cx, |this, cx| this.handle_annotate_action(action, window, cx));
        });
        let weak_upd = cx.weak_entity();
        let cb_upd: schematic_dialogs::UpdatePcbCallback = Rc::new(move |action, window, cx| {
            let _ = weak_upd.update(cx, |this, cx| this.handle_update_pcb_action(action, window, cx));
        });
        let weak_setup = cx.weak_entity();
        let cb_setup: board_setup::SetupCallback = Rc::new(move |action, _, cx| {
            let _ = weak_setup.update(cx, |this, cx| this.handle_board_setup(action, cx));
        });
        let weak_spice = cx.weak_entity();
        let cb_spice: schematic_dialogs::SpiceSimCallback = Rc::new(move |action, window, cx| {
            let _ = weak_spice.update(cx, |this, cx| this.handle_spice_action(action, window, cx));
        });

        let ime_focus = self.focus.clone();
        let ime_entity = cx.entity();
        let ime_hook = gpui::canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                window.handle_input(
                    &ime_focus,
                    ElementInputHandler::new(bounds, ime_entity.clone()),
                    cx,
                );
            },
        )
        .absolute()
        .size_full();

        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(theme.bg())
            .text_color(theme.text())
            .text_size(px(12.))
            .track_focus(&self.focus)
            .child(ime_hook)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                let [x, y] = [e.position.x, e.position.y].map(|p| f32::from(p) as f64);
                let inside = this.canvas_frame.get().is_some_and(|[l, t, w, h]| x >= l && y >= t && x < l + w && y < t + h);
                if !inside && (this.hover_at.take().is_some() | this.hover.take().is_some()) {
                    cx.notify();
                }
            }))
            .when(!tab_row_hidden, |d| d.child(tab_row))
            .child(ui::toolbar::top_bar(&self.ui.toolbar, theme, &cb, width))
            .when(mode == EditorMode::Schematic, |d| {
                d.child(schematic_hierarchy::breadcrumb_bar(&self.hierarchy, theme, &cb_hier, width))
            })
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .child(measure_width)
                    .when(editing, |d| d.child(ui::toolbar::render_tool_rail(&self.ui.toolbar, theme, &cb)))
                    .when(schematic && dock_tree && self.hierarchy.sidebar_open, |d| {
                        d.child(schematic_hierarchy::render_hierarchy_sidebar(&self.hierarchy, theme, &cb_hier))
                    })
                    .child(middle)
                    .when(dock_inspector || self.compact_inspector, |d| {
                        d.child(side.when(!dock_inspector, |s| s.absolute().top_0().right_0().bottom(px(44.)).h_auto().occlude().bg(theme.panel())))
                    })
                    .when(self.compact_tree, |d| {
                        d.child(div().absolute().left(px(44.)).top_0().h_full().occlude()
                            .child(schematic_hierarchy::render_hierarchy_sidebar(&self.hierarchy, theme, &cb_hier)))
                    }),
            )
            .when(editing && self.ui.show_erc_drc, |d| {
                d.child(ui::erc_drc_panel::render_erc_drc_panel(&self.ui.erc_drc, mils, theme, &cb))
            })
            .when(mode == EditorMode::Pcb && self.ui.nets.is_open, |d| {
                let lit = self.ui.layers.highlighted_net.as_deref();
                d.child(ui::net_inspector::render_net_inspector(&self.ui.nets, lit, mils, theme, &cb))
            })
            .when(mode == EditorMode::Pcb && self.ui.plan.is_open, |d| {
                d.child(ui::plan_panel::render_plan_panel(&self.ui.plan, theme, &cb))
            })
            .child(ui::status_bar::status_bar(&self.ui.status_bar, theme, &cb, width))
            .child(ui::command_palette::render_command_palette(&self.ui.command_palette, theme, &cb))
            .child(ui::export_dialog::render_export_dialog(&self.ui.export_dialog, theme, &cb))
            .when(self.symbol_browser.is_open, |d| {
                d.child(symbol_browser::render_symbol_browser(&self.symbol_browser, self.footprint_views(theme, cx), theme, &cb_sym))
            })
            .when(self.annotate_dialog.is_open, |d| {
                d.child(schematic_dialogs::render_annotate_dialog(&self.annotate_dialog, theme, &cb_ann))
            })
            .when_some(self.fields.as_ref(), |d, table| d.child(symbol_fields::render(table, theme, cx)))
            .children(self.older.clone())
            .when_some(self.printing.as_ref(), |d, p| d.child(print::render(p, &self.print_choice, theme, cx)))
            .when_some(self.statistics.as_ref(), |d, s| d.child(statistics::render(s, self.count_options, mils, theme, cx)))
            .when_some(self.assign.as_ref(), |d, a| d.child(symbol_fields::assign_view::render(a, theme, cx)))
            .when(self.update_pcb_dialog.is_open, |d| {
                d.child(schematic_dialogs::render_update_pcb_dialog(&self.update_pcb_dialog, theme, &cb_upd))
            })
            .when_some(self.back_annotation.as_ref(), |d, b| d.child(back_annotate::render(b, theme, cx)))
            .when_some(self.page_settings.as_ref(), |d, page| d.child(page_settings::render(page, theme, cx)))
            .when_some(self.variables.as_ref(), |d, v| d.child(text_variables::render(v, theme, cx)))
            .when_some(self.sync_pins.as_ref(), |d, v| d.child(sync_pins::render(v, theme, cx)))
            .when_some(self.bulk.as_ref(), |d, form| d.child(bulk::render(form, theme, cx)))
            .when(self.board_setup.is_open, |d| d.child(board_setup::render(&self.board_setup, theme, &cb_setup, window)))
            .when(self.spice_sim.is_open, |d| {
                d.child(schematic_dialogs::render_spice_sim_dialog(&self.spice_sim, theme, &cb_spice))
            })
    }
}

impl KicadBloodPane {
    /// A copy of what is shown here, for people with an older KiCad.
    fn open_older(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        use older_version::What;
        let path = match self.mode() {
            EditorMode::Project => self.project.read(cx).project().map(|p| p.file.clone()).filter(|p| What::of(p) == Some(What::Project)),
            EditorMode::Schematic => self.schematic_root_path(),
            EditorMode::Symbol => self.libraries.get(&EditorMode::Symbol).map(|l| l.read(cx).doc.path.clone()),
            EditorMode::Footprint => self.libraries.get(&EditorMode::Footprint).and_then(|l| l.read(cx).doc.path.parent().map(Path::to_owned)),
            mode => self.sheets.get(&mode).map(|s| s.doc.path().to_owned()),
        };
        let path = path.ok_or("Open a project, schematic, board or library first")?;
        let what = What::of(&path).ok_or_else(|| format!("{} cannot be exported for an older KiCad", path.display()))?;
        // The main pane knows of all that is open.
        let main = self.group.main.upgrade().map_or(self.me.clone(), |p| p.downgrade());
        let of = main.clone();
        let unsaved = std::rc::Rc::new(move |cx: &mut App| of.update(cx, |p, cx| p.unsaved(cx)).unwrap_or_default());
        let save = std::rc::Rc::new(move |cx: &mut App| main.update(cx, |p, cx| p.save_all(cx)).unwrap_or(Ok(())));
        let theme = self.theme;
        let view = cx.new(|cx| OlderVersion::new(what, path, theme, unsaved, save, cx));
        cx.subscribe(&view, |this, _, _: &older_version::Close, cx| {
            this.older = None;
            this.refocus = true;
            cx.notify();
        })
        .detach();
        self.older = Some(view);
        cx.notify();
        Ok(())
    }
    fn schematic_root_path(&self) -> Option<PathBuf> {
        self.hierarchy
            .tree
            .as_ref()
            .map(|t| t.root_file.clone())
            .or_else(|| self.sheets.get(&EditorMode::Schematic).map(|s| s.doc.path().to_path_buf()))
    }

    fn open_symbol_browser(&mut self, power_only: bool, cx: &mut Context<Self>) {
        let root = self.schematic_root_path();
        let rest = self.symbol_browser.load_libraries(root.as_deref().and_then(Path::parent));
        self.symbol_browser.open(power_only);
        self.read_footprints(cx);
        if rest.is_empty() {
            return;
        }
        let task = cx.background_executor().spawn(async move { crate::editors::symbol_browser::scan(&rest) });
        cx.spawn(async move |this, cx| {
            let symbols = task.await;
            let _ = this.update(cx, |this, cx| {
                this.symbol_browser.reading = false;
                this.symbol_browser.add(symbols);
                this.fit_footprints();
                cx.notify();
            });
        }).detach();
    }

    fn symbol_browser_key(
        &mut self,
        key: &str,
        typed: Option<String>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let count = self.symbol_browser.filtered(80).len();
        match key {
            "escape" => {
                self.symbol_browser.close();
                self.refocus = true;
            }
            "enter" => {
                if let Some(sym) = self.symbol_browser.selected_symbol().cloned() {
                    self.use_symbol(sym.lib_id, self.chosen_part());
                }
            }
            "down" if count > 0 => {
                let next = (self.symbol_browser.selected_idx + 1) % count;
                self.symbol_browser.select_index(next);
            }
            "up" if count > 0 => {
                let prev = (self.symbol_browser.selected_idx + count - 1) % count;
                self.symbol_browser.select_index(prev);
            }
            "left" => self.footprints.step(-1),
            "right" => self.footprints.step(1),
            "tab" => self.symbol_browser.next_unit(),
            "backspace" => {
                let mut q = self.symbol_browser.query.clone();
                q.pop();
                self.symbol_browser.set_query(q);
            }
            _ => {
                if let Some(c) = typed {
                    let q = format!("{}{c}", self.symbol_browser.query);
                    self.symbol_browser.set_query(q);
                }
            }
        }
        self.fit_footprints();
        cx.notify();
    }

    fn toggle_tree(&mut self) {
        if self.pane_width.get() < TREE_WIDTH {
            self.compact_inspector = false;
            self.compact_tree = !self.compact_tree;
        } else {
            self.hierarchy.sidebar_open = !self.hierarchy.sidebar_open;
        }
    }

    fn handle_hierarchy_action(
        &mut self,
        action: HierarchyAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(action, HierarchyAction::ToggleSidebar) {
            self.compact_tree = false;
        }
        match action {
            HierarchyAction::NavigateTo { instance_path, file } => {
                let made = self.make_sheet(&file);
                self.say(made);
                let _ = self.hierarchy.enter_sheet(&instance_path);
                if file.is_file() {
                    self.open(file, None, cx);
                } else {
                    self.message = Some(format!("Sheet file not found: {}", file.display()));
                }
            }
            HierarchyAction::OpenBeside { instance_path, file } => {
                let made = self.make_sheet(&file);
                self.say(made);
                let shown = self.show_beside(tabs::Beside::File(file, Some(instance_path)), false, window, cx);
                self.say(shown);
            }
            HierarchyAction::EditPage { instance_path } => {
                let asked = self.ask_page(Some(instance_path));
                self.say(asked);
            }
            HierarchyAction::LeaveSheet => {
                if let Some(file) = self.hierarchy.leave_sheet() {
                    self.open(file, None, cx);
                }
            }
            HierarchyAction::GoBack => {
                if let Some(file) = self.hierarchy.go_back() {
                    self.open(file, None, cx);
                }
            }
            HierarchyAction::GoForward => {
                if let Some(file) = self.hierarchy.go_forward() {
                    self.open(file, None, cx);
                }
            }
            HierarchyAction::ToggleSidebar => {
                self.toggle_tree();
            }
            HierarchyAction::PlaceSheet => {
                let asked = self.ask_sheet();
                self.say(asked);
            }
            HierarchyAction::PlaceSheetPin => {
                let asked = self.ask_sheet_pin();
                self.say(asked);
            }
        }
        cx.notify();
    }

    fn handle_symbol_browser_action(
        &mut self,
        action: SymbolBrowserAction,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            SymbolBrowserAction::Close => {
                self.symbol_browser.close();
                self.refocus = true;
            }
            SymbolBrowserAction::SetQuery(q) => self.symbol_browser.set_query(q),
            SymbolBrowserAction::TogglePowerOnly => {
                let next = !self.symbol_browser.power_only;
                self.symbol_browser.open(next);
            }
            SymbolBrowserAction::SelectIndex(idx) => self.symbol_browser.select_index(idx),
            SymbolBrowserAction::SelectUnit(u) => {
                self.symbol_browser.selected_unit = u;
                self.symbol_browser.preview_lib_id = None;
                self.symbol_browser.refresh_preview();
            }
            SymbolBrowserAction::AllUnits => self.symbol_browser.one_unit = !self.symbol_browser.one_unit,
            SymbolBrowserAction::PlaceSymbol { lib_id, .. } => {
                self.use_symbol(lib_id, self.chosen_part());
            }
            SymbolBrowserAction::QuickPower(rail) => {
                self.use_symbol(format!("power:{rail}"), Default::default());
            }
        }
        self.fit_footprints();
        cx.notify();
    }

    fn open_annotate_dialog(&mut self) {
        self.annotate_dialog.is_open = true;
        self.annotate_dialog.status_message = None;
        self.refresh_annotate_preview();
    }

    /// The project's root sheet, the ways it spells the open sheet's file, and the choices made.
    fn annotation_scope(&self) -> Result<(PathBuf, Vec<PathBuf>, Numbering), String> {
        let sheet = self.sheets.get(&EditorMode::Schematic).ok_or("Open the schematic first")?;
        let own = sheet.doc.path().to_owned();
        let Some(tree) = &self.hierarchy.tree else {
            return Ok((own.clone(), vec![own], self.annotate_dialog.numbering(None)));
        };
        let names = tree.nodes.iter().map(|n| n.file.clone()).filter(|f| {
            is_file(f, &own)
        });
        let current = self.hierarchy.active_node().ok_or("The active sheet is missing")?;
        let here = tree.kicad_instance_path(current);
        Ok((tree.root_file.clone(), names.collect(), self.annotate_dialog.numbering(Some(here))))
    }

    fn refresh_annotate_preview(&mut self) {
        let made = self.annotation_scope().and_then(|(root, names, how)| -> Result<_, String> {
            let doc = &mut self.sheets.get_mut(&EditorMode::Schematic).ok_or("Open the schematic first")?.doc;
            let plan = doc.plan_annotation(&root, &names, &how)?;
            let elsewhere: Vec<String> = plan
                .elsewhere(doc.path())
                .iter()
                .map(|p| p.file_name().unwrap_or_default().to_string_lossy().into_owned())
                .collect();
            Ok((plan, elsewhere))
        });
        let dialog = &mut self.annotate_dialog;
        (dialog.plan, dialog.elsewhere, dialog.status_message) = match made {
            Ok((plan, elsewhere)) => (plan, elsewhere, None),
            Err(why) => (Default::default(), vec![], Some(why)),
        };
    }

    /// Carry out the list on screen. The dialog stays, with the reason, when that is refused.
    fn annotate(&mut self) -> Result<(), String> {
        let (root, names, how) = self.annotation_scope()?;
        let plan = self.annotate_dialog.plan.clone();
        if plan.changes.is_empty() {
            return Err("There is nothing to annotate".into());
        }
        // The other sheets are changed in their files.
        if self.parked_schematics.values_mut().any(|s| s.doc.dirty()) {
            return Err("Save the schematic first: other sheets have unsaved changes".into());
        }
        let sheet = self.sheets.get_mut(&EditorMode::Schematic).ok_or("Open the schematic first")?;
        let others = sheet.doc.annotate(&root, &names, &how, &plan)?;
        sheet.shared.record(HUMAN_ACTOR_ID, "annotate", vec![]);
        self.refresh(EditorMode::Schematic)?;
        let n = plan.changes.len();
        self.message = Some(match others {
            0 => format!("{n} references changed. Save to keep them"),
            _ => format!("{n} references changed. {others} other sheets are saved; save this one too"),
        });
        Ok(())
    }

    fn handle_annotate_action(
        &mut self,
        action: AnnotateAction,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            AnnotateAction::Close => {
                self.annotate_dialog.is_open = false;
                self.refocus = true;
            }
            AnnotateAction::SetScope(s) => {
                self.annotate_dialog.scope = s;
                self.refresh_annotate_preview();
            }
            AnnotateAction::SetOrder(o) => {
                self.annotate_dialog.order = o;
                self.refresh_annotate_preview();
            }
            AnnotateAction::SetNumbering(n) => {
                self.annotate_dialog.numbering = n;
                self.refresh_annotate_preview();
            }
            AnnotateAction::ApplyAnnotate => {
                match self.annotate() {
                    Ok(()) => {
                        self.annotate_dialog.is_open = false;
                        self.refocus = true;
                    }
                    Err(why) => {
                        self.refresh_annotate_preview();
                        self.annotate_dialog.status_message = Some(why);
                    }
                }
            }
        }
        cx.notify();
    }

    /// Dress the whole pane anew. A host calls this when its own theme changes.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        self.project.update(cx, |p, cx| p.set_theme(theme, cx));
        for library in self.open_libraries() {
            library.update(cx, |l, cx| l.set_theme(theme, cx));
        }
        if let Some(older) = &self.older {
            older.update(cx, |o, cx| o.set_theme(theme, cx));
        }
        if self.group.main.entity_id() == self.id() {
            self.group.guests().iter().for_each(|g| g.set_theme(theme, cx));
            let peers = self.other_panes();
            cx.defer(move |cx| peers.iter().for_each(|p| p.update(cx, |p, cx| p.set_theme(theme, cx))));
        }
        cx.notify();
    }
    fn open_board_setup(&mut self) {
        let mils = self.ui.status_bar.use_mils;
        let opened = match self.sheets.get(&EditorMode::Pcb) {
            Some(board) => BoardSetup::open(&board.doc, mils),
            None => Err("Open the board first".into()),
        };
        match opened {
            Ok(setup) => self.board_setup = setup,
            Err(why) => self.message = Some(why),
        }
    }
    fn handle_board_setup(&mut self, action: board_setup::Action, cx: &mut Context<Self>) {
        let saving = action == board_setup::Action::Save;
        let Some(board) = self.sheets.get_mut(&EditorMode::Pcb) else { return };
        let redraw = self.board_setup.act(action, &mut board.doc);
        if !self.board_setup.is_open {
            self.refocus = true;
        }
        if redraw {
            board.shared.record(HUMAN_ACTOR_ID, "board setup", vec![]);
            let result = self.refresh(EditorMode::Pcb);
            self.say(result);
        }
        if saving && !self.board_setup.is_open {
            // The classes may be others now.
            self.inspect_nets();
            self.sync();
        }
        cx.notify();
    }

    /// The schematic's own board, read when it is not open yet.
    fn bring_board(&mut self) -> Result<(), String> {
        if self.sheets.contains_key(&EditorMode::Pcb) {
            return Ok(());
        }
        let root = self.schematic_root_path().ok_or("Open the schematic first")?;
        let board = root.with_extension("kicad_pcb");
        if !board.is_file() {
            return Err("This schematic has no board beside it".into());
        }
        let loaded = Sheet::load(&board, self.canvas_frame.get())?;
        self.sheets.insert(EditorMode::Pcb, Sheet::new(loaded));
        self.viewer = None;
        Ok(())
    }
    fn open_update_pcb_dialog(&mut self) {
        self.update_pcb_dialog.is_open = true;
        if let Err(why) = self.bring_board() {
            let dialog = &mut self.update_pcb_dialog;
            (dialog.lines, dialog.warnings, dialog.status) = (vec![], vec![], Some(why));
            return;
        }
        self.refresh_update_preview();
    }

    /// What the update would do to the board, from the schematic as it stands in any pane.
    fn plan_board_update(&mut self) -> Result<BoardUpdate, String> {
        let board = self.sheets.get(&EditorMode::Pcb).ok_or("Open the board first")?;
        // The board's own schematic, open or not.
        let own = board.doc.path().with_extension("kicad_sch");
        let root = if own.is_file() { own } else { self.schematic_root_path().ok_or("This board has no schematic beside it")? };
        let options = self.update_pcb_dialog.options;
        let board = self.sheets.get_mut(&EditorMode::Pcb).ok_or("Open the board too")?;
        board.doc.plan_update(&root, options)
    }
    fn refresh_update_preview(&mut self) {
        let made = self.plan_board_update();
        self.update_from = made.as_ref().map_or(0, |plan| plan.sheets);
        let dialog = &mut self.update_pcb_dialog;
        (dialog.lines, dialog.warnings, dialog.status) = match made {
            Ok(plan) => (plan.lines, plan.warnings, None),
            Err(why) => (vec![], vec![], Some(why)),
        };
    }

    /// Carry out the list on screen. The dialog stays, with the reason, when that is refused.
    fn update_board(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let plan = self.plan_board_update()?;
        if plan.lines != self.update_pcb_dialog.lines || plan.sheets != self.update_from {
            return Err("The board or the schematic changed. Look at the new list, then update".into());
        }
        if plan.lines.is_empty() {
            return Err("The board matches the schematic".into());
        }
        let board = self.sheets.get_mut(&EditorMode::Pcb).ok_or("Open the board too")?;
        let made = board.doc.update_board(plan)?;
        board.shared.record(HUMAN_ACTOR_ID, "update from schematic", vec![]);
        board.tools.set_mode(Mode::Select);
        board.tools.selection = made.into_iter().collect();
        self.message = Some(format!("Board updated: {}", self.update_pcb_dialog.summary()));
        self.enter(EditorMode::Pcb, cx);
        self.refresh(EditorMode::Pcb)
    }

    fn handle_update_pcb_action(
        &mut self,
        action: UpdatePcbAction,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let options = &mut self.update_pcb_dialog.options;
        match action {
            UpdatePcbAction::Close => {
                self.update_pcb_dialog.is_open = false;
                self.refocus = true;
            }
            UpdatePcbAction::ToggleRelinkByRef => {
                options.relink = !options.relink;
                self.refresh_update_preview();
            }
            UpdatePcbAction::ToggleDeleteExtra => {
                options.delete_extra = !options.delete_extra;
                self.refresh_update_preview();
            }
            UpdatePcbAction::ToggleReplaceFootprints => {
                options.replace = !options.replace;
                self.refresh_update_preview();
            }
            UpdatePcbAction::RunUpdatePcb => match self.update_board(cx) {
                Ok(()) => {
                    self.update_pcb_dialog.is_open = false;
                    self.refocus = true;
                    self.sync();
                }
                Err(why) => {
                    self.refresh_update_preview();
                    self.update_pcb_dialog.status = Some(why);
                }
            },
        }
        cx.notify();
    }

    fn collect_unsaved_schematic_sheets(&self, root: &Path) -> Result<Vec<(PathBuf, String)>, String> {
        let Some(root_dir) = root.parent() else {
            return Ok(Vec::new());
        };
        let canonical_root = std::fs::canonicalize(root_dir).unwrap_or_else(|_| root_dir.to_path_buf());
        let mut out = Vec::new();
        for p in crate::engine::unsaved_files() {
            let is_sch = p
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("kicad_sch"));
            if !is_sch {
                continue;
            }
            let in_project = p.starts_with(root_dir)
                || std::fs::canonicalize(&p)
                    .ok()
                    .is_some_and(|c| c.starts_with(&canonical_root));
            if !in_project {
                continue;
            }
            let text = crate::engine::text_of(&p)
                .map_err(|e| format!("Cannot read unsaved schematic {}: {e}", p.display()))?;
            out.push((p, text));
        }
        Ok(out)
    }

    fn handle_spice_action(
        &mut self,
        action: SpiceSimAction,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            SpiceSimAction::Close => {
                self.spice_sim.is_open = false;
                self.spice_sim.running = false;
                self.spice_run_seq = self.spice_run_seq.wrapping_add(1);
                self.refocus = true;
            }
            SpiceSimAction::SetAnalysis(a) => {
                self.spice_sim.set_analysis(a);
                if self.spice_sim.running {
                    self.spice_sim.running = false;
                    self.spice_run_seq = self.spice_run_seq.wrapping_add(1);
                }
            }
            SpiceSimAction::ToggleTrace(idx) => {
                if let Some(res) = self.spice_sim.result.as_mut() {
                    if let Some(wf) = res.waveforms.get_mut(idx) {
                        wf.visible = !wf.visible;
                    }
                }
            }
            SpiceSimAction::RunSimulation => {
                let Some(root) = self.schematic_root_path() else {
                    self.spice_sim.set_load_error(
                        None,
                        "Open a schematic first to run SPICE simulation.".into(),
                    );
                    cx.notify();
                    return;
                };
                let unsaved = match self.collect_unsaved_schematic_sheets(&root) {
                    Ok(sheets) => sheets,
                    Err(err) => {
                        self.spice_sim.set_load_error(Some(root), err);
                        cx.notify();
                        return;
                    }
                };
                let cli = find_blood_cli();
                let same_root = self.spice_sim.source_schematic.as_deref() == Some(root.as_path());
                if !same_root {
                    self.spice_sim.analysis_overridden = false;
                    self.spice_sim.clear_tuning();
                }
                let mode_override = self.spice_sim.analysis_overridden.then_some(self.spice_sim.analysis);
                let fallback_analysis = self.spice_sim.analysis;
                let tuner_overrides = self.spice_sim.tuner_overrides();
                let custom_probes = self.spice_sim.custom_probes();
                self.spice_run_seq = self.spice_run_seq.wrapping_add(1);
                let seq = self.spice_run_seq;
                self.spice_sim.source_schematic = Some(root.clone());
                self.spice_sim.running = true;
                self.spice_sim.error = None;

                let work = cx.background_executor().spawn(async move {
                    let raw_deck = schematic_dialogs::export_schematic_spice_deck(
                        &root,
                        &unsaved,
                        cli.as_deref(),
                    )?;
                    let (final_analysis, deck) = schematic_dialogs::prepare_schematic_deck(
                        &raw_deck,
                        mode_override,
                        fallback_analysis,
                    );
                    let run_deck = schematic_dialogs::apply_tuner_and_probes(
                        &deck,
                        final_analysis,
                        &tuner_overrides,
                        &custom_probes,
                    );
                    let run_res = schematic_dialogs::run_ngspice_in(&run_deck, root.parent());
                    Ok::<_, String>((root, final_analysis, deck, run_res))
                });
                cx.spawn(async move |this, cx| {
                    let outcome = work.await;
                    let _ = this.update(cx, |this, cx| {
                        if this.spice_run_seq != seq {
                            return;
                        }
                        match outcome {
                            Ok((root, final_analysis, deck, run_res)) => {
                                this.spice_sim.source_schematic = Some(root);
                                this.spice_sim.analysis = final_analysis;
                                this.spice_sim.deck = deck;
                                this.spice_sim.set_run_result(run_res);
                            }
                            Err(err) => {
                                this.spice_sim.set_load_error(
                                    this.spice_sim.source_schematic.clone(),
                                    err,
                                );
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        cx.notify();
    }
}

/// The primary file addresses the project. Other roots address only their own subtree.
fn sheet_document_matches(tree: &schematic_hierarchy::HierarchyTree, node: &schematic_hierarchy::SheetNode, name: &str) -> bool {
    let matches_file = |file: &Path| file == Path::new(name) || file.file_name().is_some_and(|f| f == name);
    matches!(name, "sch" | "schematic") || matches_file(&tree.root_file) || matches_file(&node.file)
        || tree.breadcrumbs(&node.instance_path).first().is_some_and(|root| root.depth == 0 && matches_file(&root.file))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::{Item, Shape};
    // gpui exports a `test` macro of its own.
    use core::prelude::v1::test;

    #[test]
    fn a_new_name_gets_the_ending_of_the_document() {
        let named = |new: &str| with_ending_of(new.into(), Path::new("/a/old.kicad_pcb"));
        assert_eq!(named("/a/new"), Path::new("/a/new.kicad_pcb"));
        assert_eq!(named("/a/rev1.2"), Path::new("/a/rev1.2.kicad_pcb"));
        assert_eq!(named("new.kicad_pcb"), Path::new("new.kicad_pcb"));
    }

    #[test]
    #[ignore = "KICAD_TEST_FILE pointing to KiCad issue23403.kicad_sch"]
    fn separate_project_roots_scope_ipc_documents() {
        let file = std::env::var_os("KICAD_TEST_FILE").unwrap();
        let tree = schematic_hierarchy::HierarchyTree::from_root(Path::new(&file)).unwrap();
        let second = tree.nodes.iter().find(|n| n.depth == 0 && n.instance_path != "/").unwrap();
        let child = tree.children_of(&second.instance_path)[0];
        let first_copy = tree.children_of("/")[0];
        assert_eq!(child.file, first_copy.file);
        let name = second.file.file_name().unwrap().to_str().unwrap();
        for doc in [name, second.file.to_str().unwrap()] {
            assert!(sheet_document_matches(&tree, child, doc));
            assert!(!sheet_document_matches(&tree, first_copy, doc));
        }
        for doc in ["sch", "schematic", tree.root_file.to_str().unwrap(), child.file.to_str().unwrap()] {
            assert!(sheet_document_matches(&tree, child, doc));
        }
        assert!(!sheet_document_matches(&tree, child, "unrelated.kicad_sch"));
    }

    #[test]
    fn the_free_end_on_the_grid_point_comes_first() {
        let end = |x: f64| crate::engine::LooseEnd { owner: 1, at: [x, 10.], starts: Starts::Wire };
        // Zoomed out both ends of a short wire are within reach.
        for mut ends in [[end(10.), end(11.)], [end(11.), end(10.)]] {
            nearest_first(&mut ends, [11., 10.], [11., 10.]);
            assert_eq!(ends[0], end(11.));
            // Neither is on the grid: the nearer one.
            nearest_first(&mut ends, [10.4, 10.], [10.5, 10.]);
            assert_eq!(ends[0], end(10.));
            nearest_first(&mut ends, [10.4, 10.], [11., 10.]);
            assert_eq!(ends[0], end(11.));
        }
    }
    #[test]
    fn routing_guide_and_toggle_follow_the_same_nearest_endpoint() {
        use crate::engine::RouteTarget;
        let back = RouteTarget { at: [6., 0.], layers: 4, hole_layers: 0 };
        let inner = RouteTarget { at: [0., 2.], layers: 16, hole_layers: 0 };
        let mut aim: RouteAim = (1, "N".into(), [0.; 2], vec![back, inner]);
        assert_eq!(nearest_target(&aim, [5., 0.]), Some(back));
        assert_eq!(nearest_target(&aim, [0., 1.]), Some(inner));
        let through = RouteTarget { at: [6., -0.], layers: 85, hole_layers: 85 };
        let blind = RouteTarget { layers: 68, hole_layers: 68, ..back };
        aim.3.extend([blind, through]);
        for _ in 0..2 {
            assert_eq!(nearest_target(&aim, [6., 0.]), Some(through));
            assert_eq!(nearest_target(&aim, [3., 1.]), Some(inner));
            aim.3.reverse();
        }
        aim.3.clear();
        assert_eq!(nearest_target(&aim, [0.; 2]), None);
    }

    #[test]
    fn via_keys_are_those_of_kicad() {
        let on = |key, cmd, shift, alt| keymap::command(Kind::Pcb, key, cmd, shift, alt);
        assert_eq!(on("v", false, true, true), Some(Command::BlindVia));
        for (key, shift) in [("<", false), ("<", true), (",", true)] {
            assert_eq!(on(key, false, shift, false), Some(Command::ViaTo(ViaSort::Through)));
            assert_eq!(on(key, false, shift, true), Some(Command::ViaTo(ViaSort::Blind)));
        }
    }
    #[test]
    fn every_palette_command_is_wired() {
        for command in ui::default_commands() {
            let entry = palette(&command.id);
            assert!(entry.is_some(), "{} does nothing", command.id);
            // A page's key must open that page.
            if let Some(key) = command.shortcut.strip_prefix("Alt+").filter(|_| !command.id.starts_with("via.") && !command.id.starts_with("edit.")) {
                let (Some(Entry::Act(UiAction::SwitchMode(mode))) | Some(Entry::Run(Command::Page(mode)))) = entry else {
                    panic!("{} is not a page", command.id)
                };
                assert_eq!(keymap::command(Kind::Pcb, key, false, false, true), Some(Command::Page(mode)));
            }
        }
    }

    #[test]
    fn a_tool_names_the_key_that_starts_it() {
        for (mode, kind) in [(EditorMode::Pcb, Kind::Pcb), (EditorMode::Schematic, Kind::Schematic)] {
            for &tool in ToolKind::tools_for_mode(mode) {
                let keys = tool.hotkey(mode);
                let key = keys.rsplit('+').next().unwrap().to_lowercase();
                let key = match key.as_str() { "esc" => "escape", "del" => "delete", k => k };
                let command = keymap::command(kind, key, keys.contains("Ctrl+"), keys.contains("Shift+"), false);
                assert_eq!(command, Some(tool_command(tool)), "{tool:?} in {mode:?}");
            }
        }
    }

    #[test]
    fn a_net_that_is_not_there_can_be_made() {
        let of = |ask: Ask, value: &str, typed| Prompt { ask, value: value.into(), choices: ["GND", "GNDA", "/A{slash}B"].map(String::from).to_vec(), typed, at: None };
        let net = || Ask::Property { id: 1, fields: vec![("Net".into(), "GND".into(), )], index: 0 };
        // The nets there are come first, and only what none of them is called is new.
        let mut p = of(net(), "gn", true);
        assert_eq!((p.new_net(), p.answer().as_str(), p.makes_net()), (Some("gn"), "GND", false));
        p.step(-1);
        assert_eq!((p.answer().as_str(), p.makes_net()), ("gn", true));
        p.step(1);
        assert_eq!((p.answer().as_str(), p.makes_net()), ("GND", false));
        for (value, typed) in [("GND", true), ("/A/B", true), ("", true), ("GND", false), ("other", false)] {
            assert!(of(net(), value, typed).new_net().is_none(), "{value}");
        }
        let p = of(net(), " VBAT ", true);
        assert_eq!((p.answer().as_str(), p.makes_net()), ("VBAT", true));
        assert!(of(Ask::Option(Opt::Net), "VBAT", true).makes_net());
        // The routing plan only takes what is on the board.
        assert!(of(Ask::PlanNet { layer: String::new(), outline: vec![] }, "VBAT", true).new_net().is_none());
        let width = Ask::Property { id: 1, fields: vec![("Width".into(), "0.2".into())], index: 0 };
        assert!(of(width, "0.3", true).new_net().is_none());
    }
    #[test]
    fn a_choice_is_narrowed_by_typing_and_can_be_emptied() {
        let choices = ["GND", "GNDA", "VCC"].map(String::from).to_vec();
        let mut p = Prompt { ask: Ask::Option(Opt::Net), value: "VCC".into(), choices, typed: false, at: None };
        assert_eq!((p.matches().len(), p.answer().as_str()), (3, "VCC"));
        p.step(1);
        assert_eq!(p.answer(), "GND");
        (p.value, p.typed, p.at) = ("gnda".into(), true, None);
        assert_eq!(p.answer(), "GNDA");
        p.value = "GND".into();
        assert_eq!(p.answer(), "GND");
        p.value = String::new();
        assert_eq!(p.answer(), "");
        // A slash of the net's own name is typed as it is read. The answer is the net as the file has it.
        let choices = ["/VPP{slash}MCLR", "/VPP{slash}MCLR2", "GND"].map(String::from).to_vec();
        let mut p = Prompt { ask: Ask::Option(Opt::Net), value: "/VPP{slash}MCLR".into(), choices, typed: false, at: None };
        assert_eq!((p.said(&p.value), p.answer()), ("/VPP/MCLR".into(), "/VPP{slash}MCLR".into()));
        for typed in ["vpp/mclr", "/VPP/MCLR", "/VPP{slash}MCLR"] {
            (p.value, p.typed, p.at) = (typed.into(), true, None);
            assert_eq!((p.matches().len(), p.answer().as_str()), (2, "/VPP{slash}MCLR"), "{typed}");
        }
        // 0.1 is not the beginning of 0.15.
        let choices = ["0.15 mm", "0.2 mm"].map(String::from).to_vec();
        let mut p = Prompt { ask: Ask::Option(Opt::TrackWidth), value: "0.1".into(), choices, typed: true, at: None };
        assert_eq!(p.answer(), "0.1");
        p.step(1);
        assert_eq!(p.answer(), "0.15 mm");
    }

    #[test]
    fn a_box_takes_pins_by_their_line_and_symbols_by_their_body() {
        let item = |layer, shape| Item { id: 1, layer, color: 0, shape };
        let text = |x: f64| Shape::Strokes(vec![vec![[x, 0.], [x + 1., 0.]]].into(), 0.1, 1., "P".into());
        // A body from 0 to 4, its pin from 4 to 6 with the name in the body, and a field above it.
        let mut scene = Scene::new(vec![item(0, Shape::Rect([2., 0.], [4., 4.], 0., 0.)), item(1, Shape::Line([4., 0.], [6., 0.], 0.)), item(2, text(2.)), item(3, Shape::Line([0., -9.], [4., -9.], 0.))]);
        let field = 3 << 50;
        assert!(is_sheet_field(field));
        scene.pieces = vec![(1, 7), (2, 7), (3, field)].into();
        let mut all = |area, touching| within(&scene, area, touching, true, &mut |_| true);
        assert_eq!(all([3.5, -1., 7., 1.], false), [7], "wholly around the line");
        assert_eq!(all([5., -1., 7., 1.], false), [0u64; 0]);
        assert_eq!(all([5., -1., 7., 1.], true), [7]);
        assert_eq!(all([-1., -3., 5., 3.], false), [1], "the body alone, without pin and field");
        assert_eq!(all([-1., -3., 7., 3.], false), [1], "a pin only when there is nothing else");
        assert_eq!(all([-1., -10., 7., -8.], true), [field], "a field is not its symbol");
        assert_eq!(all([-1., -10., 7., 3.], false), [1], "and goes with it");
        assert_eq!(all([5., -10., 7., 3.], true), [7]);
        assert_eq!(all([3.5, -10., 7., -8.], true), [field]);
    }

    #[test]
    fn a_box_takes_pads_when_there_is_nothing_else() {
        let pad = |id, x| Item { id, layer: 0, color: 0, shape: Shape::Circle([x, 0.], 1., 0.) };
        let mut scene = Scene::new(vec![pad(1, 0.), pad(1, 10.), pad(2, 20.)]);
        let [a, b] = [0, 1].map(|n| 5 << 49 | n);
        assert!(is_pad(a) && !is_sheet_field(a) && !is_pad(3 << 50));
        scene.pieces = vec![(0, a), (1, b)].into();
        let all = |area, touching, but: u64| within(&scene, area, touching, false, &mut |id| id != but);
        assert_eq!(all([-2., -2., 5., 2.], false, 0), [a]);
        assert_eq!(all([-2., -2., 5., 2.], true, 0), [1], "touched, the part itself is taken");
        assert_eq!(all([-2., -2., 12., 2.], false, 0), [1]);
        assert_eq!(all([-2., -2., 12., 2.], true, 1), [a, b], "without footprints in the filter");
        assert_eq!(all([8., -2., 22., 2.], false, 0), [2], "something else comes first");
    }

    #[test]
    fn a_part_is_inside_only_when_all_of_it_is_and_hidden_layers_do_not_count() {
        let pad = |id, layer, x| Item { id, layer, color: 0, shape: Shape::Circle([x, 0.], 1., 0.) };
        let mut scene = Scene::new(vec![pad(1, 0, 0.), pad(1, 0, 10.), pad(2, 1, 0.)]);
        let left = [-2., -2., 5., 2.];
        assert_eq!(within(&scene, left, false, false, &mut |_| true), [2]);
        assert_eq!(within(&scene, left, true, false, &mut |_| true), [1, 2]);
        scene.hidden.insert(1);
        assert_eq!(within(&scene, left, true, false, &mut |_| true), [1]);
    }

    #[test]
    fn gerbers_include_inner_copper_and_leave_out_drawings() {
        let layers = [("F.Cu", true), ("In1.Cu", true), ("B.Cu", true), ("F.Paste", false), ("F.Fab", false)];
        let all = layers.into_iter().chain([("Edge.Cuts", false), ("User.1", false)]);
        assert_eq!(fabrication_layers(all), "F.Cu,In1.Cu,B.Cu,F.Paste,Edge.Cuts");
    }

    #[test]
    fn ipc_edits_have_a_stable_wire_form() {
        let edit: Edit = serde_json::from_value(json!({ "op": "move", "ids": [7], "delta": [1.0, 0.0] })).unwrap();
        assert_eq!(edit, Edit::Move { ids: vec![7], delta: [1., 0.] });
        let label = json!({ "op": "label", "at": [0.0, 0.0], "text": "VCC", "kind": "global" });
        assert!(matches!(serde_json::from_value(label).unwrap(), Edit::Label { kind: LabelKind::Global, .. }));
    }

    #[test]
    fn find_blood_cli_discovers_windows_exe_and_runtime_dirs() {
        let dir = std::env::temp_dir().join(format!(
            "kicad-blood-cli-find-{}",
            crate::editors::library::uuid().text()
        ));
        let bin = dir.join("app");
        let win_exe = bin.join("blood-kicad-cli.exe");
        let fake_editor = bin.join("kicad-blood.exe");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(&win_exe, b"").unwrap();

        let found = find_blood_cli_for(".exe", &|_| None, Some(&fake_editor));
        assert_eq!(found, Some(win_exe.clone()));

        let root = dir.join("bundle");
        let bundled = root.join("bin/blood-kicad-cli.exe");
        std::fs::create_dir_all(bundled.parent().unwrap()).unwrap();
        std::fs::write(&bundled, b"").unwrap();
        let found_bundle = find_blood_cli_for(
            ".exe",
            &|k| (k == "BACKPLANE_KICAD_BLOOD").then(|| root.clone()),
            None,
        );
        assert_eq!(found_bundle, Some(bundled));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn filter_ime_text_drops_control_chars_and_preserves_unicode() {
        assert_eq!(filter_ime_text("R\r\n10\tμΩ\x1b\x08"), "R10μΩ");
        assert_eq!(filter_ime_text("\r\n\x08"), "");
        assert_eq!(filter_ime_text("STM32F4"), "STM32F4");
        // Verify UTF-16 code unit counts for BMP CJK and non-BMP surrogate pairs.
        assert_eq!("抵抗".encode_utf16().count(), 2);
        assert_eq!("𐐷".encode_utf16().count(), 2);
    }

    #[test]
    fn export_cli_extra_args_passes_required_layers_and_subst_models() {
        let layers = "F.Cu,B.Cu,Edge.Cuts";
        assert_eq!(export_cli_extra_args("pcb", "gerbers", layers), vec!["--layers", layers]);
        assert_eq!(
            export_cli_extra_args("pcb", "pdf", layers),
            vec!["--mode-multipage", "--layers", layers]
        );
        assert_eq!(
            export_cli_extra_args("pcb", "svg", layers),
            vec!["--mode-single", "--layers", layers]
        );
        assert_eq!(
            export_cli_extra_args("pcb", "dxf", layers),
            vec!["--mode-single", "--layers", layers]
        );
        assert_eq!(export_cli_extra_args("pcb", "step", layers), vec!["--subst-models"]);
        assert_eq!(export_cli_extra_args("pcb", "brep", layers), vec!["--subst-models"]);
        for verb in ["drill", "bom", "pos", "ipc2581", "ipcd356", "gencad", "vrml", "glb"] {
            assert!(
                export_cli_extra_args("pcb", verb, layers).is_empty(),
                "unexpected extra args for pcb {verb}"
            );
        }
        for verb in ["pdf", "svg", "dxf", "bom"] {
            assert!(
                export_cli_extra_args("sch", verb, layers).is_empty(),
                "unexpected extra args for sch {verb}"
            );
        }
    }

    #[test]
    fn export_targets_avoid_collisions_and_require_fresh_directory_files() {
        let out_dir = Path::new("/tmp/project/mfg/docs");
        let (_, bom_out, bom_dir) = export_output_target(ui::ExportFormat::BomCsv, "pcb", "amp", out_dir);
        let (_, pos_out, pos_dir) = export_output_target(ui::ExportFormat::PositionCpl, "pcb", "amp", out_dir);
        assert!(!bom_dir && !pos_dir);
        assert_ne!(bom_out, pos_out, "BOM and POS must not overwrite each other");
        assert!(bom_out.ends_with("amp.csv"));
        assert!(pos_out.ends_with("amp.pos"));

        let (_, pcb_pdf, _) = export_output_target(ui::ExportFormat::Pdf, "pcb", "amp", out_dir);
        let (_, sch_pdf, _) = export_output_target(ui::ExportFormat::Pdf, "sch", "amp", out_dir);
        assert_ne!(pcb_pdf, sch_pdf, "PCB and Schematic PDFs must not collide");
        assert!(pcb_pdf.ends_with("amp.pcb.pdf"));
        assert!(sch_pdf.ends_with("amp.pdf"));

        let (_, pcb_svg, pcb_svg_dir) = export_output_target(ui::ExportFormat::Svg, "pcb", "amp", out_dir);
        let (_, sch_svg, sch_svg_dir) = export_output_target(ui::ExportFormat::Svg, "sch", "amp", out_dir);
        assert!(!pcb_svg_dir && sch_svg_dir);
        assert!(pcb_svg.ends_with("amp.pcb.svg"));
        assert_eq!(sch_svg, out_dir);

        let (_, pcb_dxf, pcb_dxf_dir) = export_output_target(ui::ExportFormat::Dxf, "pcb", "amp", out_dir);
        let (_, sch_dxf, sch_dxf_dir) = export_output_target(ui::ExportFormat::Dxf, "sch", "amp", out_dir);
        assert!(!pcb_dxf_dir && sch_dxf_dir);
        assert!(pcb_dxf.ends_with("amp.pcb.dxf"));
        assert_ne!(pcb_dxf, out_dir.join("amp-pcb.dxf"), "must not collide with child sheet named pcb");
        assert_eq!(sch_dxf, out_dir);

        let (v_stl, p_stl, d_stl) = export_output_target(ui::ExportFormat::Stl, "pcb", "amp", out_dir);
        let (v_ply, p_ply, d_ply) = export_output_target(ui::ExportFormat::Ply, "pcb", "amp", out_dir);
        let (v_xao, p_xao, d_xao) = export_output_target(ui::ExportFormat::Xao, "pcb", "amp", out_dir);
        let (v_idf, p_idf, d_idf) = export_output_target(ui::ExportFormat::Idf, "pcb", "amp", out_dir);
        let (v_stats, p_stats, d_stats) = export_output_target(ui::ExportFormat::Stats, "pcb", "amp", out_dir);
        let (v_stackup, p_stackup, d_stackup) = export_output_target(ui::ExportFormat::Stackup, "pcb", "amp", out_dir);
        let (v_net, p_net, d_net) = export_output_target(ui::ExportFormat::SchNetlist, "sch", "amp", out_dir);
        assert!(!d_stl && !d_ply && !d_xao && !d_idf && !d_stats && !d_stackup && !d_net);
        assert_eq!((v_stl, p_stl.file_name().unwrap().to_str().unwrap()), ("stl", "amp.stl"));
        assert_eq!((v_ply, p_ply.file_name().unwrap().to_str().unwrap()), ("ply", "amp.ply"));
        assert_eq!((v_xao, p_xao.file_name().unwrap().to_str().unwrap()), ("xao", "amp.xao"));
        assert_eq!((v_idf, p_idf.file_name().unwrap().to_str().unwrap()), ("idf", "amp.emn"));
        assert_eq!((v_stats, p_stats.file_name().unwrap().to_str().unwrap()), ("stats", "amp.stats.json"));
        assert_eq!((v_stackup, p_stackup.file_name().unwrap().to_str().unwrap()), ("stackup", "amp.stackup.csv"));
        assert_eq!((v_net, p_net.file_name().unwrap().to_str().unwrap()), ("netlist", "amp.net"));
        for verb in ["stl", "ply", "xao"] {
            assert_eq!(export_cli_extra_args("pcb", verb, "F.Cu"), vec!["--subst-models"]);
        }
        assert_eq!(export_cli_extra_args("pcb", "stats", "F.Cu"), vec!["--format", "json"]);
        assert_eq!(export_cli_extra_args("pcb", "stackup", "F.Cu"), vec!["--format", "csv"]);
        assert_eq!(export_cli_extra_args("sch", "netlist", "F.Cu"), vec!["--format", "kicadsexpr"]);
        assert_eq!(export_format("stl"), Some(ui::ExportFormat::Stl));
        assert_eq!(export_format("ply"), Some(ui::ExportFormat::Ply));
        assert_eq!(export_format("xao"), Some(ui::ExportFormat::Xao));
        assert_eq!(export_format("idf"), Some(ui::ExportFormat::Idf));
        assert_eq!(export_format("stats"), Some(ui::ExportFormat::Stats));
        assert_eq!(export_format("stackup"), Some(ui::ExportFormat::Stackup));
        assert_eq!(export_format("netlist"), Some(ui::ExportFormat::SchNetlist));

        let sch_dir = tempfile::Builder::new().prefix("kb-sch-dirty-").tempdir().unwrap();
        let root_sch = sch_dir.path().join("root.kicad_sch");
        let sub_sch = sch_dir.path().join("sub.kicad_sch");
        let leaf_sch = sch_dir.path().join("leaf.kicad_sch");
        let other_sch = sch_dir.path().join("other.kicad_sch");
        std::fs::write(
            &root_sch,
            "(kicad_sch (version 20250114) (sheet (at 0 0) (size 10 10) (uuid \"11111111-1111-1111-1111-111111111111\") (property \"Sheetname\" \"Sub\" (at 0 0 0)) (property \"Sheetfile\" \"sub.kicad_sch\" (at 0 0 0))))\n",
        )
        .unwrap();
        std::fs::write(
            &sub_sch,
            "(kicad_sch (version 20250114) (sheet (at 0 0) (size 10 10) (uuid \"22222222-2222-2222-2222-222222222222\") (property \"Sheetname\" \"Leaf\" (at 0 0 0)) (property \"Sheetfile\" \"leaf.kicad_sch\" (at 0 0 0))))\n",
        )
        .unwrap();
        std::fs::write(&leaf_sch, "(kicad_sch (version 20250114))\n").unwrap();
        std::fs::write(&other_sch, "(kicad_sch (version 20250114))\n").unwrap();

        // With hierarchy.tree not yet loaded (empty cached_files), target set still walks root -> sub -> leaf.
        let targets = schematic_export_target_set(&root_sch, &[]);
        assert_eq!(targets.len(), 3);
        assert!(has_dirty_schematic_in_target(&targets, &[sub_sch.clone()]));
        assert!(has_dirty_schematic_in_target(&targets, &[leaf_sch.clone()]));
        assert!(!has_dirty_schematic_in_target(&targets, &[other_sch.clone()]));

        let tmp = tempfile::Builder::new().prefix("kb-export-check-").tempdir().unwrap();
        let began = std::time::SystemTime::now() - std::time::Duration::from_secs(1);
        // Preexisting Gerber and unchanged recent drill file must NOT satisfy a zero-output drill run
        std::fs::write(tmp.path().join("amp-F_Cu.gbr"), "%FSLAX46Y46*%\n").unwrap();
        std::fs::write(tmp.path().join("amp.drl"), "M48\nM30\n").unwrap();
        let before_drill = export_snapshot(tmp.path(), true, ui::ExportFormat::ExcellonDrill);
        assert!(
            !fresh_export_written(tmp.path(), true, ui::ExportFormat::ExcellonDrill, &before_drill, began),
            "unchanged preexisting drill and unrelated Gerber must not count as a fresh drill export"
        );
        std::fs::write(tmp.path().join("amp-NPTH.drl"), "M48\nT1C0.8\nM30\n").unwrap();
        assert!(fresh_export_written(
            tmp.path(),
            true,
            ui::ExportFormat::ExcellonDrill,
            &before_drill,
            began
        ));
    }

    #[cfg(unix)]
    #[test]
    fn blood_pcb_render_fallback_validates_png_and_rejects_empty_runs() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::Builder::new().prefix("kb-render-fb-").tempdir().unwrap();
        let board = tmp.path().join("board.kicad_pcb");
        std::fs::write(&board, "(kicad_pcb)\n").unwrap();
        let out_png = tmp.path().join("board.png");

        // Pre-seed a valid sentinel PNG so we can verify failed runs never overwrite it.
        let sentinel_path = tmp.path().join("sentinel.png");
        image::RgbaImage::from_pixel(2, 2, image::Rgba([10, 20, 30, 255]))
            .save(&sentinel_path)
            .unwrap();
        let sentinel_bytes = std::fs::read(&sentinel_path).unwrap();
        std::fs::write(&out_png, &sentinel_bytes).unwrap();

        let make_cli = |name: &str, body: &str| {
            let p = tmp.path().join(name);
            std::fs::write(&p, body).unwrap();
            let mut perms = std::fs::metadata(&p).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&p, perms).unwrap();
            p
        };

        // 1. Zero-exit CLI that writes nothing must fail and leave out_png intact
        let noop_cli = make_cli("noop-cli.sh", "#!/bin/sh\nexit 0\n");
        assert!(run_blood_pcb_render(&noop_cli, &board, &out_png, 32, 24).is_err());
        assert_eq!(std::fs::read(&out_png).unwrap(), sentinel_bytes);

        // 2. Truncated PNG (signature + FAKE) must fail and leave out_png intact
        let trunc_cli = make_cli(
            "trunc-cli.sh",
            "#!/bin/sh\nout=\"\"\nwhile [ \"$#\" -gt 0 ]; do\n  case \"$1\" in -o) out=\"$2\"; shift 2 ;; *) shift ;; esac\ndone\nprintf '\\211PNG\\r\\n\\032\\nFAKE' > \"$out\"\n",
        );
        assert!(run_blood_pcb_render(&trunc_cli, &board, &out_png, 32, 24).is_err());
        assert_eq!(std::fs::read(&out_png).unwrap(), sentinel_bytes);

        // 3. Valid PNG with wrong dimensions (1x1 instead of 32x24) must fail and leave out_png intact
        let wrong_size = tmp.path().join("1x1.png");
        image::RgbaImage::from_pixel(1, 1, image::Rgba([1, 2, 3, 255]))
            .save(&wrong_size)
            .unwrap();
        let wrong_cli = make_cli(
            "wrong-size-cli.sh",
            &format!(
                "#!/bin/sh\nout=\"\"\nwhile [ \"$#\" -gt 0 ]; do\n  case \"$1\" in -o) out=\"$2\"; shift 2 ;; *) shift ;; esac\ndone\ncp '{}' \"$out\"\n",
                wrong_size.display()
            ),
        );
        assert!(run_blood_pcb_render(&wrong_cli, &board, &out_png, 32, 24).is_err());
        assert_eq!(std::fs::read(&out_png).unwrap(), sentinel_bytes);

        // 4. Positive control: CLI verifies `pcb render`, `--width 32`, `--height 24`, and writes a real 32x24 PNG
        let good_src = tmp.path().join("32x24.png");
        image::RgbaImage::from_pixel(32, 24, image::Rgba([40, 180, 90, 255]))
            .save(&good_src)
            .unwrap();
        let good_bytes = std::fs::read(&good_src).unwrap();
        let good_cli = make_cli(
            "good-cli.sh",
            &format!(
                "#!/bin/sh\nif [ \"$1\" != \"pcb\" ] || [ \"$2\" != \"render\" ]; then exit 2; fi\nout=\"\"; w=\"\"; h=\"\"\nwhile [ \"$#\" -gt 0 ]; do\n  case \"$1\" in\n    -o) out=\"$2\"; shift 2 ;;\n    --width) w=\"$2\"; shift 2 ;;\n    --height) h=\"$2\"; shift 2 ;;\n    *) shift ;;\n  esac\ndone\nif [ \"$w\" != \"32\" ] || [ \"$h\" != \"24\" ]; then exit 3; fi\ncp '{}' \"$out\"\n",
                good_src.display()
            ),
        );
        run_blood_pcb_render(&good_cli, &board, &out_png, 32, 24).unwrap();
        assert_eq!(std::fs::read(&out_png).unwrap(), good_bytes);
    }
}

fn find_blood_cli() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok();
    find_blood_cli_for(
        std::env::consts::EXE_SUFFIX,
        &|k| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from),
        exe.as_deref(),
    )
}

fn find_blood_cli_for(
    exe_suffix: &str,
    env_get: &dyn Fn(&str) -> Option<PathBuf>,
    current_exe: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(path) = env_get("KICAD_BLOOD_CLI") {
        return Some(path);
    }
    let name = format!("blood-kicad-cli{exe_suffix}");
    let mut dirs = Vec::new();
    if let Some(root) = env_get("BACKPLANE_KICAD_BLOOD") {
        dirs.extend(["build", "bin", "lib", ""].map(|d| root.join(d)));
    }
    if let Some(dir) = env_get("KICAD_BLOOD_LIB").and_then(|p| p.parent().map(Path::to_path_buf)) {
        dirs.push(dir);
    }
    if let Some(dir) = current_exe.and_then(Path::parent) {
        dirs.push(dir.to_path_buf());
        dirs.push(dir.join("kicad-blood"));
    }
    dirs.into_iter().map(|d| d.join(&name)).find(|p| p.is_file())
}

/// The kind of an item as a heading: "no_connect" is "No connect".
fn heading(fields: &[(String, String, bool)]) -> String {
    let kind = fields.iter().find(|f| f.0 == "Kind").map_or("item".into(), |f| f.1.replace('_', " "));
    kind[..1].to_uppercase() + &kind[1..]
}
