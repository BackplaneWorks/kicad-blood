//! Blood owns the document. All arrays below are owned copies, valid for one
//! revision. Handles never escape this module or have concurrent callers.
use super::*;
use crate::canvas::{Item, Shape, text_width};
use kicad_blood_sys::*;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    ffi::CStr,
    sync::OnceLock,
};

#[path = "children.rs"]
mod children;
pub use children::Child;
#[path = "review.rs"]
mod review;
#[path = "placement.rs"]
pub(crate) mod placement;
#[path = "board_edits.rs"]
pub(crate) mod board_edits;
use board_edits::Batch;
#[path = "fill.rs"]
mod fill;
#[path = "drag_shapes.rs"]
mod drag_shapes;
#[path = "exposed.rs"]
mod exposed;
#[path = "new_ids.rs"]
mod new_ids;
#[path = "routing.rs"]
mod routing;
#[path = "arc_drag.rs"]
mod arc_drag;
#[path = "router_drag.rs"]
mod router_drag;
#[path = "track_drag.rs"]
pub(super) mod track_drag;
#[path = "plates.rs"]
pub(crate) mod plates;
#[path = "via_spans.rs"]
mod via_spans;
#[path = "pair.rs"]
mod pair;
#[path = "nets.rs"]
mod nets;
#[path = "sections.rs"]
mod sections;
#[path = "change_symbol.rs"]
pub(crate) mod change_symbol;
#[path = "arrange.rs"]
pub(crate) mod arrange;
#[path = "bulk.rs"]
pub(crate) mod bulk;
#[path = "cleanup.rs"]
pub(crate) mod cleanup;
#[path = "tidy_drawings.rs"]
pub(crate) mod tidy_drawings;
#[path = "dimensions.rs"]
pub(crate) mod dimensions;
#[path = "drills.rs"]
pub(crate) mod drills;
#[path = "drill_charts.rs"]
mod drill_charts;
#[path = "stackup_table.rs"]
mod stackup_table;
#[path = "statistics.rs"]
pub mod statistics;
#[path = "pads.rs"]
pub mod pads;
#[path = "pad_pieces.rs"]
mod pad_pieces;
#[path = "padstack.rs"]
pub mod padstack;
#[path = "teardrops.rs"]
pub mod teardrops;
#[path = "pictures.rs"]
pub(crate) mod pictures;
#[path = "figures.rs"]
pub(crate) mod figures;
#[path = "ellipses.rs"]
pub(crate) mod ellipses;
#[path = "pivots.rs"]
pub mod pivots;
#[path = "sheet_drag.rs"]
pub mod sheet_drag;
#[path = "sheet_pin_slide.rs"]
pub mod sheet_pin_slide;
#[path = "sheet_figures.rs"]
mod sheet_figures;
#[path = "convert.rs"]
mod convert;
#[path = "mend.rs"]
mod mend;
#[path = "via_stacks.rs"]
pub mod via_stacks;
#[path = "outset.rs"]
pub mod outset;
#[path = "corner_cuts.rs"]
pub(crate) mod corner_cuts;
#[path = "zone_settings.rs"]
mod zone_settings;
#[path = "zone_shapes.rs"]
pub(crate) mod zone_shapes;
#[path = "connection.rs"]
pub(crate) mod connection;
#[path = "groups.rs"]
mod groups;
#[path = "new_copies.rs"]
pub(crate) mod new_copies;
#[path = "clipboard.rs"]
pub(crate) mod clipboard;
#[path = "instances.rs"]
pub(crate) mod instances;
#[path = "sheet_nets.rs"]
pub(crate) mod sheet_nets;
pub use nets::NetRow;
#[path = "tune.rs"]
mod tune;
#[path = "ratsnest.rs"]
mod ratsnest;
#[path = "pieces.rs"]
pub mod pieces;
#[path = "recycle.rs"]
mod recycle;
pub use ratsnest::{Loose, RouteTarget, Unrouted};
#[path = "board_text.rs"]
mod board_text;
#[path = "look.rs"]
pub(crate) mod look;
#[path = "joints.rs"]
mod joints;
#[path = "sheet_symbols.rs"]
mod sheet_symbols;
#[path = "sheet_rule_area.rs"]
mod sheet_rule_area;
pub(crate) use back_annotate::letter as unit_letter;
#[path = "units.rs"]
pub mod units;
#[path = "sheet_fields.rs"]
mod sheet_fields;
#[path = "sheet_settings.rs"]
pub(crate) mod sheet_settings;
#[path = "autoplace.rs"]
mod autoplace;
use joints::Doing;
#[path = "junctions.rs"]
mod junctions;
#[path = "text_vars.rs"]
pub(crate) mod text_vars;
#[path = "old_footprint.rs"]
mod old_footprint;
#[path = "change_footprint.rs"]
mod change_footprint;
pub use change_footprint::{FootprintLine, FootprintPlan, PadChanges, Placed, Shelf, Taking};
#[path = "update_pcb.rs"]
mod update_pcb;
#[path = "back_annotate.rs"]
mod back_annotate;
#[path = "renew.rs"]
pub(crate) mod renew;
#[path = "pin_swaps.rs"]
pub(crate) mod pin_swaps;
#[path = "on_pins.rs"]
pub mod on_pins;
#[path = "loose_ends.rs"]
pub(crate) mod loose_ends;
#[path = "back_nets.rs"]
pub(crate) mod back_nets;
pub use back_annotate::{BackKind, BackLine, BackOptions, SchematicUpdate, plan_back_annotation};
pub use update_pcb::{BoardUpdate, Sheets, UpdateKind, UpdateLine, UpdateOptions};
pub use board_edits::length;
pub use routing::Sizes;
pub use fill::{Fill, Filled, STALE as FILL_STALE};

pub(super) type R<T> = Result<T, String>;
type Raw = kicad_scene_Item;
pub(super) type Api = &'static Blood;

// The runtime installs thread exit hooks, so never unload it while worker
// threads still exist. A failed load may be retried.
static LIB: OnceLock<Blood> = OnceLock::new();
struct Thread(Api);
impl Drop for Thread {
    fn drop(&mut self) {
        unsafe { self.0.blood_thread_leave() }
    }
}
thread_local! { static THREAD: Thread = Thread(LIB.get().unwrap()); }

pub(super) fn api() -> Api {
    THREAD.with(|t| t.0)
}

/// What Blood calls a request that cannot be met.
pub(super) const NO_WAY: &str = "invalid operation";
pub(super) fn status(op: &str, code: i32) -> R<()> {
    if code == KB_OK as i32 {
        return Ok(());
    }
    let detail = match code {
        0 => unsafe {
            let msg = api().blood_last_trap_msg();
            if msg.is_null() {
                "runtime trap".into()
            } else {
                CStr::from_ptr(msg).to_string_lossy().into_owned()
            }
        },
        KB_E_CLAIMED => CLAIMED.into(),
        KB_E_DEPENDENCY => "symbol definition is still in use".into(),
        KB_E_BUSY => "document busy".into(),
        KB_E_STALE => "stale edit".into(),
        KB_E_NOT_FOUND => "item or history entry not found".into(),
        KB_E_PARSE => "parse failed".into(),
        KB_E_REFUSED => "edit refused".into(),
        KB_E_INVALID => NO_WAY.into(),
        KB_E_IO => "file I/O error".into(),
        _ => format!("status {code}"),
    };
    Err(format!("Blood {op}: {detail}"))
}

// FFI writes to an exclusive allocation and reports element counts. Start
// with doc_info's known length, or retry the size query for variable results.
// Nothing is filled in beforehand, which would take as long as the read itself.
pub(super) fn read<T: Default + Clone>(
    size: u64,
    call: impl FnMut(*mut T, usize, *mut u64) -> i32,
) -> R<Vec<T>> {
    let mut out = Vec::new();
    read_into(&mut out, size, call)?;
    Ok(out)
}
/// `read` into memory that is there already: the pages of a large new list take longer to get than to fill.
fn read_into<T: Default + Clone>(
    out: &mut Vec<T>,
    size: u64,
    mut call: impl FnMut(*mut T, usize, *mut u64) -> i32,
) -> R<()> {
    out.clear();
    let mut n = size;
    for _ in 0..2 {
        let len = usize::try_from(n).map_err(|e| e.to_string())?;
        out.try_reserve(len).map_err(|e| e.to_string())?;
        let code = call(out.as_mut_ptr(), len, &mut n);
        if code == KB_E_SMALL {
            continue;
        }
        status("read", code)?;
        if n > len as u64 {
            return Err("Blood returned invalid length".into());
        }
        // SAFETY: there is room for `len`, `n` is no more, and the engine has written the first `n`.
        unsafe { out.set_len(n as usize) };
        return Ok(());
    }
    Err("Blood result grew during read".into())
}

fn xy(x: i64, y: i64) -> XY {
    [mm(x), mm(y)]
}
fn units(n: f64) -> R<i64> {
    if !n.is_finite() || n.abs() > 1e10 {
        return Err("Coordinate or angle out of range".into());
    }
    Ok((n * 1e6).round() as i64)
}
fn slice<T>(v: &[T], start: u32, n: u32) -> R<&[T]> {
    v.get(start as usize..)
        .and_then(|s| s.get(..n as usize))
        .ok_or_else(|| "Invalid Blood array range".into())
}

#[derive(Default)]
struct Doc {
    h: u64,
    fonts: board_text::Fonts,
    looks: look::Looks,
    legacy_dots: Option<bool>,
    /// Closes the handle after the last view of it. A reader has none.
    open: Option<Shown>,
    locked: HashMap<u64, bool>,
    groups: groups::Groups,
    refs: Option<HashMap<String, Option<u64>>>,
    rev: u64,
    /// After a turned drag, at this revision: how many edits are still to come that turn what was dragged.
    turning: Option<(u64, u8)>,
    redo_count: u64,
    kind: u32,
    project: String,
    /// The project a sheet is shown in, which its file name does not tell, and which copy of the
    /// sheet it is: the full path from the root's UUID on.
    here: Option<(String, String)>,
    /// Where that copy is, and whether a text on it says so.
    place: text_vars::Place,
    placed: std::cell::Cell<bool>,
    /// How long the text of all of it was when last written out.
    written: std::cell::Cell<u64>,
    remote_keys: std::cell::RefCell<BTreeSet<String>>,
    remote: std::sync::Arc<HashMap<String, String>>,
    // Only detached previews carry a variant and the root project file.
    assembly: Option<(String, PathBuf)>,
    /// Where the file was opened: the project's own libraries are beside it.
    folder: PathBuf,
    items: Vec<Raw>,
    /// Memory for the next `items`, primitives and points.
    spare: Vec<Raw>,
    prims: Vec<kicad_scene_Prim>,
    points: Vec<kicad_scene_Pt>,
    ids: Vec<u64>,
    pieces: pieces::Pieces,
    /// The pins of the sheet's symbols, for this revision and copy.
    known_pins: Option<((u64, Option<(String, String)>), std::sync::Arc<Vec<pin_swaps::Swappable>>)>,
    index: HashMap<u64, usize>,
    stable: HashMap<(u64, u64), u64>,
    strings: Vec<u8>,
    layers: Vec<LayerInfo>,
    scene: Option<Scene>,
    /// For the next scene to be made from this one, on a board that allows it.
    keep: Option<recycle::Keep>,
    layout: Option<std::sync::Arc<crate::canvas::worksheet::Layout>>,
    page: Option<crate::editors::page_settings::PageSettings>,
    /// The record each of the scene's shapes was drawn for.
    owners: Vec<u32>,
    /// The dimensions on a board, for drawing them and telling what the mouse is on.
    /// By item: those in a footprint share its id.
    dimensions: HashMap<u32, dimensions::Dimension>,
    pictures: pictures::Pictures,
    drills: drills::Drills,
    rules: routing::Rules,
    fans: pair::Fans,
    stacks: via_stacks::Stacks,
    measured: tune::Measured,
    classes_known: nets::Classes,
    airwires: ratsnest::Known,
    sheet_nets: sheet_nets::SheetNets,
}
/// An open document, for as long as anything shows it.
struct Open {
    h: u64,
    project: String,
    folder: PathBuf,
    views: std::sync::atomic::AtomicUsize,
    /// As they were when it was opened, for further views.
    kept: std::sync::Mutex<(via_stacks::Stacks, board_text::Fonts)>,
}
/// One view of it. Freeing a view takes a while, so it counts no longer once it was given up.
struct Shown {
    open: std::sync::Arc<Open>,
    given_up: bool,
}
impl Shown {
    fn give_up(&mut self) {
        if !std::mem::replace(&mut self.given_up, true) {
            self.open.views.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        }
    }
}
impl Drop for Shown {
    fn drop(&mut self) {
        self.give_up();
    }
}
impl Origin for Open {
    fn view(self: std::sync::Arc<Self>) -> R<Box<dyn Session + Send>> {
        let mut doc = Doc::default();
        doc.h = self.h;
        doc.show(self)?;
        Ok(Box::new(doc))
    }
    fn unsaved(&self) -> R<bool> {
        let mut info = kicad_ffi_Info::default();
        status("info", unsafe { api().kb_doc_info(self.h, &mut info) })?;
        Ok(info.dirty != 0)
    }
    fn text(&self) -> R<Vec<u8>> {
        let _turn = agents::person();
        read(0, |p, n, r| unsafe { api().kb_doc_serialize(self.h, p, n, r) })
    }
    fn handle(&self) -> u64 {
        self.h
    }
    fn ask(&self, op: &str, input: &Value) -> R<Value> {
        let _turn = agents::person();
        let bytes = serde_json::to_vec(input).map_err(|e| e.to_string())?;
        let reply = read(65536, |p, n, r| unsafe {
            api().kb_doc_engine_dispatch(self.h, op.as_ptr(), op.len(), bytes.as_ptr(), bytes.len(), p, n, r)
        })?;
        serde_json::from_slice(&reply).map_err(|e| format!("Invalid Blood reply: {e}"))
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        agents::withdraw(self.h);
        // An agent's request may have the document; closing it then would do nothing.
        let _turn = agents::person();
        unsafe {
            api().kb_doc_close(self.h);
        }
    }
}

pub(super) fn library() -> R<Api> {
    if LIB.get().is_none() {
        // Only load the installed engine or an explicitly selected developer build.
        let lib = unsafe { load()? };
        if unsafe { lib.kb_abi_version() } != 1 {
            return Err("Unsupported Blood ABI".into());
        }
        let _ = LIB.set(lib);
    }
    Ok(api())
}

/// Run a pure route preview. This function takes no document handle, and can
/// run on a background worker. JSON null denotes a rejected candidate.
pub fn preview(op: &str, input: &Value) -> Result<Value, String> {
    let name = op.strip_prefix("kiapi.backplane.v2.").unwrap_or(op);
    if !name.starts_with("route.")
        && !matches!(
            name,
            "RunInteractiveRoute"
                | "RunSketchRoute"
                | "RunDiffPairRoute"
                | "RunOptimizeTracks"
                | "RunLengthTune"
        )
    {
        return Err(format!("Unsupported routing preview: {op}"));
    }
    dispatch(name, input)
}

/// An engine request that needs no open document, so it can run on a worker.
pub(super) fn dispatch(name: &str, input: &Value) -> Result<Value, String> {
    let a = library()?;
    let bytes = serde_json::to_vec(input).map_err(|e| e.to_string())?;
    let reply = read(4096, |p, n, r| unsafe {
        a.kb_engine_dispatch(
            name.as_ptr(),
            name.len(),
            bytes.as_ptr(),
            bytes.len(),
            p,
            n,
            r,
        )
    })?;
    serde_json::from_slice(&reply).map_err(|e| format!("Invalid Blood reply: {e}"))
}

struct Profile(Option<std::time::Instant>);
impl Profile {
    fn start() -> Self {
        Self(std::env::var_os("KB_PROFILE_ENGINE").map(|_| std::time::Instant::now()))
    }
    fn mark(&mut self, stage: &str) {
        if let Some(last) = &mut self.0 {
            let now = std::time::Instant::now();
            eprintln!(
                "{{\"timing\":\"{stage}\",\"ms\":{:.3}}}",
                now.duration_since(*last).as_secs_f64() * 1000.
            );
            *last = std::time::Instant::now();
        }
    }
}

pub(super) fn open_session(path: &Path) -> Result<Box<dyn Session + Send>, String> {
    Ok(Box::new(open_doc(path)?))
}

fn open_doc(path: &Path) -> R<Doc> {
    let mut profile = Profile::start();
    library()?;
    profile.mark("engine_load");
    // From before the file is read, so that a change during the read is noticed.
    let stamp = Stamp::of(path);
    let routable = path.extension().is_some_and(|e| e == "kicad_pcb");
    let from_bytes = |bytes: &[u8]| {
        let mut h = 0;
        let code = if routable {
            unsafe { api().kb_doc_open_bytes_routable(bytes.as_ptr(), bytes.len(), &mut h) }
        } else {
            unsafe { api().kb_doc_open_bytes(bytes.as_ptr(), bytes.len(), &mut h) }
        };
        status("open", code).map_err(|e| format!("{}: {e}", path.display())).map(|_| h)
    };
    let mut h = if let Some(name) = path.to_str() {
        if name.contains('\0') {
            return Err("Invalid path".into());
        }
        let mut h = 0;
        let code = if routable {
            unsafe { api().kb_doc_open_routable(name.as_ptr(), name.len(), &mut h) }
        } else {
            unsafe { api().kb_doc_open(name.as_ptr(), name.len(), &mut h) }
        };
        status("open", code).map_err(|e| format!("{}: {e}", path.display()))?;
        h
    } else {
        from_bytes(&fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?)?
    };
    profile.mark("blood_open");
    let shown = |h: u64| {
        let mut doc = Doc::default();
        doc.h = h;
        status("enable co-edit history", unsafe { api().kb_set_coedit_undo(h, 1) })?;
        doc.show(std::sync::Arc::new(Open {
            h,
            views: Default::default(),
            project: path.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
            folder: path.parent().unwrap_or(Path::new("")).to_owned(),
            kept: std::sync::Mutex::new(if routable { (via_stacks::Stacks::of_file(path), board_text::Fonts::of_board(path)) } else { Default::default() }),
        }))?;
        R::Ok(doc)
    };
    let mut doc = shown(h)?;
    // An item is edited by its id. Files out of scripts have items without.
    let nameless = |t: &Raw| (t.uuid_hi, t.uuid_lo) == (0, 0) && !matches!(t.kind, KB_ITEM_PIN | KB_ITEM_FIELD);
    if doc.items.iter().any(nameless)
        && let Some(text) = fs::read_to_string(path).ok().as_deref().and_then(new_ids::filled)
        && Stamp::of(path) == stamp
    {
        h = from_bytes(text.as_bytes())?;
        doc = shown(h)?;
    }
    agents::offer(h, path, stamp);
    Ok(doc)
}

impl Doc {
    fn show(&mut self, open: std::sync::Arc<Open>) -> R<()> {
        self.project = open.project.clone();
        self.folder = open.folder.clone();
        {
            let kept = open.kept.lock().unwrap_or_else(|e| e.into_inner());
            (self.stacks, self.fonts) = (kept.0.beside(), kept.1.clone());
        }
        open.views.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.open = Some(Shown { open, given_up: false });
        self.refresh()?;
        self.fonts.none = false;
        Ok(())
    }
    fn text_at(&self, off: u32, len: u32) -> R<&str> {
        std::str::from_utf8(slice(&self.strings, off, len)?).map_err(|e| e.to_string())
    }
    fn get(&self, id: u64) -> R<Raw> {
        self.index
            .get(&id)
            .map(|&i| self.items[i])
            .ok_or_else(|| format!("Unknown item {id}"))
    }
    /// The text of all of it. With too little room the engine writes everything twice, once only to
    /// find the length, so this asks for a little more than it took before.
    fn written_out(&self) -> R<Vec<u8>> {
        let last = self.written.get();
        let text = read(last + last / 64, |p, n, r| unsafe { api().kb_doc_serialize(self.h, p, n, r) })?;
        self.written.set(text.len() as u64);
        Ok(text)
    }
    fn refresh(&mut self) -> R<()> {
        let mut profile = Profile::start();
        let h = self.h;
        let a = api();
        let mut info = kicad_ffi_Info::default();
        status("info", unsafe { a.kb_doc_info(h, &mut info) })?;
        profile.mark("blood_info");
        let before = self.set_aside(info.kind, info.revision);
        self.kind = info.kind;
        self.rev = info.revision;
        self.redo_count = info.redo_count;
        self.remote_keys.get_mut().clear();
        if before.is_some() {
            self.items = std::mem::take(&mut self.spare);
        }
        read_into(&mut self.items, info.item_count, |p, n, r| unsafe {
            a.kb_scene_items(h, p, n, r)
        })?;
        read_into(&mut self.strings, info.string_bytes, |p, n, r| unsafe {
            a.kb_scene_strings(h, p, n, r)
        })?;
        profile.mark("scene_items");
        self.refs = None;
        self.locked.clear();
        let (mut steady, before) = match before.map(|b| self.steady(b, info.prim_count as usize)) {
            Some(Ok(steady)) => (Some(steady), None),
            Some(Err(before)) => (None, Some(before)),
            None => (None, None),
        };
        // Lists that are made by looking at every item hold as long as none of their kind changed.
        let calm = |kinds: &[u32]| steady.as_ref().is_some_and(|s| kinds.iter().all(|k| !s.kinds.contains(k)));
        let in_place = steady.is_some() || before.as_ref().is_some_and(|b| self.in_place(b));
        if !in_place {
            self.ids.clear();
            self.index.clear();
        }
        for (i, t) in self.items.iter().enumerate().filter(|_| !in_place) {
            let id = if t.parent != KB_NONE {
                *self
                    .ids
                    .get(t.parent as usize)
                    .ok_or("Invalid Blood parent")?
            } else {
                let next = self.stable.len() as u64 + 1;
                let id = if (t.uuid_hi, t.uuid_lo) == (0, 0) {
                    (1 << 63) | i as u64
                } else {
                    *self.stable.entry((t.uuid_hi, t.uuid_lo)).or_insert(next)
                };
                self.index.insert(id, i);
                id
            };
            self.ids.push(id)
        }
        // Which place is a piece holds as long as no part and no text changed.
        let same_pieces = calm(&[KB_ITEM_TEXT, KB_ITEM_FIELD, KB_ITEM_FOOTPRINT, KB_ITEM_PIN, KB_ITEM_SHEET_PIN, KB_ITEM_SYMBOL, KB_ITEM_SHEET]);
        if !same_pieces {
            self.read_pieces();
        }
        if !calm(&[KB_ITEM_GROUP]) {
            self.groups = groups::Groups::read(self)?;
        }
        let layers = read(info.layer_count, |p, n, r| unsafe {
            a.kb_scene_layers(h, p, n, r)
        })?;
        self.layers.clear();
        for l in layers {
            self.layers.push(LayerInfo::new(
                l.id,
                self.text_at(l.name_off, l.name_len)?.to_owned(),
            ));
        }
        profile.mark("scene_index");
        let mut prims = std::mem::take(&mut self.prims);
        read_into(&mut prims, info.prim_count, |p, n, r| unsafe {
            a.kb_scene_prims(h, p, n, r)
        })?;
        let mut pts = std::mem::take(&mut self.points);
        read_into(&mut pts, info.point_count, |p, n, r| unsafe {
            a.kb_scene_points(h, p, n, r)
        })?;
        profile.mark("scene_arrays");
        let named = self.named()?;
        profile.mark("references");
        self.read_looks()?;
        if !calm(&[KB_ITEM_DIMENSION]) {
            self.dimensions = self.read_dimensions();
        }
        let no_pictures = calm(&[KB_ITEM_IMAGE]) && !steady.as_ref().is_some_and(|s| s.before().has_pictures());
        let no_drills = self.drills.is_empty() && steady.as_ref().is_some_and(|s| s.changed(&self.items).all(|t| matches!(self.charted(t), Ok(None))));
        let (pictures, frames) = if no_pictures { Default::default() } else { self.read_pictures() };
        let drills = std::mem::take(&mut self.drills);
        let plain = frames.is_empty() && drills.is_empty();
        self.drills = drills;
        steady = steady.filter(|s| plain && prims.len() as u64 == info.prim_count && s.before().same_layers(&self.layers));
        let mut carry = before.filter(|_| plain).and_then(|b| self.carry(b, prims.len()));
        let colors: HashMap<_, _> = self.layers.iter().map(|l| (l.id, l.color)).collect();
        // File order often puts filled zones last, obscuring all traces.
        // Preserve source order within each paint pass.
        let mut passes: [Vec<(Item, u32)>; 9] = Default::default();
        passes[8].extend(frames);
        let layer_id = |name: &str| self.layers.iter().find(|l| l.name == name).map(|l| l.id);
        let front = layer_id("F.Cu");
        let back = layer_id("B.Cu");
        let infer = info.kind == KB_DOC_SCHEMATIC && match self.legacy_dots {
            Some(legacy) => legacy,
            None => {
                let legacy = junctions::legacy(&self.render()?);
                self.legacy_dots = Some(legacy);
                legacy
            }
        };
        profile.mark("scene_carry");
        let mut joints = junctions::Contacts::default();
        let vars = std::cell::OnceCell::new();
        let mut drawn = HashMap::new();
        let whole = [0..prims.len()];
        let mut spelled = vec![];
        let fresh = steady.as_ref().map(|s| &s.fresh).or(carry.as_ref().map(|c| &c.fresh));
        for p in fresh.map_or(&whole[..], |f| f).iter().flat_map(|r| &prims[r.clone()]).copied() {
            if p.kind == KB_PRIM_TEXT && slice(&self.strings, p.first, p.count)?.windows(2).any(|w| w == b"${" || w == b"@{") {
                let mut t = self.items[p.item as usize];
                while t.parent != KB_NONE {
                    t = self.items[t.parent as usize];
                }
                spelled.push((t.uuid_hi, t.uuid_lo));
            }
            let id = *self
                .ids
                .get(p.item as usize)
                .ok_or("Invalid Blood primitive owner")?;
            let layer = p.layer;
            let color = if p.flags & (KB_FLAG_HOLE | KB_FLAG_BACKGROUND) != 0
                || layer == KB_LAYER_HOLE as i32
            {
                0x10161eff
            } else {
                *colors.get(&layer).unwrap_or(&0x9ca3afff)
            };
            let kind = self.items[p.item as usize].kind;
            let body = (kind == KB_ITEM_SYMBOL && layer == KB_LAYER_SYMBOL as i32)
                .then(|| self.looks.of_body(self.items[p.item as usize], p.kind == KB_PRIM_TEXT, &mut drawn))
                .flatten();
            let pass = if matches!(info.kind, KB_DOC_SCHEMATIC | KB_DOC_SYMBOL_LIB) {
                match layer as u32 {
                    // The cross over a part or sheet that is not to be fitted.
                    KB_LAYER_NOTES if matches!(kind, KB_ITEM_SYMBOL | KB_ITEM_SHEET) => 6,
                    KB_LAYER_NOTES | KB_LAYER_SHEET => 0,
                    KB_LAYER_WIRE | KB_LAYER_BUS => 1,
                    KB_LAYER_SYMBOL if p.flags & KB_FLAG_BACKGROUND != 0 => 2,
                    KB_LAYER_SYMBOL if p.flags & KB_FLAG_FILLED != 0 && body.is_some_and(|b| b.under) => 2,
                    KB_LAYER_SYMBOL => 3,
                    KB_LAYER_PIN => 4,
                    KB_LAYER_JUNCTION | KB_LAYER_NO_CONNECT => 5,
                    _ => 6,
                }
            } else if info.kind != KB_DOC_BOARD {
                1
            } else if layer == KB_LAYER_HOLE as i32 {
                8
            } else if kind == KB_ITEM_ZONE {
                0
            } else if matches!(kind, KB_ITEM_TRACK | KB_ITEM_PAD | KB_ITEM_VIA) {
                let base = if Some(layer) == front {
                    5
                } else if Some(layer) == back {
                    3
                } else {
                    1
                };
                base + usize::from(kind != KB_ITEM_TRACK)
            } else {
                7
            };
            let color = if info.kind == KB_DOC_BOARD && pass == 0 && p.flags & KB_FLAG_FILLED != 0 {
                (color & 0xffffff00) | 0x52
            } else {
                color
            };
            let out = &mut passes[pass];
            if infer && kind == KB_ITEM_WIRE && p.kind == KB_PRIM_POLYLINE {
                for pair in slice(&pts, p.first, p.count)?.windows(2) {
                    joints.wire((pair[0].x, pair[0].y), (pair[1].x, pair[1].y), p.item);
                }
            }
            if p.kind == KB_PRIM_TEXT && kind != KB_ITEM_PAD {
                let mut text = self.text_at(p.first, p.count)?.to_owned();
                if let Some((old, new)) = named.get(&id)
                    && self.is_reference(p.item)?
                    && let Some(unit) = text.strip_prefix(old.as_str())
                {
                    text = format!("{new}{unit}");
                }
                if layer == KB_LAYER_PIN_NAME as i32
                    && let Some(other) = self.looks.alternate(self.items[p.item as usize])
                {
                    text = other.to_owned();
                }
                if text.contains('{') {
                    text = text_vars::plain(&text);
                }
                if text.contains("${") || text.contains("@{") {
                    text = self.spelled(&text, self.layer_name(layer), self.sheet_symbol(p.item).as_deref(), &vars);
                }
                for (shape, cut) in self.lettering(&p, &text)? {
                    for (shape, color) in self.inked(&p, id, if cut { 0x10161eff } else { color }, shape, body) {
                        out.push((Item { id, layer, color, shape }, p.item));
                    }
                }
                continue;
            }
            let a = xy(p.x0, p.y0);
            let b = xy(p.x1, p.y1);
            let w = mm(p.width);
            let stroke = if p.flags & KB_FLAG_FILLED != 0 {
                0.
            } else {
                w.max(0.001)
            };
            // The line around a filled shape. Copper of a zone has none, and a drawing on a sheet that
            // names no width has the usual one.
            let edge = match p.flags & KB_FLAG_FILLED != 0 && p.kind != KB_PRIM_TEXT {
                true if info.kind == KB_DOC_BOARD && kind == KB_ITEM_ZONE => 0.,
                true if w == 0. && matches!(layer as u32, KB_LAYER_SYMBOL | KB_LAYER_NOTES) => look::LINE,
                true => w,
                false => 0.,
            };
            if kind == KB_ITEM_DIMENSION {
                // The engine has the line between the points it measures, not what KiCad draws.
                if let Some(d) = self.dimensions.get(&p.item) {
                    out.extend(d.shapes().into_iter().map(|shape| (Item { id, layer, color, shape }, p.item)));
                    continue;
                }
            }
            // A polyline may have an open outline. Close it only for the fill.
            if self.kind == KB_DOC_SCHEMATIC && w > 0.
                && matches!(p.kind, KB_PRIM_POLYGON | KB_PRIM_POLYLINE | KB_PRIM_CIRCLE)
                && let Some(hatch) = self.hatching(self.items[p.item as usize], body, color)
            {
                let boundary = if p.kind == KB_PRIM_CIRCLE {
                    Shape::Circle(a, b[0], w)
                } else {
                    let vertices: std::sync::Arc<[XY]> = slice(&pts, p.first, p.count)?.iter().map(|pt| xy(pt.x, pt.y)).collect();
                    Shape::Polygon(vertices, w)
                };
                out.extend(hatch(boundary).into_iter().map(|(shape, color)| (Item { id, layer, color, shape }, p.item)));
            }
            let mut edges = vec![];
            let mut emit = |shape: Shape| {
                let border = match &shape {
                    Shape::Polygon(v, _) => Some(Shape::Polygon(v.clone(), edge)),
                    Shape::Circle(c, r, _) => Some(Shape::Circle(*c, *r, edge)),
                    _ => None,
                };
                edges.extend(border.filter(|_| edge > 0.));
                let shapes = self.styled(&p, id, color, shape, body);
                out.extend(shapes.into_iter().map(|(shape, color)| (Item { id, layer, color, shape }, p.item)))
            };
            match p.kind {
                KB_PRIM_LINE => emit(Shape::Line(a, b, w)),
                KB_PRIM_CIRCLE => emit(Shape::Circle(a, b[0], stroke)),
                KB_PRIM_ARC => {
                    let shape = arc(a, b, xy(p.x2, p.y2), if edge > 0. { edge } else { w });
                    if p.flags & KB_FLAG_FILLED != 0 {
                        // Filled as far as the line between its ends, which has no line of its own.
                        if let Some((v, _)) = look::outline(&shape) {
                            emit(Shape::Polygon(v.into(), 0.));
                        }
                        edges.clear();
                        edges.extend((edge > 0.).then_some(shape));
                    } else {
                        emit(shape);
                    }
                }
                KB_PRIM_TEXT => {
                    let mut text = self.text_at(p.first, p.count)?.to_owned();
                    if text.contains("${") || text.contains("@{") {
                        text = self.spelled(&text, self.layer_name(layer), self.sheet_symbol(p.item).as_deref(), &vars);
                    }
                    let angle = mm(p.x2);
                    let (s, c) = angle.to_radians().sin_cos();
                    let shift = |left, right| {
                        if p.flags & left != 0 {
                            0.5
                        } else if p.flags & right != 0 {
                            -0.5
                        } else {
                            0.
                        }
                    };
                    let x = shift(KB_FLAG_LEFT, KB_FLAG_RIGHT) * text_width(&text) * b[1];
                    let y = shift(KB_FLAG_TOP, KB_FLAG_BOTTOM) * b[1];
                    emit(Shape::Text(
                        [a[0] + c * x + s * y, a[1] - s * x + c * y],
                        text,
                        b[1],
                        angle,
                    ));
                }
                KB_PRIM_POLYGON | KB_PRIM_POLYLINE | KB_PRIM_BEZIER => {
                    let v: Vec<_> = slice(&pts, p.first, p.count)?
                        .iter()
                        .map(|pt| xy(pt.x, pt.y))
                        .collect();
                    if p.kind == KB_PRIM_POLYGON {
                        emit(Shape::Polygon(v.into(), stroke))
                    } else if p.kind == KB_PRIM_BEZIER && v.len() == 4 {
                        let curve: Vec<XY> = (0..=32).map(|i| {
                            let t = f64::from(i) / 32.;
                            let u = 1. - t;
                            [0, 1].map(|k| {
                                u * u * u * v[0][k]
                                    + 3. * u * u * t * v[1][k]
                                    + 3. * u * t * t * v[2][k]
                                    + t * t * t * v[3][k]
                            })
                        }).collect();
                        let lines = |w| curve.windows(2).map(|c| Shape::Line(c[0], c[1], w)).collect::<Vec<_>>();
                        if p.flags & KB_FLAG_FILLED != 0 {
                            emit(Shape::Polygon(curve.clone().into(), 0.));
                            edges = if edge > 0. { lines(edge) } else { vec![] };
                        } else {
                            lines(w).into_iter().for_each(emit);
                        }
                    } else {
                        let t = self.items[p.item as usize];
                        if v.len() >= 3 && v.first() != v.last() && self.looks.areas.contains(&(t.uuid_hi, t.uuid_lo)) {
                            emit(Shape::Polygon(v.into(), stroke));
                            continue;
                        }
                        for pair in v.windows(2) {
                            emit(Shape::Line(pair[0], pair[1], w))
                        }
                    }
                }
                k => return Err(format!("Unsupported Blood primitive {k}")),
            }
            if !edges.is_empty() {
                let line = kicad_scene_Prim { flags: p.flags & !(KB_FLAG_FILLED | KB_FLAG_BACKGROUND), ..p };
                let color = *colors.get(&layer).unwrap_or(&0x9ca3afff);
                // Over the fills of the other parts of a symbol too.
                let out = &mut passes[if pass == 2 { 3 } else { pass }];
                for shape in edges {
                    let shapes = self.styled(&line, id, color, shape, body);
                    out.extend(shapes.into_iter().map(|(shape, color)| (Item { id, layer, color, shape }, p.item)));
                }
            }
        }
        // Planes and inner tracks lie as they do in the board, seen from the front.
        let depth: HashMap<i32, usize> = self.layers.iter().filter(|l| l.copper).map(|l| {
            let name = l.name.as_str();
            let inner = name.strip_prefix("In").and_then(|n| n.strip_suffix(".Cu")).and_then(|n| n.parse().ok());
            (l.id, match name {
                "F.Cu" => 0,
                "B.Cu" => usize::MAX,
                _ => inner.unwrap_or(usize::MAX - 1),
            })
        }).collect();
        let rank = |pass: usize, layer: i32| if pass < 3 { usize::MAX - depth.get(&layer).copied().unwrap_or(0) } else { 0 };
        if info.kind == KB_DOC_BOARD {
            for (n, pass) in passes[..3].iter_mut().enumerate() {
                pass.sort_by_key(|(i, _)| rank(n, i.layer));
            }
        }
        if infer {
            let dots = joints.dots(&self.items, &passes[1]);
            passes[5].extend(dots);
        }
        // Texts in fonts that were not looked up yet are drawn anew with the rest.
        if self.lay_out_wanted()? {
            return self.refresh();
        }
        if info.kind == KB_DOC_BOARD {
            let cuts = self.layers.iter().find(|l| l.name == "Edge.Cuts").map(|l| l.id);
            let edges: Vec<Shape> = passes.iter().flatten().filter(|(i, _)| Some(i.layer) == cuts).map(|(i, _)| i.shape.clone()).collect();
            let drills = if no_drills { vec![] } else { self.read_drills(&edges)? };
            if (carry.is_some() || steady.is_some()) && !self.drills.is_empty() {
                // The first chart or map: it goes by all that is on the board.
                return self.refresh();
            }
            passes[7].retain(|(_, i)| !self.redrawn(*i));
            // Notes are above the holes, or a mark could not be seen in a large one.
            passes[8].extend(drills);
        }
        profile.mark("scene_draw");
        if let Some(s) = steady {
            match s.patch(self, passes, &rank) {
                Ok(patched) => {
                    let mut scene = patched.scene;
                    self.owners = patched.owners;
                    self.spare = patched.spare;
                    if patched.classes {
                        let classes = self.classes();
                        scene.classes = self.owners.iter().map(|&i| classes[i as usize]).collect();
                    }
                    if patched.nets {
                        let nets = patched.keep.nets();
                        scene.nets = self.owners.iter().map(|&i| nets[i as usize]).collect();
                    }
                    scene.pieces = if same_pieces && !patched.classes { patched.pieces } else { self.drawn_pieces() };
                    self.keep = Some(patched.keep.at(info.revision, spelled));
                    (self.prims, self.points) = (prims, pts);
                    profile.mark("scene_patch");
                    return self.finish(scene);
                }
                Err((before, back)) => {
                    passes = back;
                    carry = self.carry(before, prims.len());
                    if carry.is_none() {
                        // Nothing is kept now, so this one is drawn as a whole.
                        return self.refresh();
                    }
                }
            }
        }
        let recycle::Merged { items: out, owners, boxes, ends } = match &carry {
            Some(c) => c.merge(passes, rank),
            None => recycle::Merged::whole(passes),
        };
        self.owners = owners;
        profile.mark("scene_merge");
        let classes = self.classes();
        let mut scene = Scene::boxed(out, boxes);
        scene.pictures = pictures.into();
        scene.pieces = self.drawn_pieces();
        if !classes.is_empty() {
            scene.classes = self.owners.iter().map(|&i| classes[i as usize]).collect();
        }
        if info.kind == KB_DOC_BOARD {
            let mut known: HashMap<(u32, u32), u64> = HashMap::new();
            let mut keys = Vec::with_capacity(self.items.len());
            for (i, t) in self.items.iter().enumerate() {
                if let Some(key) = carry.as_ref().and_then(|c| c.net(i)) {
                    keys.push(key);
                    continue;
                }
                keys.push(match known.get(&(t.net_off as u32, t.net_len as u32)) {
                    Some(&key) => key,
                    None => {
                        let key = if t.net_len == 0 { 0 } else { crate::canvas::net_key(self.text_at(t.net_off, t.net_len)?) };
                        known.insert((t.net_off as u32, t.net_len as u32), key);
                        key
                    }
                });
            }
            scene.nets = self.owners.iter().map(|&i| keys[i as usize]).collect();
            self.keep = (plain && self.drills.is_empty()).then(|| recycle::Keep::new(info.revision, ends, keys, spelled));
        }
        profile.mark("scene_bounds");
        self.finish(scene)
    }
    /// What a scene has apart from the shapes of the items.
    fn finish(&mut self, mut scene: Scene) -> R<()> {
        if self.kind == KB_DOC_BOARD {
            scene.tethers = self.drawn_tethers();
            scene.hidden.extend(
                self.layers
                    .iter()
                    .filter(|layer| {
                        layer.name.rsplit_once('.').is_some_and(|(_, name)| {
                            matches!(name, "Mask" | "Paste" | "CrtYd" | "Courtyard" | "Fab")
                        })
                    })
                    .map(|layer| layer.id),
            );
        }
        if matches!(self.kind, KB_DOC_BOARD | KB_DOC_SCHEMATIC) {
            self.worksheet(&mut scene);
        }
        self.scene = Some(scene);
        Ok(())
    }
    fn worksheet(&mut self, scene: &mut Scene) {
        use crate::editors::page_settings::parse_page_settings;
        let schematic = self.kind == KB_DOC_SCHEMATIC;
        let project = self.copy().0;
        if self.layout.as_ref().is_none_or(|layout| layout.project != project) {
            self.layout = Some(std::sync::Arc::new(self.load_layout(schematic)));
        }
        // Paper and title can change independently of every scene item. Read only
        // the two small sections. Older engines expose them only in the snapshot.
        if let Ok(paper) = self.section("paper") {
            let block = self.section("title_block").ok().map(|n| n.compact()).unwrap_or_default();
            let root = if schematic { "kicad_sch" } else { "kicad_pcb" };
            self.page = parse_page_settings(&format!("({root} {} {block})", paper.compact())).ok();
        } else if self.page.is_none() {
            self.page = self.render().ok().and_then(|raw| {
                parse_page_settings(std::str::from_utf8(&raw).ok()?).ok()
            });
        }
        if let (Some(layout), Some(page)) = (&self.layout, &self.page) {
            scene.draw_page(layout, page, schematic);
        }
    }

    pub(super) fn load_layout(&mut self, schematic: bool) -> crate::canvas::worksheet::Layout {
        let project = self.copy().0.to_owned();
        let pro_file = self.project_file();
        let pro_dir = pro_file.parent().unwrap_or(&self.folder);
        let config: Value = fs::read(&pro_file).ok()
            .and_then(|v| serde_json::from_slice(&v).ok()).unwrap_or_default();
        let key = if schematic { "schematic" } else { "pcbnew" };
        let name = config[key]["page_layout_descr_file"].as_str().unwrap_or_default();
        let source = if name.is_empty() {
            None
        } else if let Some(name) = name.strip_prefix("kicad-embed://") {
            self.render().ok().and_then(|bytes| {
                let text = std::str::from_utf8(&bytes).ok()?;
                let reply = dispatch("DecodeWorksheet", &serde_json::json!({"text":text, "name":name})).ok()?;
                Some(reply["worksheet"].as_str()?.to_string())
            })
        } else {
            let path = pro_dir.join(name.strip_prefix("${KIPRJMOD}/").unwrap_or(name));
            path.extension().is_some_and(|x| x=="kicad_wks").then(||fs::read_to_string(path).ok()).flatten()
        };
        let template = source.and_then(|src| sexpr::parse(&src).ok())
            .filter(|n| matches!(n.key(), "page_layout" | "kicad_wks"));
        let ext = if schematic { "kicad_sch" } else { "kicad_pcb" };
        crate::canvas::worksheet::Layout {
            project,
            file: format!("{}.{ext}", self.project),
            template: template.map(crate::canvas::worksheet::Template::new),
            path: "/".into(),
            page: "1".into(),
            count: "1".into(),
            variables: serde_json::from_value(config["text_variables"].clone()).unwrap_or_default(),
        }
    }

    fn hits(&self, [x, y]: XY, t: f64) -> R<Vec<u32>> {
        let (x, y, t) = (units(x)?, units(y)?, units(t)?);
        // Over the pours of a large board a hit test takes milliseconds, and one with too little room is made twice.
        let mut found = read(1024, |p, n, r| unsafe {
            api().kb_hit_test(self.h, x, y, t, std::ptr::null(), 0, p, n, r)
        })?;
        if self.kind == KB_DOC_BOARD {
            // A teardrop is made with the pours and has no name to edit it by; what it lies on does.
            found.retain(|&i| !self.items.get(i as usize).is_some_and(|t| t.kind == KB_ITEM_ZONE && t.uuid_hi | t.uuid_lo == 0));
        }
        if !self.dimensions.is_empty() {
            found.retain(|i| !self.dimensions.contains_key(i));
            let on = self.dimensions.iter().filter(|(_, d)| d.touches([mm(x), mm(y)], mm(t)));
            let mut on: Vec<u32> = on.map(|(&i, _)| i).collect();
            on.sort_unstable();
            // One in a footprint stands for the footprint, whose pads and what is on them come first.
            let (inside, free): (Vec<_>, Vec<_>) = on.into_iter().partition(|&i| self.items.get(i as usize).is_some_and(|t| t.parent != KB_NONE));
            found.splice(0..0, free);
            found.extend(inside);
        }
        // What lies on a picture is easier to miss than the picture.
        found.extend(self.drills_at([mm(x), mm(y)], mm(t)));
        found.extend(self.pictures_at([mm(x), mm(y)], mm(t)));
        Ok(found)
    }
}

/// Reads a document's present state on another thread. Rebuilding the scene of a large board takes
/// Blood 0.1 s, which the UI thread does not have.
pub struct Reader {
    doc: Doc,
    base: u64,
    changes: Vec<Change>,
    unsaved: bool,
}
impl Reader {
    /// Agents wait meanwhile; so does a click.
    pub fn read(mut self) -> R<Self> {
        library()?;
        let _turn = agents::background();
        self.doc.refresh()?;
        self.changes = self.doc.since(self.base)?;
        self.unsaved = self.doc.unsaved()?;
        // The sheet is drawn all the same, in the colours known so far.
        if let Err(e) = self.doc.show_classes() {
            log::warn!("Net class colours: {e}");
        }
        Ok(self)
    }
}

fn arc(a: XY, b: XY, c: XY, w: f64) -> Shape {
    let [x, y] = [b[0] - a[0], b[1] - a[1]];
    let [u, v] = [c[0] - a[0], c[1] - a[1]];
    let det = 2. * (x * v - u * y);
    if det.abs() < 1e-14 {
        return Shape::Line(a, c, w);
    }
    let (p, q) = (x * x + y * y, u * u + v * v);
    let center = [a[0] + (p * v - q * y) / det, a[1] + (x * q - u * p) / det];
    let angle = |pt: XY| (center[1] - pt[1]).atan2(pt[0] - center[0]).to_degrees();
    let start = angle(a);
    let mut sweep = (angle(c) - start).rem_euclid(360.);
    if (angle(b) - start).rem_euclid(360.) > sweep {
        sweep -= 360.
    }
    Shape::Arc(
        center,
        (a[0] - center[0]).hypot(a[1] - center[1]),
        start,
        sweep,
        w,
    )
}

use crate::editors::sexpr;
use crate::editors::via_stacks::Stack;

fn kind_name(t: Raw) -> &'static str {
    match t.kind {
        KB_ITEM_FOOTPRINT => "footprint",
        KB_ITEM_PAD => "pad",
        KB_ITEM_TRACK => "track",
        KB_ITEM_VIA => "via",
        KB_ITEM_ZONE => "zone",
        KB_ITEM_GROUP => "group",
        KB_ITEM_SYMBOL => "symbol",
        KB_ITEM_WIRE => "wire",
        KB_ITEM_BUS => "bus",
        KB_ITEM_JUNCTION => "junction",
        KB_ITEM_LABEL => "label",
        KB_ITEM_FIELD | KB_ITEM_TEXT => "text",
        KB_ITEM_PIN => "pin",
        KB_ITEM_SHEET_PIN => "sheet_pin",
        KB_ITEM_SHEET => "sheet",
        KB_ITEM_NO_CONNECT => "no_connect",
        KB_ITEM_DIMENSION => "dimension",
        KB_ITEM_IMAGE => "picture",
        _ => "graphic",
    }
}
impl Doc {
    fn is_reference(&self, item: u32) -> R<bool> {
        let t = self.items.get(item as usize).ok_or("Invalid Blood primitive owner")?;
        Ok(t.kind == KB_ITEM_FIELD && self.text_at(t.name_off, t.name_len)? == "Reference")
    }
    /// The symbols whose reference in the copy shown differs from the property: that, and theirs.
    fn named(&self) -> R<HashMap<u64, (String, String)>> {
        let mut out = HashMap::new();
        if self.kind != KB_DOC_SCHEMATIC || self.here.is_none() {
            return Ok(out);
        }
        for (&id, &i) in &self.index {
            let t = self.items[i];
            if t.kind != KB_ITEM_SYMBOL || (t.uuid_hi, t.uuid_lo) == (0, 0) {
                continue;
            }
            let node = self.expression(t)?;
            let Some(old) = node.all("property").find(|p| p.arg(0) == "Reference").map(|p| p.arg(1)) else { continue };
            if let Some(new) = self.reference(&node).filter(|new| *new != old) {
                out.insert(id, (old, new));
            }
        }
        Ok(out)
    }
    /// A schematic symbol's reference in the copy of the sheet shown.
    fn reference(&self, node: &sexpr::Sexpr) -> Option<String> {
        if self.kind != KB_DOC_SCHEMATIC {
            return None;
        }
        let (project, here) = self.copy();
        instances::reference(node, project, here)
    }
    fn copy(&self) -> (&str, Option<&str>) {
        self.here.as_ref().map_or((&self.project, None), |(project, path)| (project, Some(path)))
    }
    fn source(&self, t: Raw) -> R<String> {
        let raw = read(256, |p, n, r| unsafe {
            api().kb_item_sexpr(self.h, 0, t.uuid_hi, t.uuid_lo, p, n, r)
        })?;
        decode_snapshot(raw)
    }
    fn expression(&self, t: Raw) -> R<sexpr::Sexpr> {
        sexpr::parse(&self.source(t)?).map_err(|e| format!("Item parse: {e:?}"))
    }
    pub(super) fn stage(&self, tx: u64, t: Raw, edit: &Edit) -> R<()> {
        let (h, hi, lo) = (self.h, t.uuid_hi, t.uuid_lo);
        let a = api();
        if let Edit::Rotate { center, degrees, .. } = edit
            && self.kind == KB_DOC_SCHEMATIC && matches!(t.kind, KB_ITEM_LABEL | KB_ITEM_SHEET | KB_ITEM_TEXT) && degrees % 90. == 0.
        {
            let mut n = self.expression(t)?;
            if autoplace::labels::turn(&mut n, *center, (degrees / 90.) as i64, &self.ratios()) {
                let text = sections::as_filed(&n);
                return status("turn", unsafe { a.kb_tx_put(h, tx, hi, lo, text.as_ptr(), text.len()) });
            }
        }
        if let Edit::Rotate { center, degrees, .. } = edit && t.kind == KB_ITEM_IMAGE {
            let mut n = self.expression(t)?;
            pictures::turn(&mut n, *center, *degrees)?;
            let text = if self.kind == KB_DOC_SCHEMATIC { sections::as_filed(&n) } else { n.compact() };
            return status("turn", unsafe { a.kb_tx_put(h, tx, hi, lo, text.as_ptr(), text.len()) });
        }
        if t.kind == KB_ITEM_GRAPHIC && t.prim_count == 0 && matches!(edit, Edit::Move { .. } | Edit::Rotate { .. }) {
            let mut n = self.expression(t)?;
            if drills::is_map(&n) {
                // Turning a map does nothing, as its marks are at the holes.
                if let Edit::Move { delta, .. } = edit {
                    drills::shift(&mut n, *delta);
                }
                let text = n.compact();
                return status("move", unsafe { a.kb_tx_put(h, tx, hi, lo, text.as_ptr(), text.len()) });
            }
        }
        let code = match edit {
            Edit::Move { delta: [x, y], .. } => unsafe {
                a.kb_tx_move(h, tx, hi, lo, units(*x)?, units(*y)?)
            },
            Edit::Rotate {
                center: [x, y],
                degrees,
                ..
            } => unsafe { a.kb_tx_rotate(h, tx, hi, lo, units(*degrees)?, units(*x)?, units(*y)?) },
            Edit::Delete { .. } => unsafe { a.kb_tx_delete(h, tx, hi, lo) },
            _ => return Err("Unsupported edit".into()),
        };
        status("stage", code)
    }
}

/// What the undo history calls an edit.
fn op_label(edit: &Edit) -> &'static str {
    use crate::editors::tools::{Corner, Form, Mend, Together};
    match edit {
        Edit::DragTrack { .. } => "Drag",
        Edit::Flip { .. } => "Flip",
        Edit::Duplicate { .. } => "Duplicate",
        Edit::Drag { .. } | Edit::DragTurned { .. } => "Drag",
        Edit::Zone { .. } => "Add zone",
        Edit::Graphic { .. } => "Draw",
        Edit::Redraw { .. } => "Change shape",
        Edit::Dimension { .. } => "Add dimension",
        Edit::Unfill { .. } => "Unfill zones",
        Edit::BreakTrack { .. } => "Break track",
        Edit::Autoplace { .. } => "Autoplace fields",
        Edit::ChangeText { .. } => "Change to",
        Edit::SwapPlaces { .. } => "Swap",
        Edit::SwapLabels { .. } => "Swap labels",
        Edit::Unfold { .. } => "Unfold from bus",
        Edit::PutOn { what, .. } => match what {
            crate::editors::tools::PutOn::Wires { .. } => "Wire pins",
            crate::editors::tools::PutOn::NoConnects => "No connect pins",
            crate::editors::tools::PutOn::Labels(_) => "Label pins",
        },
        Edit::Sheet { .. } => "Draw sheet",
        Edit::SheetPin { .. } => "Add sheet pin",
        Edit::SheetPins { .. } => "Add sheet pins",
        Edit::DropPins { .. } => "Clean up sheet pins",
        Edit::BreakWires { slice, .. } => if *slice { "Slice wire" } else { "Break wire" },
        Edit::CutCorners { how, .. } => match how {
            Corner::Fillet { .. } => "Fillet",
            Corner::Chamfer { .. } => "Chamfer",
            Corner::Dogbone { .. } => "Dogbone corners",
            Corner::Extend => "Extend lines to meet",
        },
        Edit::PutTogether { how, .. } => match how {
            Together::Merge => "Merge outlines",
            Together::Subtract => "Subtract outlines",
            Together::Intersect => "Intersect outlines",
        },
        Edit::Convert { to, .. } => match to {
            Form::Polygon { .. } => "Convert to polygon",
            Form::Zone { spec } if spec.keepout.is_some() => "Convert to rule area",
            Form::Zone { .. } => "Convert to zone",
            Form::Lines => "Convert to lines",
            Form::Tracks => "Convert to tracks",
            Form::Arc => "Create arc",
        },
        Edit::Mend { how, .. } => match how {
            Mend::Simplify { .. } => "Simplify outlines",
            Mend::Heal { .. } => "Heal shapes",
        },
        Edit::Outset { .. } => "Outset",
        Edit::Stack { was: None, .. } => "Place microvia stack",
        Edit::Stack { .. } => "Edit microvia stack",
        Edit::StackFrom { .. } => "Create microvia stack",
        Edit::MergeZones { .. } => "Merge zones",
        Edit::CutZone { .. } => "Add zone cutout",
        Edit::CopyZone { points, .. } => if points.is_some() { "Add zone" } else { "Duplicate zone" },
        Edit::CleanUp { .. } => "Clean up tracks and vias",
        Edit::TidyDrawings { .. } => "Clean up graphics",
        Edit::Teardrops { .. } => "Edit teardrops",
        Edit::Pad { .. } => "Edit pad",
        Edit::Text { .. } => "Add text",
        Edit::Plate { what, .. } => match what {
            crate::editors::tools::Plate::TextBox => "Draw text box",
            crate::editors::tools::Plate::Table => "Draw table",
            crate::editors::tools::Plate::Barcode => "Add barcode",
            crate::editors::tools::Plate::Point => "Add point",
        },
        Edit::SetProperties { changes } => match changes.first().map(|c| (&*c.1, &*c.2)) {
            Some(("Locked", "yes")) => "Lock",
            Some(("Locked", _)) => "Unlock",
            Some(("Width", _)) => "Track width",
            Some(("Size", _)) => "Via size",
            _ => "Edit properties",
        },
        _ => "Edit properties",
    }
}

fn json_result(call: impl FnMut(*mut u8, usize, *mut u64) -> i32) -> R<Value> {
    let bytes = read(4096, call)?;
    serde_json::from_slice(&bytes).map_err(|e| format!("Invalid Blood event data: {e}"))
}

fn uuid_text(hi: u64, lo: u64) -> String {
    let d = format!("{hi:016x}{lo:016x}");
    format!("{}-{}-{}-{}-{}", &d[..8], &d[8..12], &d[12..16], &d[16..20], &d[20..])
}
fn uuid_words(address: &str) -> Option<(u64, u64)> {
    let bytes = address.as_bytes();
    if bytes.len() != 36
        || !bytes.iter().enumerate().all(|(i, &b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
    {
        return None;
    }
    let n = u128::from_str_radix(&address.replace('-', ""), 16).ok()?;
    Some(((n >> 64) as u64, n as u64))
}

impl Doc {
    fn history_result(&mut self, op: &str, actor: &str, code: i32) -> R<()> {
        if code == KB_E_DEPENDENCY {
            let conflict = self.conflict(actor).unwrap_or(Value::Null);
            if conflict["status"] == "DEPENDENCY"
                && let Some(who) = conflict["actor"].as_str().filter(|id| !id.is_empty())
            {
                return Err(format!("Cannot {op} until {who} undoes a dependent edit"));
            }
            return Err(format!("Cannot {op} while another edit depends on this item"));
        }
        status(op, code)?;
        self.refresh()
    }
}

impl Session for Doc {
    fn route_start(&mut self, path: &Path, at: XY, grid: Option<XY>, layer: &str, reach: f64) -> R<Start> {
        self.route_start(path, at, grid, layer, reach)
    }
    fn hold_track(&mut self, ids: &[u64], at: XY, free: bool, alone: bool) -> R<Option<track_drag::Held>> {
        self.hold_track(ids, at, free, alone)
    }
    fn hold_block(&mut self, ids: &[u64], at: XY) -> R<Option<track_drag::Held>> {
        self.hold_block(ids, at)
    }
    fn drag_lead(&mut self, held: &track_drag::Held, to: XY, way: Way) -> R<track_drag::Dragged> {
        self.drag_lead(held, to, way)
    }
    fn route_lead(
        &mut self, net: &str, layer: &str, sizes: routing::Sizes, from: XY, to: XY, raw: XY, straight: bool, way: Way, reach: f64,
    ) -> R<Lead> {
        self.route_lead(net, layer, sizes, from, to, raw, straight, way, reach)
    }
    fn tune_lead(&mut self, path: &Path, at: XY, layer: &str, reach: f64, spec: &TuneSpec) -> R<Option<Tuned>> {
        self.tune_lead(path, at, layer, reach, spec)
    }
    fn pair_start(&mut self, path: &Path, at: XY, layer: &str, reach: f64) -> R<PairStart> {
        self.pair_start(path, at, layer, reach)
    }
    fn pair_lead(
        &mut self, nets: &Two<String>, leg: &PairLeg, sizes: PairSizes, to: XY, raw: XY, straight: bool, way: Way, reach: f64, vias: Option<&crate::editors::tools::Span>,
    ) -> R<PairLead> {
        self.pair_lead(nets, leg, sizes, to, raw, straight, way, reach, vias)
    }
    fn check_layer_change(&mut self, from: &str, next: &str, pair: Option<&[String; 2]>, span: Option<&crate::editors::tools::Span>, at: XY, anchor: Option<RouteTarget>) -> R<String> {
        self.check_layer_change(from, next, pair, span, at, anchor)
    }
    fn via_fits(&mut self, net: &str, at: XY, sizes: routing::Sizes) -> R<bool> {
        self.via_fits(net, at, sizes)
    }
    fn span_fits(&mut self, net: &str, at: XY, span: &crate::editors::tools::Span) -> R<bool> {
        self.span_fits(net, at, span)
    }
    fn start_fill(&mut self) -> R<Fill> {
        Doc::start_fill(self)
    }
    fn install_fill(&mut self, actor: &str, filled: &Filled) -> R<Vec<u64>> {
        Doc::install_fill(self, actor, filled)
    }
    fn ghost(&mut self, edits: &[Edit]) -> R<Vec<Item>> {
        Doc::ghost(self, edits)
    }
    fn unit_of(&self, id: u64) -> R<units::Unit> {
        Doc::unit_of(self, id)
    }
    fn class_net(&mut self, id: u64) -> R<Option<String>> {
        Doc::class_net(self, id)
    }
    fn all_nets(&mut self) -> R<Vec<String>> {
        Doc::all_nets(self)
    }
    fn swappable(&mut self) -> R<std::sync::Arc<Vec<pin_swaps::Swappable>>> {
        let now = (self.revision(), self.here.clone());
        if let Some((_, pins)) = self.known_pins.as_ref().filter(|k| k.0 == now) {
            return Ok(pins.clone());
        }
        let pins = std::sync::Arc::new(Doc::swappable(self)?);
        self.known_pins = Some((now, pins.clone()));
        Ok(pins)
    }
    fn sheet_pin_spots(&mut self) -> R<Vec<(u64, on_pins::PinSpot)>> {
        Doc::sheet_pin_spots(self)
    }
    fn in_place_of_pins(&self, ids: &[u64]) -> R<Vec<u64>> {
        Doc::in_place_of_pins(self, ids)
    }
    fn pin_name(&self, id: u64) -> R<String> {
        let t = self.raw(id)?;
        Ok(self.text_at(t.name_off, t.name_len)?.to_owned())
    }
    fn owner(&self, id: u64) -> R<u64> {
        Doc::owner(self, id)
    }
    fn free_ends(&mut self) -> R<Vec<loose_ends::LooseEnd>> {
        Doc::free_ends(self)
    }
    fn unit_labels(&mut self, ids: &[u64]) -> R<Vec<Vec<u64>>> {
        Doc::unit_labels(self, ids)
    }
    fn bus_nets(&mut self, id: u64, near: XY) -> R<(XY, Vec<String>)> {
        Doc::bus_nets(self, id, near)
    }
    fn sheet_choices(&self, id: u64, key: &str, now: &str) -> Vec<String> {
        Doc::choices(self, id, key, now)
    }
    fn uuid(&self, id: u64) -> R<String> {
        let t = self.raw(id)?;
        if (t.uuid_hi, t.uuid_lo) == (0, 0) {
            return Err(format!("Item {id} has no UUID"));
        }
        Ok(uuid_text(t.uuid_hi, t.uuid_lo))
    }
    fn show_copy(&mut self, project: &str, path: &str) -> R<bool> {
        if self.kind != KB_DOC_SCHEMATIC || self.copy() == (project, Some(path)) {
            return Ok(false);
        }
        let before = self.here.replace((project.to_owned(), path.to_owned()));
        if let Err(e) = self.refresh() {
            self.here = before;
            return Err(e);
        }
        Ok(true)
    }
    fn shown_project_dir(&self) -> Option<&Path> {
        self.place.project_file.as_deref().and_then(Path::parent)
    }
    fn shown_copy(&self) -> Option<(String, String)> {
        self.here.clone()
    }
    fn item_nets(&mut self) -> R<Vec<(String, String)>> {
        self.sheet_item_nets()
    }
    fn remote_keys(&self) -> BTreeSet<String> {
        self.remote_keys.borrow().clone()
    }
    fn show_remote(&mut self, fields: HashMap<String, String>) -> R<bool> {
        if *self.remote == fields {
            return Ok(false);
        }
        self.remote = std::sync::Arc::new(fields);
        self.refresh().map(|()| true)
    }
    fn show_place(&mut self, place: text_vars::Place) -> R<bool> {
        if self.kind != KB_DOC_SCHEMATIC || self.place == place {
            return Ok(false);
        }
        let project_changed = self.place.project_file != place.project_file;
        self.place = place;
        if project_changed {
            self.layout = None;
        }
        if !project_changed && !self.placed.get() {
            return Ok(false);
        }
        self.refresh().map(|()| true)
    }
    fn sheets_mark(&self) -> u64 {
        self.looks.sheets
    }
    fn symbol_and_wire_counts(&self) -> (usize, usize) {
        let (mut symbols, mut wires) = (0, 0);
        for t in &self.items {
            if t.parent == KB_NONE {
                if t.kind == KB_ITEM_SYMBOL {
                    symbols += 1;
                } else if t.kind == KB_ITEM_WIRE {
                    wires += 1;
                }
            }
        }
        (symbols, wires)
    }
    fn reread_project(&mut self) -> R<()> {
        self.layout = None;
        self.refresh()
    }
    fn show_classes(&mut self) -> R<bool> {
        Doc::show_classes(self)
    }
    fn classes_stale(&self) -> bool {
        Doc::classes_stale(self)
    }
    fn take_redrawn(&mut self) -> bool {
        std::mem::take(&mut self.looks.redrawn)
    }
    fn review(&mut self, focus: &ReviewFocus) -> R<Review> {
        Doc::review(self, focus)
    }
    fn child(&mut self, address: &str) -> R<Child> {
        self.find_child(address)
    }
    fn find(&mut self, address: &str) -> R<u64> {
        let address = address.trim();
        if address.is_empty() {
            return Err("Expected a UUID or reference".into());
        }
        if let Some(pair) = uuid_words(address) {
            if let Some(&id) = self.stable.get(&pair).filter(|id| self.index.contains_key(id)) {
                return Ok(id);
            }
            if let Some(id) = self.piece_named(pair) {
                return Ok(id);
            }
            // Tuning patterns are not drawn, but can be cut with their tracks.
            let own = Raw { uuid_hi: pair.0, uuid_lo: pair.1, ..Raw::default() };
            if self.kind == KB_DOC_BOARD && self.expression(own).is_ok_and(|n| n.key() == "generated") {
                return Ok(self.known(pair));
            }
            return Err(format!("Unknown item UUID {address}"));
        }
        // Fields may be hidden. Read the actual property, never infer an
        // address from a component's value or the visible text primitives.
        if self.refs.is_none() {
            let mut refs = HashMap::new();
            for (&id, &i) in &self.index {
                let t = self.items[i];
                if !matches!(t.kind, KB_ITEM_FOOTPRINT | KB_ITEM_SYMBOL)
                    || (t.uuid_hi, t.uuid_lo) == (0, 0)
                {
                    continue;
                }
                let node = self.expression(t)?;
                let Some(field) = node
                    .all("property")
                    .find(|p| p.arg(0) == "Reference")
                    .or_else(|| node.all("fp_text").find(|p| p.arg(0) == "reference"))
                else {
                    continue;
                };
                let name = self.reference(&node).unwrap_or_else(|| field.arg(1));
                refs.entry(name.to_ascii_uppercase())
                    .and_modify(|slot| *slot = None)
                    .or_insert(Some(id));
            }
            self.refs = Some(refs);
        }
        match self
            .refs
            .as_ref()
            .unwrap()
            .get(&address.to_ascii_uppercase())
        {
            Some(Some(id)) => Ok(*id),
            Some(None) => Err(format!(
                "Ambiguous reference {address}, specify an item UUID"
            )),
            None => Err(format!("Unknown reference {address}")),
        }
    }

    fn claim(&mut self, actor: Actor<'_>, ids: &[u64], areas: &[[f64; 4]], ttl_ms: u64) -> R<u64> {
        let mut items = Vec::with_capacity(ids.len());
        for &id in ids {
            let t = self.get(id)?;
            if (t.uuid_hi, t.uuid_lo) == (0, 0) {
                return Err("Cannot claim an item without a UUID".into());
            }
            items.push(kicad_ffi_Uuid {
                hi: t.uuid_hi,
                lo: t.uuid_lo,
            });
        }
        let mut boxes = Vec::with_capacity(areas.len());
        for &[x0, y0, x1, y1] in areas {
            boxes.push(kicad_ffi_Region {
                x0: units(x0)?,
                y0: units(y0)?,
                x1: units(x1)?,
                y1: units(y1)?,
                layers: u64::MAX,
            });
        }
        let mut token = 0;
        let name = actor.blood_id();
        status("claim", unsafe {
            api().kb_claim(
                self.h,
                name.as_ptr(),
                name.len(),
                u32::from(actor == Actor::Person),
                items.as_ptr(),
                items.len(),
                boxes.as_ptr(),
                boxes.len(),
                ttl_ms,
                &mut token,
            )
        })?;
        Ok(token)
    }
    fn heartbeat(&mut self, actor: &str, token: u64, ttl_ms: u64) -> R<()> {
        status("renew claim", unsafe {
            api().kb_claim_heartbeat(self.h, actor.as_ptr(), actor.len(), token, ttl_ms)
        })
    }
    fn release(&mut self, actor: &str, token: u64) -> R<()> {
        status("release claim", unsafe {
            api().kb_claim_release(self.h, actor.as_ptr(), actor.len(), token)
        })
    }
    fn changes(&mut self, since: u64, limit: u32) -> R<Value> {
        json_result(|p, n, r| unsafe { api().kb_changes(self.h, since, limit, p, n, r) })
    }
    fn conflict(&mut self, actor: &str) -> R<Value> {
        json_result(|p, n, r| unsafe {
            api().kb_conflict(self.h, actor.as_ptr(), actor.len(), p, n, r)
        })
    }
    fn notices(&mut self, actor: &str, clear: bool) -> R<Value> {
        json_result(|p, n, r| unsafe {
            api().kb_notices(
                self.h,
                actor.as_ptr(),
                actor.len(),
                u32::from(clear),
                p,
                n,
                r,
            )
        })
    }
    fn hold(&mut self, id: u64, on: bool) -> R<()> {
        let t = self.get(id)?;
        status("hold", unsafe {
            api().kb_hold(self.h, t.uuid_hi, t.uuid_lo, u32::from(on))
        })
    }

    fn handle(&self) -> u64 {
        self.h
    }
    fn refresh(&mut self) -> R<()> {
        Doc::refresh(self)
    }
    fn current(&mut self) -> R<u64> {
        // Unlike `kb_doc_info`, this does not rebuild the scene.
        self.changes(self.rev, 1)?["revision"].as_u64().ok_or_else(|| "Missing revision".into())
    }
    fn unsaved(&self) -> R<bool> {
        let mut info = kicad_ffi_Info::default();
        status("info", unsafe { api().kb_doc_info(self.h, &mut info) })?;
        Ok(info.dirty != 0)
    }
    fn since(&mut self, revision: u64) -> R<Vec<Change>> {
        let log = self.changes(revision, 4096)?;
        let mut changes = Vec::new();
        for c in log["changes"].as_array().into_iter().flatten() {
            let ids = ["created", "modified", "deleted"]
                .iter()
                .flat_map(|k| c[*k].as_array().into_iter().flatten())
                .filter_map(|u| self.stable.get(&uuid_words(u.as_str()?)?).copied())
                .collect();
            let side = |k: &str| c["bounds"][0][k].as_i64().map(mm);
            changes.push(Change {
                revision: c["revision"].as_u64().unwrap_or_default(),
                actor: c["actor"].as_str().unwrap_or_default().into(),
                label: c["label"].as_str().unwrap_or_default().into(),
                undo: c["undo"] == true,
                replay_of: c["replay_of"].as_u64().unwrap_or(0),
                redo: c["redo"] == true,
                redo_cleared: c["redo_cleared"] == true,
                ids,
                area: (|| Some([side("x0")?, side("y0")?, side("x1")?, side("y1")?]))(),
            });
        }
        Ok(changes)
    }
    fn origin(&self) -> std::sync::Weak<dyn Origin> {
        let origin: Option<std::sync::Arc<dyn Origin>> = self.open.as_ref().map(|o| o.open.clone() as _);
        origin.as_ref().map_or(std::sync::Weak::<Open>::new(), std::sync::Arc::downgrade)
    }
    fn views(&self) -> usize {
        self.open.as_ref().map_or(0, |o| o.open.views.load(std::sync::atomic::Ordering::SeqCst))
    }
    fn give_up(&mut self) {
        if let Some(open) = &mut self.open {
            open.give_up();
        }
    }
    fn reader(&self) -> Reader {
        let mut doc = Doc::default();
        doc.h = self.h;
        doc.rev = self.rev;
        doc.stable = self.stable.clone();
        doc.pieces = self.pieces.clone();
        doc.project = self.project.clone();
        doc.folder = self.folder.clone();
        doc.page = self.page.clone();
        doc.layout = self.layout.clone();
        doc.here = self.here.clone();
        doc.place = self.place.clone();
        doc.remote = self.remote.clone();
        doc.fonts = self.fonts.clone();
        doc.looks = self.looks.clone();
        doc.pictures = self.pictures.clone();
        doc.drills = self.drills.clone();
        Reader { base: self.rev, unsaved: false, changes: vec![], doc }
    }
    fn install(&mut self, reader: Reader) -> Option<(Vec<Change>, bool)> {
        let Reader { base, unsaved, changes, mut doc } = reader;
        // Item numbers are handed out here too, so a read is only good if nothing was read since.
        if doc.h != self.h || base != self.rev || doc.here != self.here || doc.place != self.place || doc.remote != self.remote {
            return None;
        }
        self.placed.set(doc.placed.get());
        self.remote_keys = std::mem::take(&mut doc.remote_keys);
        self.locked.clear();
        self.refs = None;
        self.rev = doc.rev;
        self.redo_count = doc.redo_count;
        self.kind = doc.kind;
        self.groups = std::mem::take(&mut doc.groups);
        self.items = std::mem::take(&mut doc.items);
        self.ids = std::mem::take(&mut doc.ids);
        self.index = std::mem::take(&mut doc.index);
        self.stable = std::mem::take(&mut doc.stable);
        self.pieces = std::mem::take(&mut doc.pieces);
        self.strings = std::mem::take(&mut doc.strings);
        self.layers = std::mem::take(&mut doc.layers);
        self.scene = doc.scene.take();
        self.keep = doc.keep.take();
        self.owners = std::mem::take(&mut doc.owners);
        self.dimensions = std::mem::take(&mut doc.dimensions);
        self.pictures = std::mem::take(&mut doc.pictures);
        self.drills = std::mem::take(&mut doc.drills);
        self.fonts = std::mem::take(&mut doc.fonts);
        self.looks = std::mem::take(&mut doc.looks);
        self.sheet_nets = std::mem::take(&mut doc.sheet_nets);
        Some((changes, unsaved))
    }
    fn take_over(&mut self) -> R<String> {
        let c = self.conflict("")?;
        let item = c["item"].as_str().and_then(uuid_words);
        let items: Vec<_> = item.map(|(hi, lo)| kicad_ffi_Uuid { hi, lo }).into_iter().collect();
        let side = |r: &Value, k: &str| r[k].as_i64();
        let areas: Vec<_> = c["area"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| {
                Some(kicad_ffi_Region {
                    x0: side(r, "x0")?,
                    y0: side(r, "y0")?,
                    x1: side(r, "x1")?,
                    y1: side(r, "y1")?,
                    layers: r["layers"].as_u64()?,
                })
            })
            .collect();
        let mut token = 0;
        status("take over", unsafe {
            api().kb_claim(self.h, "".as_ptr(), 0, 1, items.as_ptr(), items.len(), areas.as_ptr(), areas.len(), 1000, &mut token)
        })?;
        self.release("", token)?;
        agents::forget(self.h, &[c["token"].as_u64().unwrap_or_default()]);
        Ok(c["actor"].as_str().unwrap_or_default().into())
    }

    fn mark_saved(&mut self) -> R<()> {
        status("mark saved", unsafe { api().kb_doc_mark_saved(self.h) })
    }
    fn zone_read(&mut self, op: &str, input: &Value) -> R<String> {
        let bytes = serde_json::to_vec(input).map_err(|e| e.to_string())?;
        let reply = read(65536, |p, n, r| unsafe {
            api().kb_doc_engine_dispatch(
                self.h,
                op.as_ptr(),
                op.len(),
                bytes.as_ptr(),
                bytes.len(),
                p,
                n,
                r,
            )
        })?;
        decode_snapshot(reply)
    }
    fn commit_zones(&mut self, actor: &str, base_seq: u64, replacements: &[Value]) -> R<()> {
        if self.rev != base_seq {
            return Err("Stale zone preview".into());
        }
        let label = "Update zone fills";
        let mut tx = 0;
        status("begin zone transaction", unsafe {
            api().kb_tx_begin(
                self.h,
                actor.as_ptr(),
                actor.len(),
                label.as_ptr(),
                label.len(),
                &mut tx,
            )
        })?;
        let request = serde_json::json!({"tx":tx,"base_seq":base_seq,"replacements":replacements});
        match self.zone_read("zone.commit", &request) {
            Ok(reply) => {
                // Success consumes the transaction even if the response is malformed.
                self.refresh()?;
                let value: Value = serde_json::from_str(&reply).map_err(|e| e.to_string())?;
                if value["ok"] != true {
                    return Err("Unexpected zone commit response".into());
                }
                Ok(())
            }
            Err(e) => {
                status("zone rollback", unsafe { api().kb_tx_rollback(self.h, tx) })?;
                Err(e)
            }
        }
    }
    fn plan_update(&mut self, parts: &sexpr::Sexpr, sheets: update_pcb::Sheets, options: UpdateOptions) -> R<BoardUpdate> {
        self.plan_board_update(parts, sheets, options)
    }
    fn footprint_shelf(&mut self, ids: &[u64], to: Option<&str>) -> R<Shelf> {
        self.shelf(ids, to)
    }
    fn commit_update(&mut self, actor: &str, update: BoardUpdate) -> R<Vec<u64>> {
        if update.revision != self.rev {
            return Err("The board changed since this list was made. Look at the new one".into());
        }
        self.commit_batch(actor, "Update PCB from schematic", update.batch)
    }
    fn section(&self, name: &str) -> R<crate::editors::sexpr::Sexpr> {
        Doc::section(self, name)
    }
    fn put_sections(&mut self, actor: &str, label: &str, sections: &[crate::editors::sexpr::Sexpr]) -> R<()> {
        Doc::put_sections(self, actor, label, sections)
    }
    fn write_charts(&mut self, actor: &str) -> R<()> {
        Doc::write_charts(self, actor)
    }
    fn new_drawing(&self, kind: &str, layer: &str) -> R<(String, String)> {
        Doc::new_drawing(self, kind, layer)
    }
    fn put_items(&mut self, actor: &str, label: &str, items: Vec<crate::editors::sexpr::Sexpr>, spare: &[String]) -> R<()> {
        // A symbol's definition goes by its name, and before what is drawn from it.
        let (defs, items): (Vec<_>, Vec<_>) = items.into_iter().partition(|n| n.key() == "symbol" && n.get("lib_id").is_none());
        if defs.is_empty() && spare.is_empty() {
            return self.commit_batch(actor, label, Batch { put: items, ..Default::default() }).map(|_| ());
        }
        let key = |name: &str| {
            let (mut hi, mut lo) = (0, 0);
            status("symbol definition ID", unsafe { api().kb_definition_id(name.as_ptr(), name.len(), &mut hi, &mut lo) }).map(|_| (hi, lo))
        };
        let mut keys = defs.iter().map(|d| key(&d.arg(0))).collect::<R<Vec<_>>>()?;
        let gone = spare.iter().map(|n| key(n).map(|(uuid_hi, uuid_lo)| Raw { uuid_hi, uuid_lo, ..Default::default() })).collect::<R<_>>()?;
        for n in &items {
            keys.push(uuid_words(&n.get("uuid").ok_or("The item has no UUID")?.arg(0)).ok_or("Invalid item UUID")?);
        }
        let batch = Batch { made: (defs.len()..defs.len() + items.len()).collect(), put: defs.into_iter().chain(items).collect(), gone, ..Default::default() };
        let filed = |n: &crate::editors::sexpr::Sexpr| if n.key() == "symbol" { change_symbol::filed(n) } else { sections::as_filed(n) };
        self.commit_keyed(actor, label, batch, keys, filed).map(|_| ())
    }
    fn has_redo(&self) -> bool {
        self.redo_count != 0
    }
    fn revision(&self) -> u64 {
        self.rev
    }
    fn drawings(&mut self) -> R<tidy_drawings::Drawings> {
        Doc::drawings(self)
    }
    fn counting(&mut self, path: &Path) -> R<statistics::Counting> {
        Doc::counting(self, path)
    }
    fn all_copper_pieces(&mut self) -> R<cleanup::Copper> {
        Doc::copper_pieces(self)
    }
    fn looks(&mut self, id: u64) -> R<(Vec<pads::Look>, bool)> {
        Doc::looks(self, id)
    }
    fn pad_at(&mut self, at: XY, t: f64, layer: &str) -> R<Option<(u64, usize)>> {
        Doc::pad_at(self, at, t, layer)
    }
    fn drop_sites(&mut self) -> R<Vec<teardrops::Site>> {
        Doc::drop_sites(self)
    }
    fn lines(&mut self) -> R<Vec<bulk::Line>> {
        Doc::lines(self)
    }
    fn spots(&mut self, ids: &[u64], parts: bool) -> R<Vec<arrange::Spot>> {
        Doc::spots(self, ids, parts)
    }
    fn mending(&mut self, ids: &[u64], how: crate::editors::tools::Mend) -> R<usize> {
        Ok(self.mend(ids, how)?.1)
    }
    fn pad_place(&self, id: u64) -> R<(u64, usize)> {
        Doc::pad_place(self, id)
    }
    fn whole_stacks(&mut self, ids: &[u64]) -> R<Vec<u64>> {
        Doc::whole_stacks(self, ids)
    }
    fn stack_at(&mut self, ids: &[u64]) -> R<Option<via_stacks::Placed>> {
        Doc::stack_at(self, ids)
    }
    fn stack_footing(&mut self, stack: &Stack, at: XY, grid: XY, reach: f64) -> R<via_stacks::Footing> {
        Doc::stack_footing(self, stack, at, grid, reach)
    }
    fn stack_fits(&mut self, net: &str, stack: &Stack, steps: usize) -> R<bool> {
        Doc::stack_fits(self, net, stack, steps)
    }
    fn outset_sources(&mut self, id: u64) -> R<Vec<(String, outset::Source)>> {
        Doc::outset_sources(self, id)
    }
    fn wires(&mut self, ids: &[u64]) -> R<Vec<[XY; 2]>> {
        Ok(self.lines_of(ids)?.into_iter().map(|l| l.1).collect())
    }
    fn wire_labels(&mut self, ids: &[u64]) -> R<Vec<(u64, usize, XY)>> {
        self.labels_on(ids)
    }
    fn corners(&mut self, ids: &[u64], how: crate::editors::tools::Corner) -> R<corner_cuts::Tally> {
        Ok(self.cut_corners(ids, how)?.1)
    }
    fn merging(&mut self, ids: &[u64]) -> R<zone_shapes::Merging> {
        Doc::merging(self, ids)
    }
    fn zones(&mut self) -> R<Vec<figures::ZoneLine>> {
        Doc::zones(self)
    }
    fn pulled(&mut self, ids: &[u64]) -> R<sheet_drag::Pulled> {
        Doc::pulled(self, ids)
    }
    fn pivot(&mut self, ids: &[u64], turn: bool) -> R<pivots::Pivot> {
        Doc::pivot(self, ids, turn)
    }
    fn orientation(&mut self, ids: &[u64]) -> R<f64> {
        Doc::orientation(self, ids)
    }
    fn figure(&mut self, id: u64) -> R<Option<figures::Drawn>> {
        if pieces::is_piece(id) { Ok(None) } else { Doc::figure(self, id) }
    }
    fn nearest_open(&mut self, ids: &[u64]) -> R<Vec<u64>> {
        Doc::nearest_open(self, ids)
    }
    fn facing(&mut self, ids: &[u64]) -> R<Vec<u64>> {
        Doc::facing(self, ids)
    }
    fn net_sizes(&mut self, path: &Path, nets: BTreeSet<String>) -> R<HashMap<String, bulk::NetSizes>> {
        Doc::net_sizes(self, path, nets)
    }
    fn group_member_at(&self, at: XY, tolerance: f64, scene: &Scene) -> R<Option<u64>> {
        if let Some(id) = self.hit_matching(at, tolerance, scene, |id| self.groups.contains_member(id))? {
            return Ok(Some(id));
        }
        // The origin of a two-pad part can be in empty space between pads.
        // Accept that anchor only if the footprint has a visible shape.
        let nearby = self.items.iter().zip(&self.ids).filter_map(|(t, &id)| {
            if t.kind != KB_ITEM_FOOTPRINT || !self.groups.contains_member(id) { return None; }
            let distance = (mm(t.at_x) - at[0]).hypot(mm(t.at_y) - at[1]);
            (distance <= tolerance).then_some((distance, id))
        });
        Ok(nearby.filter(|&(_, id)| scene.items().iter().enumerate().any(|(i, item)| item.id == id && scene.shows(i)))
            .min_by(|a,b| a.0.total_cmp(&b.0)).map(|(_,id)| id))
    }
    fn parent_group(&self, ids: &[u64], expand: bool) -> R<Option<(u64, Vec<u64>)>> {
        self.groups.enclosing(ids, expand)
    }
    fn connection(&mut self, ids: &[u64], reach: Option<Reach>) -> R<Vec<u64>> {
        Doc::connection(self, ids, reach)
    }
    fn copy_out(&mut self, ids: &[u64], from: XY) -> R<String> {
        Doc::copy_out(self, ids, from)
    }
    fn said(&mut self, ids: &[u64]) -> R<String> {
        Doc::said(self, ids)
    }
    fn render(&mut self) -> R<Vec<u8>> {
        self.written_out()
    }
    fn scene(&mut self) -> R<Scene> {
        self.scene
            .clone()
            .ok_or_else(|| "No Blood scene available".into())
    }
    fn hit(&mut self, at: XY, t: f64) -> R<Option<u64>> {
        self.hits(at, t)?
            .first()
            .map(|&i| {
                self.ids
                    .get(i as usize)
                    .copied()
                    .ok_or_else(|| "Invalid Blood hit".into())
            })
            .transpose()
    }
    fn hit_seen(&mut self, at: XY, t: f64, scene: &Scene) -> R<Option<u64>> {
        Doc::hit_seen(self, at, t, scene)
    }
    fn hits_seen(&mut self, at: XY, t: f64, scene: &Scene) -> R<Vec<u64>> {
        Doc::hits_seen(self, at, t, scene)
    }
    fn unrouted(&mut self) -> R<Vec<Unrouted>> {
        Doc::unrouted(self)
    }
    fn net_rows(&mut self, path: &Path) -> R<Vec<NetRow>> {
        Doc::net_rows(self, path)
    }
    fn loose(&mut self, ids: &[u64]) -> R<Vec<Loose>> {
        Doc::loose(self, ids)
    }
    fn targets(&mut self, net: &str, from: XY) -> R<Vec<RouteTarget>> {
        Doc::targets(self, net, from)
    }
    fn connects(&mut self, at: XY) -> R<bool> {
        for i in self.hits(at, 0.01)? {
            let t = self.items.get(i as usize).ok_or("Invalid hit")?;
            if matches!(
                t.kind,
                KB_ITEM_PIN
                    | KB_ITEM_PAD
                    | KB_ITEM_TRACK
                    | KB_ITEM_VIA
                    | KB_ITEM_JUNCTION
                    | KB_ITEM_WIRE
                    | KB_ITEM_SHEET_PIN
            ) {
                return Ok(true);
            }
        }
        Ok(false)
    }
    fn kind(&mut self, id: u64) -> R<(String, bool)> {
        if pieces::is_piece(id) {
            // What holds its footprint holds it too.
            let (t, owner) = (self.raw(id)?, self.owner(id)?);
            return Ok((kind_name(t).into(), t.flags & KB_FLAG_LOCKED != 0 || self.kind(owner)?.1));
        }
        let t = self.get(id)?;
        let locked = if t.flags & KB_FLAG_LOCKED != 0 || self.inherited_lock(id).is_some() {
            true
        } else if t.uuid_hi == 0 && t.uuid_lo == 0 {
            false
        } else if let Some(&value) = self.locked.get(&id) {
            value
        } else {
            // Hundreds of filled contours can share a single large zone.
            // Read its source once per revision, including for marquee picks.
            let value = self.expression(t)?.flag("locked");
            self.locked.insert(id, value);
            value
        };
        Ok((kind_name(t).into(), locked))
    }
    fn nets(&mut self) -> R<Vec<(String, usize)>> {
        if self.kind == KB_DOC_SCHEMATIC {
            return self.sheet_net_list();
        }
        let mut counts = BTreeMap::new();
        for t in &self.items {
            if t.net_len > 0 {
                *counts
                    .entry(self.text_at(t.net_off, t.net_len)?.to_owned())
                    .or_default() += usize::from(t.kind == KB_ITEM_PAD);
            }
        }
        Ok(counts.into_iter().collect())
    }
    fn pads_of(&mut self, parts: &BTreeSet<String>) -> R<HashMap<(String, String), Vec<XY>>> {
        Doc::pads_of(self, parts)
    }
    fn net_items(&mut self, name: &str) -> R<Vec<u64>> {
        if self.kind == KB_DOC_SCHEMATIC {
            return self.sheet_net_items(name);
        }
        let mut out = Vec::new();
        for (i, t) in self.items.iter().enumerate() {
            if t.net_len > 0 && self.text_at(t.net_off, t.net_len)? == name {
                out.push(self.ids[i])
            }
        }
        out.sort_unstable();
        out.dedup();
        Ok(out)
    }
    fn apply(&mut self, actor: &str, edit: &Edit) -> R<Vec<u64>> {
        if let (Edit::Route { legs, vias, spans, width, via_size, via_drill, shove, keep_loops }, KB_DOC_BOARD) = (edit, self.kind) {
            let (net, path, nodes) = self.route(legs, vias, spans, *width, *via_size, *via_drill, !shove)?;
            let mut batch = if *shove {
                self.shove(&[(&net, &path)], *via_drill, &[], nodes)?
            } else {
                Batch { made: (0..nodes.len()).collect(), put: nodes, ..Batch::default() }
            };
            self.split_at_joints(&net, legs, vias, spans, &mut batch)?;
            if !*keep_loops {
                self.drop_loops(&net, &mut batch)?;
            }
            return self.commit_batch(actor, "Route", batch);
        }
        if let (Edit::DragTrack { ids, from, to, way, free, alone }, KB_DOC_BOARD) = (edit, self.kind) {
            return self.drag_track(actor, ids, *from, *to, *way, *free, *alone);
        }
        if let (Edit::Reshape { id, points }, KB_DOC_BOARD) = (edit, self.kind) {
            let batch = self.reshape(*id, points)?;
            return self.commit_batch(actor, "Tune length", batch);
        }
        if let (Edit::ReshapePair { ids, points }, KB_DOC_BOARD) = (edit, self.kind) {
            let batch = self.reshape_pair(*ids, points)?;
            return self.commit_batch(actor, "Tune pair", batch);
        }
        if let (Edit::RoutePair { halves, width, via_size, via_drill, shove, keep_loops }, KB_DOC_BOARD) = (edit, self.kind) {
            let batch = self.pair_batch(halves, routing::Sizes { width: *width, via: *via_size, drill: *via_drill }, *shove, *keep_loops)?;
            return self.commit_batch(actor, "Route pair", batch);
        }
        self.takes_pieces(edit)?;
        if matches!(
            edit,
            Edit::Route { .. }
                | Edit::Wire { .. }
                | Edit::Junction { .. }
                | Edit::NoConnect { .. }
                | Edit::PlaceSymbol { .. }
                | Edit::PlaceUnit { .. }
                | Edit::PlaceFootprint { .. }
                | Edit::Label { .. }
                | Edit::BusEntry { .. }
        ) {
            return self.insert(actor, edit);
        }
        if let Edit::Delete { ids } = edit
            && self.kind == KB_DOC_BOARD
            && ids.iter().any(|id| self.get(*id).is_ok_and(|t| t.kind == KB_ITEM_ZONE && t.uuid_hi | t.uuid_lo == 0))
        {
            return self.delete_drops(actor, ids);
        }
        if let Edit::SwapLayers { to } = edit {
            return self.swap_layers(actor, to);
        }
        if let Edit::Pad { id, pad, to, push } = edit {
            return self.set_pad(actor, *id, *pad, to, *push);
        }
        if let Edit::Teardrops { sites, change } = edit {
            return self.set_teardrops(actor, sites, change);
        }
        if let Edit::Arrange { moves, copies, renumber } = edit {
            return self.arrange(actor, moves, copies, *renumber);
        }
        if let Edit::Paste { text, from, to, numbers } = edit {
            return self.paste(actor, text, [to[0] - from[0], to[1] - from[1]], numbers.as_ref());
        }
        if let Edit::RenewFootprints { ids, to, how } = edit {
            return self.renew_footprints(actor, ids, to.as_deref(), how);
        }
        if matches!(edit, Edit::FillZones) {
            let filled = self.start_fill()?.run()?;
            return self.install_fill(actor, &filled);
        }
        if let Edit::UpdateFromSchematic { path } = edit {
            // The person may be on a sheet inside; a board belongs to the whole schematic.
            let whole = self.folder.join(format!("{}.kicad_sch", self.project));
            let read = update_pcb::schematic(if whole.is_file() { &whole } else { path })?;
            let options = UpdateOptions { replace: true, ..Default::default() };
            let update = self.plan_board_update(&read.netlist, update_pcb::read_sheets(&read), options)?;
            if update.lines.is_empty() {
                return Err(update_pcb::MATCHES.into());
            }
            return self.commit_update(actor, update);
        }
        if let (Edit::SetProperty { id, key, value }, KB_DOC_SCHEMATIC) = (edit, self.kind)
            && let Some(moved) = self.put_at(*id, key, value)?
        {
            return self.apply(actor, &moved);
        }
        if let Edit::SwapPins { id, pins } = edit {
            let items = self.swap_two_pins(*id, pins)?;
            self.put_items(actor, "Swap pins", items, &[])?;
            return Ok(vec![*id]);
        }
        if let Some(mut batch) = self.rewrite(edit)? {
            let placed = |e: &Edit| matches!(e, Edit::SetProperties { changes } if self.kind == KB_DOC_SCHEMATIC && changes.iter().any(|c| matches!(&*c.1, "X" | "Y" | "Angle")));
            // A field is written with its symbol, but no pin goes anywhere.
            let ids = crate::editors::shared::touches(edit).0;
            let fields = !ids.is_empty() && ids.iter().all(|id| pieces::is_sheet_field(*id));
            batch.join = !fields && (placed(edit) || matches!(edit, Edit::Drag { .. } | Edit::DragTurned { .. } | Edit::Duplicate { .. } | Edit::Flip { .. } | Edit::BreakWires { .. } | Edit::SwapPlaces { .. } | Edit::Unfold { .. } | Edit::PutOn { .. }));
            // The dots of a turned drag were set for where everything is once it is turned.
            let turning = std::mem::take(&mut self.turning).filter(|t| t.0 == self.rev);
            let left = match edit {
                Edit::DragTurned { over, turn, .. } => *over as u8 + (turn.abs() > 5e-7 && !(*over && turn.abs() == 180.)) as u8,
                Edit::Flip { .. } => turning.map_or(0, |t| {
                    batch.join = false;
                    t.1 - 1
                }),
                _ => 0,
            };
            let ids = self.commit_batch(actor, op_label(edit), batch)?;
            self.turning = (left > 0).then_some((self.rev, left));
            return Ok(ids);
        }
        let turning = std::mem::take(&mut self.turning).filter(|t| t.0 == self.rev && matches!(edit, Edit::Rotate { .. }));
        let deletion;
        let asked = crate::editors::shared::touches(edit).0;
        let (pieces, whole) = self.split_pieces(&asked)?;
        let (label, ids): (&str, &[u64]) = match edit {
            Edit::Move { .. } => ("Move", &whole),
            Edit::Rotate { .. } => ("Rotate", &whole),
            Edit::Delete { .. } if self.kind == KB_DOC_BOARD => {
                let mut all = self.groups.deletion(&whole);
                all.extend(self.stacks_deleted(&whole)?);
                deletion = all;
                ("Delete", &deletion)
            }
            Edit::Delete { .. } => ("Delete", &whole),
            _ => {
                return Err(format!(
                    "Blood does not support {} yet",
                    format!("{edit:?}")
                        .split_whitespace()
                        .next()
                        .unwrap_or("edit")
                ));
            }
        };
        if ids.is_empty() && pieces.is_empty() {
            return Err("No items selected".into());
        }
        let parts = self.staged_pieces(&pieces, edit)?;
        let doing = match edit {
            _ if turning.is_some() => None,
            Edit::Move { delta, .. } => Some(Doing::Move(self.keys_of(ids)?, *delta)),
            Edit::Rotate { center, degrees, .. } => Some(Doing::Rotate(self.keys_of(ids)?, *center, *degrees)),
            Edit::Delete { .. } => Some(Doing::Write(&[], &[], self.keys_of(ids)?, None)),
            _ => None,
        };
        let (dots, spare) = doing.map(|d| self.joints(d)).transpose()?.unwrap_or_default();
        let mut symbols = None;
        let a = api();
        let mut tx = 0;
        status("begin", unsafe {
            a.kb_tx_begin(
                self.h,
                actor.as_ptr(),
                actor.len(),
                label.as_ptr(),
                label.len(),
                &mut tx,
            )
        })?;
        if let Err(e) = self.stage_joints(tx, &dots, &spare) {
            status("rollback", unsafe { a.kb_tx_rollback(self.h, tx) })?;
            return Err(e);
        }
        for &id in ids {
            if let Err(e) = self.get(id).and_then(|item| {
                self.stage(tx, item, edit)?;
                if matches!(edit, Edit::Rotate { .. }) { self.settle(tx, item, &mut symbols) } else { Ok(()) }
            }) {
                status("rollback", unsafe { a.kb_tx_rollback(self.h, tx) })?;
                return Err(e);
            }
        }
        // What holds a microvia stack together says where its vias are.
        let held = match edit {
            Edit::Move { delta, .. } => self.stacks_moved(ids, &|p| [p[0] + delta[0], p[1] + delta[1]]),
            Edit::Rotate { center, degrees, .. } => self.stacks_moved(ids, &board_edits::rotate_ccw(*center, *degrees)),
            _ => Ok(vec![]),
        };
        let held = held.and_then(|mut all| {
            if matches!(edit, Edit::Delete { .. }) && self.kind == KB_DOC_BOARD {
                let mut batch = board_edits::Batch { gone: ids.iter().map(|id| self.get(*id)).collect::<R<_>>()?, ..Default::default() };
                self.settle_groups(&mut batch)?;
                all.extend(batch.put);
            }
            all.iter().chain(&parts).try_for_each(|n| self.stage_node(tx, n))
        });
        if let Err(e) = held.and_then(|()| self.stage_drops(tx)) {
            status("rollback", unsafe { a.kb_tx_rollback(self.h, tx) })?;
            return Err(e);
        }
        status("commit", unsafe {
            a.kb_tx_commit(self.h, tx, &mut self.rev)
        })?;
        self.refresh()?;
        Ok(ids.iter().copied().chain(asked.into_iter().filter(|id| pieces::is_piece(*id))).collect())
    }
    fn undo(&mut self, actor: &str) -> R<()> {
        let code = unsafe { api().kb_undo(self.h, actor.as_ptr(), actor.len()) };
        self.history_result("undo", actor, code)
    }
    fn redo(&mut self, actor: &str) -> R<()> {
        let code = unsafe { api().kb_redo(self.h, actor.as_ptr(), actor.len()) };
        self.history_result("redo", actor, code)
    }
    fn layers(&mut self) -> R<Vec<LayerInfo>> {
        Ok(self.layers.clone())
    }
    fn tried(&mut self, id: u64, changes: &[(String, String)]) -> R<Properties> {
        self.try_properties(id, changes)
    }
    fn properties(&mut self, id: u64) -> R<Properties> {
        if pieces::is_pad(id) {
            return self.pad_properties(id);
        }
        let t = self.raw(id)?;
        if pieces::is_sheet_field(id) {
            return self.field_properties(id);
        }
        if pieces::is_piece(id) && self.kind == KB_DOC_SCHEMATIC {
            let say = |k: &str, v: &str| (k.to_owned(), v.to_owned(), false);
            let place = [say("X", &mm(t.at_x).to_string()), say("Y", &mm(t.at_y).to_string())];
            let kind = say("Kind", kind_name(t));
            let own = if t.kind == KB_ITEM_PIN {
                let pins = Session::swappable(self)?;
                let p = pins.iter().find(|p| p.id == Some(id)).ok_or("The pin is not on the sheet")?;
                vec![kind, say("Symbol", &p.reference), say("Number", &p.number), say("Name", &text_vars::plain(&p.name)), say("Type", &p.kind.replace('_', " "))]
            } else {
                let name = text_vars::plain(self.text_at(t.name_off, t.name_len)?);
                vec![kind, say("Name", &name)]
            };
            return Ok(own.into_iter().chain(place).collect());
        }
        let mut fields: Properties = vec![
            ("Kind".into(), kind_name(t).into(), false),
            (
                "Name".into(),
                self.text_at(t.name_off, t.name_len)?.into(),
                false,
            ),
            ("X".into(), mm(t.at_x).to_string(), false),
            ("Y".into(), mm(t.at_y).to_string(), false),
            ("Angle".into(), mm(t.angle.into()).to_string(), false),
            (
                "Net".into(),
                self.text_at(t.net_off, t.net_len)?.into(),
                false,
            ),
        ];
        let power = t.kind == KB_ITEM_SYMBOL && self.text_at(t.name_off, t.name_len)?.starts_with("power:");
        if self.kind == KB_DOC_SCHEMATIC && (power || matches!(t.kind, KB_ITEM_WIRE | KB_ITEM_JUNCTION | KB_ITEM_LABEL)) {
            // Without the project's other sheets there may be no name. The rest is still worth showing.
            let net = self.sheet_net(id).unwrap_or_default();
            if let Some((field, net)) = fields.iter_mut().find(|f| f.0 == "Net").zip(net) {
                field.1 = net;
            }
        }
        if t.uuid_hi != 0 || t.uuid_lo != 0 {
            let node = self.node_of(id)?;
            let mut last = vec![];
            if self.kind == KB_DOC_SCHEMATIC {
                if matches!(node.key(), "table" | "text_box") {
                    let table = node.key() == "table";
                    let first = if table { node.at(&["cells", "table_cell"]) } else { Some(&node) };
                    fields.clear();
                    fields.push(("Kind".into(), if table { "table" } else { "text box" }.into(), false));
                    if let Some(at) = first.and_then(|n| n.get("at")) {
                        fields.push(("X".into(), at.arg(0), false));
                        fields.push(("Y".into(), at.arg(1), false));
                        fields.push(("Angle".into(), at.num(2).unwrap_or(0.).to_string(), false));
                    }
                }
                let (moves, turns) = sheet_settings::free(&node);
                for f in &mut fields {
                    f.2 = moves && matches!(f.0.as_str(), "X" | "Y") || turns && f.0 == "Angle";
                }
                if matches!(node.key(), "label" | "global_label" | "hierarchical_label" | "pin")
                    && let Some(name) = fields.iter_mut().find(|f| f.0 == "Name")
                {
                    name.1 = text_vars::plain(&name.1);
                }
                if node.key() == "rule_area" && let Some(f) = fields.iter_mut().find(|f| f.0 == "Kind") {
                    f.1 = "rule area".into();
                }
                let own = self.sheet_settings(&node);
                if pictures::is(&node) {
                    fields.retain(|f| f.0 != "Angle");
                }
                // A part's fields are what people come for.
                if matches!(node.key(), "symbol" | "sheet") { last = own } else { fields.extend(own) }
            } else {
                let mut own = self.board_properties(&node);
                // Boards from before KiCad 10 have a number there. The name is what people and the net's other items know.
                if let Some(net) = own.iter_mut().find(|f| f.0 == "Net") {
                    net.1 = self.text_at(t.net_off, t.net_len)?.into();
                }
                fields.retain(|f| !own.iter().any(|o| o.0 == f.0));
                if let (Some(name), Some(kind)) = (plates::name(&node), fields.iter_mut().find(|f| f.0 == "Kind")) {
                    kind.1 = name.into();
                }
                fields.extend(own);
                self.group_fields(id, &mut fields)?;
            }
            for f in node.all("property") {
                if f.items().len() > 2 && f.items()[1].items().is_empty() {
                    let own = if f.arg(0) == "Reference" { self.reference(&node) } else { None };
                    fields.push((f.arg(0), own.unwrap_or_else(|| f.arg(1)), true))
                }
            }
            last.retain(|l| !fields.iter().any(|f| f.0 == l.0));
            fields.extend(last);
        }
        Ok(fields)
    }
}

/// A net's name is shown also where the file has its number, and a name that looks like a number stays one.
#[test]
#[ignore = "requires the real Blood shared library"]
fn nets_go_by_name_in_older_boards() {
    let folder = tempfile::tempdir().unwrap();
    let mut open = |name: &str, version: u32, nets: [&str; 4]| {
        let item = |i: usize, net: &str| {
            let y = 10 + 10 * i;
            format!(r#"(segment (start 10 {y}) (end 30 {y}) (width 0.2) (layer "F.Cu") (net {net}) (uuid "11111111-0000-4000-8000-00000000000{i}"))"#)
        };
        let zone = format!(r#"(zone (net {}) {} (layer "F.Cu") (uuid "11111111-0000-4000-8000-000000000009") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.25) (fill (thermal_gap 0.5) (thermal_bridge_width 0.5)) (polygon (pts (xy 50 10) (xy 60 10) (xy 60 20) (xy 50 20))))"#,
            nets[3], if version < 20251028 { r#"(net_name "GND")"# } else { "" });
        let items: String = (0..3).map(|i| item(i, nets[i])).collect();
        let file = folder.path().join(name);
        fs::write(&file, format!(r#"(kicad_pcb (version {version}) (generator "pcbnew") (general (thickness 1.6)) (paper "A4") (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (44 "Edge.Cuts" user)) (setup (pad_to_mask_clearance 0)) (net 0 "") (net 1 "GND") (net 2 "1") {items} {zone})"#)).unwrap();
        Document::open(&file).unwrap()
    };
    let net = |doc: &mut Document, last: u32| {
        let id = doc.find(&format!("11111111-0000-4000-8000-00000000000{last}")).unwrap();
        let all: Vec<_> = doc.properties(id).unwrap().into_iter().filter(|p| p.0 == "Net").map(|p| p.1).collect();
        assert_eq!(all.len(), 1);
        (id, all[0].clone())
    };
    let mut old = open("old.kicad_pcb", 20241229, ["1", "2", "0", "1"]);
    assert_eq!([0, 1, 2, 9].map(|i| net(&mut old, i).1), ["GND", "1", "", "GND"]);
    let zone = net(&mut old, 9).0;
    let mut tried = |key: &str, value: &str| old.tried(zone, &[(key.into(), value.into())]).unwrap().into_iter().find(|p| p.0 == "Net").unwrap().1;
    assert_eq!((tried("Priority", "3"), tried("Net", "1")), ("GND".into(), "1".into()));
    old.apply(&Edit::SetProperty { id: zone, key: "Net".into(), value: "1".into() }).unwrap();
    assert_eq!(net(&mut old, 9).1, "1");
    let node = crate::editors::sexpr::parse(&old.text().unwrap()).unwrap();
    let zone = node.get("zone").unwrap();
    assert_eq!((zone.get("net").unwrap().compact(), zone.get("net_name").unwrap().compact()), ("(net 2)".into(), "(net_name \"1\")".into()));
    let mut new = open("new.kicad_pcb", 20260206, [r#""GND""#, r#""1""#, r#""""#, r#""GND""#]);
    assert_eq!([0, 1, 2, 9].map(|i| net(&mut new, i).1), ["GND", "1", "", "GND"]);
}

#[test]
#[ignore = "requires KICAD_TEST_BOARD and the real Blood shared library"]
fn real_board() {
    let path = PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap());
    let initial = fs::read(&path).unwrap();
    let now = std::time::Instant::now();
    let mut doc = std::thread::spawn(move || Document::open(&path).unwrap())
        .join()
        .unwrap();
    let scene = doc.scene().unwrap();
    eprintln!(
        "{} items in {:?}, {} layers",
        scene.items().len(),
        now.elapsed(),
        doc.layers().unwrap().len()
    );
    assert!(doc.text().unwrap().as_bytes() == initial);
    let part = scene
        .items()
        .iter()
        .find(|item| doc.kind(item.id).is_ok_and(|(kind, _)| kind == "footprint"))
        .unwrap()
        .id;
    let reference = doc
        .properties(part)
        .unwrap()
        .into_iter()
        .find(|p| p.0 == "Reference")
        .unwrap()
        .1;
    assert_eq!(doc.find(&reference).unwrap(), part);
    let uid = doc.uuid(part).unwrap();
    assert_eq!(doc.find(&uid.to_uppercase()).unwrap(), part);
    assert!(doc.find("NOT_A_PART").is_err());
    let mut ids = Vec::new();
    for item in scene.items() {
        let Shape::Line(a, b, _) = item.shape else {
            continue;
        };
        let at = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
        if let Some(id) = doc.hit(at, 0.001).unwrap() {
            if !ids.contains(&id) && doc.kind(id).unwrap() == ("track".into(), false) {
                ids.push(id)
            }
        }
        if ids.len() == 2 {
            break;
        }
    }
    assert_eq!(ids.len(), 2);
    let movement = |id| Edit::Move {
        ids: vec![id],
        delta: [0.25, 0.0],
    };
    let rf = Some("agent-rf");
    let claim = doc.claim(rf, &ids[..1], &[], 30000).unwrap();
    doc.heartbeat(rf, claim, 30000).unwrap();
    assert!(doc.apply_actor("agent-power", &movement(ids[0])).is_err());
    assert_eq!(
        doc.conflict(Some("agent-power")).unwrap()["actor"],
        "agent-rf"
    );
    let human = doc.claim(None, &ids[..1], &[], 30000).unwrap();
    assert!(doc.heartbeat(rf, claim, 30000).is_err());
    doc.release(None, human).unwrap();
    let area = [[1., 1., 2., 2.]];
    let token = doc.claim(rf, &[], &area, 30000).unwrap();
    assert!(doc.claim(Some("agent-power"), &[], &area, 30000).is_err());
    doc.release(rf, token).unwrap();
    doc.hold(ids[0], true).unwrap();
    assert!(doc.apply_actor("agent-power", &movement(ids[0])).is_err());
    doc.hold(ids[0], false).unwrap();
    assert!(doc.notices(rf, true).unwrap().is_array());
    let failed = Edit::Move {
        ids: vec![ids[0], u64::MAX],
        delta: [1., 0.],
    };
    assert!(doc.apply(&failed).is_err());
    assert!(!doc.dirty());
    assert!(doc.text().unwrap().as_bytes() == initial);
    doc.apply(&movement(ids[0])).unwrap();
    let moved = doc.text().unwrap();
    assert!(moved.as_bytes() != initial);
    doc.apply_actor("agent-rf", &movement(ids[1])).unwrap();
    let events = doc.changes(0, 256).unwrap();
    assert_eq!(events["lost"], false);
    assert_eq!(events["changes"][0]["actor"], "");
    assert_eq!(events["changes"][1]["actor"], "agent-rf");
    assert!(events["changes"][1]["bounds"].is_array());
    assert!(events["changes"][1]["nets"].is_array());
    let both = doc.text().unwrap();
    assert!(both != moved);
    doc.undo().unwrap();
    assert!(doc.dirty());
    assert!(doc.text().unwrap().as_bytes() != initial);
    doc.redo().unwrap();
    assert!(doc.text().unwrap() == both);
    doc.undo_actor("agent-rf").unwrap();
    assert!(doc.text().unwrap() == moved);
    doc.undo().unwrap();
    assert!(doc.text().unwrap().as_bytes() == initial);
    assert!(!doc.dirty());
    doc.redo_actor("agent-rf").unwrap();
    assert!(doc.dirty());
    doc.undo_actor("agent-rf").unwrap();
    assert!(!doc.dirty());
}

#[test]
#[ignore = "requires real Blood library"]
fn routing_preview() {
    let request = serde_json::json!({"world":[],"connections":[{"start":{"x":0,"y":0},"finish":{"x":2000000,"y":500000},"trace":{"net":1,"width":150000,"layers":1,"clearance":150000},"offset":{"x":0,"y":0}}]});
    let route = preview("RunSketchRoute", &request).unwrap();
    assert!(!route.as_array().unwrap().is_empty());
    assert!(preview("zone.commit", &request).is_err());
    let mut guarded = request.clone();
    guarded["actor_id"] = serde_json::json!("agent-rf");
    guarded["guards"] = serde_json::json!([{"actor_id":"agent-power","area":{
        "min_x":-100000,"min_y":-100000,"max_x":100000,"max_y":100000},"layers":1}]);
    assert!(preview("RunSketchRoute", &guarded).unwrap().is_null());
    guarded["actor_id"] = serde_json::json!("agent-power");
    assert_eq!(preview("RunSketchRoute", &guarded).unwrap(), route);
}

#[test]
#[ignore = "requires KICAD_TEST_BOARD with a front copper zone and real Blood library"]
fn zone_transaction() {
    let mut doc =
        Document::open(Path::new(&std::env::var_os("KICAD_TEST_BOARD").unwrap())).unwrap();
    let before = doc.text().unwrap();
    let seq = doc.revision();
    let records = doc
        .zone_query(&serde_json::json!({"layer":"F.Cu"}))
        .unwrap();
    let record = records
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["keepout"] == false && r["pours"].as_array().is_some_and(|p| !p.is_empty()))
        .unwrap();
    let replacement =
        serde_json::json!({"uuid":record["uuid"],"layer":record["layer"],"pours":record["pours"]});
    assert!(doc.zone_patch(&replacement).unwrap().starts_with("(zone"));
    assert_eq!(seq, doc.revision());
    assert!(
        doc.commit_zones(
            Some("agent-power"),
            seq + 1,
            std::slice::from_ref(&replacement)
        )
        .is_err()
    );
    assert!(
        doc.commit_zones(Some("agent-power"), seq, &[Value::Null])
            .is_err()
    );
    assert!(doc.text().unwrap() == before);
    doc.commit_zones(Some("agent-power"), seq, &[replacement])
        .unwrap();
    if doc.revision() != seq {
        doc.undo_actor("agent-power").unwrap();
    }
    assert!(doc.text().unwrap() == before);
}

#[test]
#[ignore = "requires KB_PROFILE_ENGINE=1, KICAD_TEST_BOARD and real Blood library"]
fn profile_open() {
    let path = PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap());
    for _ in 0..5 {
        let mut elapsed = Profile::start();
        let mut doc = Document::open(&path).unwrap();
        assert!(!doc.scene().unwrap().items().is_empty());
        elapsed.mark("open_total");
    }
}

#[test]
#[ignore = "requires KICAD_TEST_SHEETS directory and real Blood library"]
fn real_sheets() {
    let mut count = 0;
    for entry in fs::read_dir(std::env::var_os("KICAD_TEST_SHEETS").unwrap()).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|s| s.to_str()) != Some("kicad_sch") {
            continue;
        }
        let before = fs::read(&path).unwrap();
        let mut doc = Document::open(&path).unwrap();
        let scene = doc.scene().unwrap();
        assert!(!scene.items().is_empty());
        assert!(doc.text().unwrap().as_bytes() == before);
        let item = scene
            .items()
            .iter()
            .find(|i| {
                matches!(
                    i.layer as u32,
                    KB_LAYER_WIRE | KB_LAYER_SYMBOL | KB_LAYER_SHEET
                )
            })
            .unwrap();
        let id = item.id;
        eprintln!(
            "{}: {} primitives, moving {}",
            path.display(),
            scene.items().len(),
            doc.kind(id).unwrap().0
        );
        doc.apply(&Edit::Move {
            ids: vec![id],
            delta: [1.27, 0.],
        })
        .unwrap();
        assert!(doc.text().unwrap().as_bytes() != before);
        doc.undo().unwrap();
        assert!(doc.text().unwrap().as_bytes() == before);
        count += 1;
    }
    assert!(count > 0);
}

impl Document {
    /// Render a transient sheet without registering a second live editor or
    /// changing the selection, revision or history of the editable document.
    pub(crate) fn preview_sheet(text: &str, sheet: &Path, root: &Path, project: &str, path: &str, variant: &str, place: text_vars::Place) -> R<Scene> {
        let a = library()?;
        let mut h = 0;
        status("preview sheet", unsafe { a.kb_doc_open_bytes(text.as_ptr(), text.len(), &mut h) })?;
        let mut doc = Doc::default();
        doc.h = h;
        doc.folder = sheet.parent().unwrap_or(root).into();
        doc.project = sheet.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        doc.place = place;
        doc.assembly = Some((variant.into(), root.join(format!("{project}.kicad_pro"))));
        doc.here = Some((project.into(), path.into()));
        doc.refresh()?;
        doc.scene()
    }
}
