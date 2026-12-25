//! Safe document boundary between the GPUI editor and Blood.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayerInfo {
    pub id: i32,
    pub name: String,
    /// Packed RRGGBBAA, matching canvas::Item.
    pub color: u32,
    pub copper: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Marker {
    pub at: [f64; 2],
    pub severity: String,
    pub message: String,
    pub ids: Vec<u64>,
    /// The sub-sheet `at` is on, when that is not the open document.
    pub sheet: Option<String>,
}

impl LayerInfo {
    /// The fields of symbols, sheets and labels, which KiCad does not count for where those are.
    pub fn is_field(&self) -> bool {
        matches!(self.name.as_str(), "References" | "Values" | "Fields")
    }
    pub fn new(id: i32, name: String) -> Self {
        let rgb = match name.as_str() {
            "Junctions" => crate::theme::layer_color_u32("Wires"),
            "Global labels" | "Hierarchical labels" => 0xffcc80,
            "Symbol bodies" | "Pins" => 0xff9494,
            "Pin names" | "Values" => 0x70dbda,
            "References" | "Fields" => 0xe5edf4,
            "Pin numbers" | "No connects" => 0xa3bffa,
            _ => crate::theme::layer_color_u32(&name),
        };
        let color = (rgb << 8) | 0xff;
        let copper = name.ends_with(".Cu");
        Self {
            id,
            name,
            color,
            copper,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_uses_canvas_alpha_and_flags_copper() {
        let front = LayerInfo::new(0, "F.Cu".into());
        assert_eq!(front.color >> 8, crate::theme::layer_color_u32("F.Cu"));
        assert_eq!(front.color & 255, 255);
        assert!(front.copper);
        assert!(LayerInfo::new(4, "In1.Cu".into()).copper);
        assert!(!LayerInfo::new(42, "Edge.Cuts".into()).copper);
    }
}

use std::{
    fs,
    io::{self, Write},
    path::Path,
};

use crate::{canvas::Review, review_focus::ReviewFocus};

/// Told when an agent holds what the person is changing; the person then takes it over.
const CLAIMED: &str = "item or region claimed by another actor";

fn mm(n: i64) -> f64 {
    n as f64 / 1e6
}

/// A file's size and time, by which a change made elsewhere is noticed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Stamp(
    u64,
    std::time::SystemTime,
    #[cfg(unix)] u64,
    #[cfg(unix)] u64,
);
impl Stamp {
    fn from(meta: &fs::Metadata) -> Option<Self> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Some(Self(
            meta.len(),
            meta.modified().ok()?,
            #[cfg(unix)]
            meta.dev(),
            #[cfg(unix)]
            meta.ino(),
        ))
    }
    pub(crate) fn of(path: &Path) -> Option<Self> {
        Self::from(&fs::metadata(path).ok()?)
    }
}

/// An edit that came through the agent server, or the undo of one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Change {
    pub revision: u64,
    pub actor: String,
    pub label: String,
    /// True for either direction of replay, matching kb_changes.
    pub undo: bool,
    pub replay_of: u64,
    pub redo: bool,
    pub redo_cleared: bool,
    pub ids: Vec<u64>,
    pub area: Option<[f64; 4]>,
}

pub(crate) fn persist(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write(path, bytes).map(|_| ())
}

/// Replace an existing settings file only if it still matches the editor's snapshot.
pub(crate) fn replace_unchanged(path: &Path, original: &[u8], next: &[u8]) -> io::Result<()> {
    let stamp = Stamp::of(path).ok_or_else(|| io::Error::other("Cannot verify the project file"))?;
    if fs::read(path)? != original {
        return Err(io::Error::other("Project changed on disk. Reopen the table before saving."));
    }
    write_checked(path, next, Some(stamp)).map(|_| ())
}

/// Commit a complete Blood writer result in the destination directory. Do not
/// truncate a live design on failed writes, or replace a user's symlink.
/// Gives the written file's stamp, taken before anyone else could see the file.
fn write(path: &Path, bytes: &[u8]) -> io::Result<Option<Stamp>> {
    write_checked(path, bytes, None)
}

fn write_checked(path: &Path, bytes: &[u8], expected: Option<Stamp>) -> io::Result<Option<Stamp>> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    if bytes.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "empty writer output",
        ));
    }
    let (target, permissions) = match fs::metadata(path) {
        Ok(meta) if meta.is_file() && !meta.permissions().readonly() => {
            (agents::canonical_path(path)?, Some(meta.permissions()))
        }
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "destination is not a writable file",
            ));
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound && !path.is_symlink() => {
            (path.to_owned(), None)
        }
        Err(e) => return Err(e),
    };
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let (tmp, mut file) = loop {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let tmp = target.with_file_name(format!(".blood-{}-{n}.tmp", std::process::id()));
        if tmp == target {
            continue;
        }
        match options.open(&tmp) {
            Ok(file) => break (tmp, file),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    };
    let result = (|| {
        file.write_all(bytes)?;
        if let Some(mode) = permissions {
            file.set_permissions(mode)?;
        }
        file.sync_all()?;
        drop(file);
        // Windows finalizes the modification time at close. Check the destination
        // after staging the bytes so a rewrite during serialization is caught too.
        let stamp = Stamp::from(&fs::metadata(&tmp)?);
        if expected.is_some() && (Stamp::of(path) != expected || Stamp::of(&target) != expected) {
            return Err(io::Error::other(
                "File changed on disk. Use Save As to keep your edits, or reopen the file.",
            ));
        }
        fs::rename(&tmp, &target)?;
        Ok(stamp)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

#[test]
fn guarded_save_preserves_external_replacements_and_deletions() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("original.data");
    persist(&path, b"initial").unwrap();
    let stamp = Stamp::of(&path).unwrap();
    let saved = write_checked(&path, b"updated", Some(stamp)).unwrap().unwrap();
    assert_eq!(Stamp::of(&path), Some(saved));
    persist(&path, b"external").unwrap();
    let error = write_checked(&path, b"pending", Some(saved)).unwrap_err();
    assert!(error.to_string().contains("Save As"));
    assert_eq!(fs::read(&path).unwrap(), b"external");
    fs::remove_file(&path).unwrap();
    assert!(write_checked(&path, b"pending", Some(saved)).is_err());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn writer_preserves_existing_bytes_on_invalid_output() {
    let dir = std::env::temp_dir().join(format!("blood-save-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("test.data");
    persist(&path, b"first\r\n").unwrap();
    assert!(persist(&path, b"").is_err());
    assert_eq!(fs::read(&path).unwrap(), b"first\r\n");
    persist(&path, b"second\r\n").unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"second\r\n");
    fs::remove_file(path).unwrap();
    fs::remove_dir(dir).unwrap();
}

use crate::{
    canvas::{Item, Scene, XY},
    editors::pair::{PairLead, PairLeg, PairSizes, PairStart, Two},
    editors::tools::{Edit, Lead, Start, Way},
    editors::tune::{TuneSpec, Tuned},
};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

pub use blood::preview;
/// A request to Blood that needs no open document. It can run on a background worker.
pub(crate) fn ask(name: &str, input: &serde_json::Value) -> Result<serde_json::Value, String> {
    blood::dispatch(name, input)
}
pub(crate) use blood::pictures::LibraryPictures;
use serde_json::Value;
use crate::editors::via_stacks::Stack;

type Properties = Vec<(String, String, bool)>;

/// A document is opened by the background executor and moved to the pane.
/// Mutations require a unique borrow. Each actor has its own undo stack.
pub struct Document {
    path: PathBuf,
    /// What all of its views have in common.
    place: Arc<Common>,
    engine: Box<dyn Session + Send>,
    saved: SavePoint,
    /// The file as it was before it was read, or as it was written here.
    stamp: Option<Stamp>,
    /// What agents did through their server, and who lost a claim to the person, not yet told.
    news: Vec<Change>,
    displaced: Vec<String>,
    /// The person's own steps that can be undone and redone.
    steps: steps::Steps,
}

/// What the views of one open document have in common.
struct Common {
    path: Mutex<PathBuf>,
    /// Has or had several views. One that is left may not have read the last changes of the others yet.
    shared: AtomicBool,
    /// The revisions it was opened at and last saved at.
    opened: u64,
    saved: AtomicU64,
}
/// What can give another view of an open document, for as long as it is open.
trait Origin: Send + Sync {
    fn view(self: Arc<Self>) -> Result<Box<dyn Session + Send>, String>;
    fn text(&self) -> Result<Vec<u8>, String>;
    fn unsaved(&self) -> Result<bool, String>;
    fn handle(&self) -> u64;
    /// An engine request about it as it stands.
    fn ask(&self, op: &str, input: &Value) -> Result<Value, String>;
}
struct Opened {
    place: Arc<Common>,
    origin: std::sync::Weak<dyn Origin>,
    steps: steps::Steps,
    stamp: Option<Stamp>,
}
/// What `open_shared` opened, the latest last.
static OPENED: Mutex<Vec<Opened>> = Mutex::new(vec![]);

// A group's revision changes every time it crosses stacks. Toggling its
// identity tracks differences from disk even when a dependent edit is
// taken back out of order and a newer edit by the same actor survives.
#[derive(Clone)]
struct SavePoint {
    observed: u64,
    changed: std::collections::HashSet<u64>,
    unreachable: bool,
}

#[derive(Clone, Copy)]
enum Step {
    Edit,
    Undo,
    Redo,
}

impl SavePoint {
    fn at(observed: u64) -> Self {
        Self { observed, changed: Default::default(), unreachable: false }
    }

    fn record(&mut self, revision: u64, replay_of: u64) {
        if self.observed.checked_add(1) != Some(revision) {
            self.unreachable = true;
        }
        self.observed = revision;
        if replay_of == 0 || !self.changed.remove(&replay_of) {
            self.changed.insert(revision);
        }
    }

    fn dirty(&self, revision: u64) -> bool {
        self.unreachable || self.observed != revision || !self.changed.is_empty()
    }
}

#[test]
fn save_point_tracks_independent_branches() {
    let mut saved = SavePoint::at(8);
    saved.record(9, 7); // Undo an edit already on disk.
    saved.record(10, 0);
    assert!(saved.dirty(10));
    saved.record(11, 9);
    assert!(saved.dirty(11));
    saved.record(12, 10);
    assert!(!saved.dirty(12));
    saved.record(13, 0);
    saved.record(14, 8); // A saved group, not the new edit.
    assert!(saved.dirty(14));
    saved.record(15, 13);
    assert!(saved.dirty(15));
    saved.record(16, 14);
    assert!(!saved.dirty(16));
    let mut missed = SavePoint::at(0);
    missed.record(2, 0);
    missed.record(3, 2);
    assert!(missed.dirty(3));
}

/// Blood reserves the empty actor for the local person. Never let an absent
/// or malformed IPC identity silently use the person's undo stack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Actor<'a> {
    Person,
    Agent(&'a str),
}

impl<'a> Actor<'a> {
    fn agent(id: &'a str) -> Result<Self, String> {
        if id.trim().is_empty() || id != id.trim() || id.chars().any(char::is_control) {
            Err("Expected a nonempty agent identity without surrounding whitespace or control characters".into())
        } else {
            Ok(Self::Agent(id))
        }
    }
    fn from_optional(id: Option<&'a str>) -> Result<Self, String> {
        id.map_or(Ok(Self::Person), Self::agent)
    }
    fn blood_id(self) -> &'a str {
        match self {
            Self::Person => "",
            Self::Agent(id) => id,
        }
    }
}

trait Session {
    fn route_start(&mut self, path: &Path, at: XY, grid: Option<XY>, layer: &str, reach: f64) -> Result<Start, String>;
    fn hold_track(&mut self, ids: &[u64], at: XY, free: bool, alone: bool) -> Result<Option<Held>, String>;
    fn hold_block(&mut self, ids: &[u64], at: XY) -> Result<Option<Held>, String>;
    fn drag_lead(&mut self, held: &Held, to: XY, way: Way) -> Result<Dragged, String>;
    #[allow(clippy::too_many_arguments)]
    fn route_lead(
        &mut self, net: &str, layer: &str, sizes: blood::Sizes, from: XY, to: XY, raw: XY, straight: bool, way: Way, reach: f64,
    ) -> Result<Lead, String>;
    fn tune_lead(&mut self, path: &Path, at: XY, layer: &str, reach: f64, spec: &TuneSpec) -> Result<Option<Tuned>, String>;
    fn pair_start(&mut self, path: &Path, at: XY, layer: &str, reach: f64) -> Result<PairStart, String>;
    #[allow(clippy::too_many_arguments)]
    fn pair_lead(
        &mut self, nets: &Two<String>, leg: &PairLeg, sizes: PairSizes, to: XY, raw: XY, straight: bool, way: Way, reach: f64, vias: Option<&crate::editors::tools::Span>,
    ) -> Result<PairLead, String>;
    fn check_layer_change(&mut self, from: &str, next: &str, pair: Option<&[String; 2]>, span: Option<&crate::editors::tools::Span>, at: XY, anchor: Option<RouteTarget>) -> Result<String, String>;
    fn via_fits(&mut self, net: &str, at: XY, sizes: blood::Sizes) -> Result<bool, String>;
    fn span_fits(&mut self, net: &str, at: XY, span: &crate::editors::tools::Span) -> Result<bool, String>;
    fn start_fill(&mut self) -> Result<Fill, String>;
    fn install_fill(&mut self, actor: &str, filled: &Filled) -> Result<Vec<u64>, String>;
    fn find(&mut self, address: &str) -> Result<u64, String>;
    fn child(&mut self, address: &str) -> Result<Child, String>;
    fn review(&mut self, focus: &ReviewFocus) -> Result<Review, String>;
    fn uuid(&self, id: u64) -> Result<String, String>;
    fn ghost(&mut self, edits: &[Edit]) -> Result<Vec<Item>, String>;
    fn unit_of(&self, id: u64) -> Result<Unit, String>;
    fn sheet_choices(&self, id: u64, key: &str, now: &str) -> Vec<String>;
    fn swappable(&mut self) -> Result<std::sync::Arc<Vec<Swappable>>, String>;
    fn sheet_pin_spots(&mut self) -> Result<Vec<(u64, PinSpot)>, String>;
    fn in_place_of_pins(&self, ids: &[u64]) -> Result<Vec<u64>, String>;
    fn owner(&self, id: u64) -> Result<u64, String>;
    fn pin_name(&self, id: u64) -> Result<String, String>;
    fn free_ends(&mut self) -> Result<Vec<LooseEnd>, String>;
    fn unit_labels(&mut self, ids: &[u64]) -> Result<Vec<Vec<u64>>, String>;
    fn bus_nets(&mut self, id: u64, near: XY) -> Result<(XY, Vec<String>), String>;
    fn class_net(&mut self, id: u64) -> Result<Option<String>, String>;
    fn all_nets(&mut self) -> Result<Vec<String>, String>;
    fn claim(
        &mut self,
        actor: Actor<'_>,
        ids: &[u64],
        areas: &[[f64; 4]],
        ttl_ms: u64,
    ) -> Result<u64, String>;
    fn heartbeat(&mut self, actor: &str, token: u64, ttl_ms: u64) -> Result<(), String>;
    fn release(&mut self, actor: &str, token: u64) -> Result<(), String>;
    fn changes(&mut self, since: u64, limit: u32) -> Result<Value, String>;
    fn conflict(&mut self, actor: &str) -> Result<Value, String>;
    fn notices(&mut self, actor: &str, clear: bool) -> Result<Value, String>;
    fn hold(&mut self, id: u64, on: bool) -> Result<(), String>;

    fn handle(&self) -> u64;
    /// The document's revision now, which may be past the one read here.
    fn current(&mut self) -> Result<u64, String>;
    /// Whether it is unsaved by Blood's count. Slow when the document has changed since it was read.
    fn unsaved(&self) -> Result<bool, String>;
    fn since(&mut self, revision: u64) -> Result<Vec<Change>, String>;
    fn refresh(&mut self) -> Result<(), String>;
    fn show_copy(&mut self, project: &str, path: &str) -> Result<bool, String>;
    fn shown_project_dir(&self) -> Option<&Path> {
        None
    }
    fn shown_copy(&self) -> Option<(String, String)> {
        None
    }
    fn item_nets(&mut self) -> Result<Vec<(String, String)>, String> {
        Err("Only a schematic has these".into())
    }
    fn remote_keys(&self) -> BTreeSet<String>;
    fn show_remote(&mut self, fields: HashMap<String, String>) -> Result<bool, String>;
    fn show_place(&mut self, place: Place) -> Result<bool, String>;
    fn sheets_mark(&self) -> u64;
    fn symbol_and_wire_counts(&self) -> (usize, usize) {
        (0, 0)
    }
    fn reread_project(&mut self) -> Result<(), String>;
    fn show_classes(&mut self) -> Result<bool, String> {
        Ok(false)
    }
    fn classes_stale(&self) -> bool {
        false
    }
    fn take_redrawn(&mut self) -> bool {
        false
    }
    /// Another view of the same document, read as it is now.
    fn origin(&self) -> std::sync::Weak<dyn Origin>;
    /// How many views there are of it.
    fn views(&self) -> usize;
    /// This view no longer counts as one.
    fn give_up(&mut self);
    fn reader(&self) -> Reader;
    /// `None` when something else was read since `reader`.
    fn install(&mut self, reader: Reader) -> Option<(Vec<Change>, bool)>;
    /// End the claim that refused the person. Gives its holder.
    fn take_over(&mut self) -> Result<String, String>;
    fn mark_saved(&mut self) -> Result<(), String>;
    fn zone_read(&mut self, op: &str, input: &Value) -> Result<String, String>;
    fn commit_zones(
        &mut self,
        actor: &str,
        base_seq: u64,
        replacements: &[Value],
    ) -> Result<(), String>;
    fn plan_update(&mut self, parts: &crate::editors::sexpr::Sexpr, sheets: blood::Sheets, options: UpdateOptions) -> Result<BoardUpdate, String>;
    fn footprint_shelf(&mut self, ids: &[u64], to: Option<&str>) -> Result<Shelf, String>;
    fn commit_update(&mut self, actor: &str, update: BoardUpdate) -> Result<Vec<u64>, String>;
    /// Write these items over the ones with the same uuids, in one step.
    fn section(&self, name: &str) -> Result<crate::editors::sexpr::Sexpr, String>;
    fn put_sections(&mut self, actor: &str, label: &str, sections: &[crate::editors::sexpr::Sexpr]) -> Result<(), String>;
    fn put_items(&mut self, actor: &str, label: &str, items: Vec<crate::editors::sexpr::Sexpr>, spare: &[String]) -> Result<(), String>;
    fn write_charts(&mut self, _actor: &str) -> Result<(), String> {
        Ok(())
    }
    fn new_drawing(&self, _kind: &str, _layer: &str) -> Result<(String, String), String> {
        Err("Only a board has these".into())
    }
    fn has_redo(&self) -> bool;
    fn revision(&self) -> u64;
    fn render(&mut self) -> Result<Vec<u8>, String>;
    fn scene(&mut self) -> Result<Scene, String>;
    fn hit(&mut self, at: XY, tolerance_mm: f64) -> Result<Option<u64>, String>;
    fn hit_seen(&mut self, at: XY, tolerance_mm: f64, scene: &Scene) -> Result<Option<u64>, String>;
    fn hits_seen(&mut self, at: XY, tolerance_mm: f64, scene: &Scene) -> Result<Vec<u64>, String>;
    fn unrouted(&mut self) -> Result<Vec<Unrouted>, String>;
    fn net_rows(&mut self, path: &Path) -> Result<Vec<NetRow>, String>;
    fn loose(&mut self, ids: &[u64]) -> Result<Vec<Loose>, String>;
    fn targets(&mut self, net: &str, from: XY) -> Result<Vec<RouteTarget>, String>;
    fn connects(&mut self, at: XY) -> Result<bool, String>;
    fn kind(&mut self, id: u64) -> Result<(String, bool), String>;
    fn nets(&mut self) -> Result<Vec<(String, usize)>, String>;
    fn net_items(&mut self, name: &str) -> Result<Vec<u64>, String>;
    fn pads_of(&mut self, parts: &BTreeSet<String>) -> Result<HashMap<(String, String), Vec<XY>>, String>;
    fn apply(&mut self, actor: &str, edit: &Edit) -> Result<Vec<u64>, String>;
    /// The items as text for the clipboard, held by `from`.
    fn copy_out(&mut self, ids: &[u64], from: XY) -> Result<String, String>;
    /// What the items say, in plain words.
    fn said(&mut self, ids: &[u64]) -> Result<String, String>;
    fn group_member_at(&self, at: XY, tolerance: f64, scene: &Scene) -> Result<Option<u64>, String>;
    fn parent_group(&self, ids: &[u64], expand: bool) -> Result<Option<(u64, Vec<u64>)>, String>;
    fn connection(&mut self, ids: &[u64], reach: Option<Reach>) -> Result<Vec<u64>, String>;
    fn drawings(&mut self) -> Result<tidy_drawings::Drawings, String>;
    fn counting(&mut self, path: &Path) -> Result<statistics::Counting, String>;
    fn all_copper_pieces(&mut self) -> Result<cleanup::Copper, String>;
    fn drop_sites(&mut self) -> Result<Vec<teardrops::Site>, String>;
    fn looks(&mut self, id: u64) -> Result<(Vec<pads::Look>, bool), String>;
    fn pad_at(&mut self, at: XY, tolerance: f64, layer: &str) -> Result<Option<(u64, usize)>, String>;
    fn lines(&mut self) -> Result<Vec<Line>, String>;
    fn spots(&mut self, ids: &[u64], parts: bool) -> Result<Vec<Spot>, String>;
    fn facing(&mut self, ids: &[u64]) -> Result<Vec<u64>, String>;
    fn nearest_open(&mut self, ids: &[u64]) -> Result<Vec<u64>, String>;
    fn figure(&mut self, id: u64) -> Result<Option<Drawn>, String>;
    fn pivot(&mut self, ids: &[u64], turn: bool) -> Result<Pivot, String>;
    fn orientation(&mut self, ids: &[u64]) -> Result<f64, String>;
    fn pulled(&mut self, ids: &[u64]) -> Result<Pulled, String>;
    fn zones(&mut self) -> Result<Vec<ZoneLine>, String>;
    fn merging(&mut self, ids: &[u64]) -> Result<Merging, String>;
    fn corners(&mut self, ids: &[u64], how: crate::editors::tools::Corner) -> Result<Tally, String>;
    fn mending(&mut self, ids: &[u64], how: crate::editors::tools::Mend) -> Result<usize, String>;
    fn pad_place(&self, id: u64) -> Result<(u64, usize), String>;
    fn whole_stacks(&mut self, ids: &[u64]) -> Result<Vec<u64>, String>;
    fn stack_at(&mut self, ids: &[u64]) -> Result<Option<via_stacks::Placed>, String>;
    fn stack_footing(&mut self, stack: &Stack, at: XY, grid: XY, reach: f64) -> Result<via_stacks::Footing, String>;
    fn stack_fits(&mut self, net: &str, stack: &Stack, steps: usize) -> Result<bool, String>;
    fn outset_sources(&mut self, id: u64) -> Result<Vec<(String, outset::Source)>, String>;
    fn wires(&mut self, ids: &[u64]) -> Result<Vec<[XY; 2]>, String>;
    fn wire_labels(&mut self, ids: &[u64]) -> Result<Vec<(u64, usize, XY)>, String>;
    fn net_sizes(&mut self, path: &Path, nets: std::collections::BTreeSet<String>) -> Result<std::collections::HashMap<String, NetSizes>, String>;
    fn undo(&mut self, actor: &str) -> Result<(), String>;
    fn redo(&mut self, actor: &str) -> Result<(), String>;
    fn layers(&mut self) -> Result<Vec<LayerInfo>, String>;
    fn properties(&mut self, id: u64) -> Result<Properties, String>;
    fn tried(&mut self, id: u64, changes: &[(String, String)]) -> Result<Properties, String>;
}

impl Common {
    fn path(&self) -> std::sync::MutexGuard<'_, PathBuf> {
        self.path.lock().unwrap_or_else(|e| e.into_inner())
    }
}
fn lock_opened() -> std::sync::MutexGuard<'static, Vec<Opened>> {
    OPENED.lock().unwrap_or_else(|e| e.into_inner())
}
/// The open document at `path`, if there is one.
fn find_opened<'a>(all: &'a [Opened], path: &Path) -> Option<&'a Opened> {
    let real = fs::canonicalize(path).ok();
    all.iter().rev().filter(|o| o.origin.strong_count() > 0).find(|o| {
        let at = o.place.path().clone();
        at == path || real.is_some() && fs::canonicalize(at).ok() == real
    })
}
fn opened_at<T>(path: &Path, f: impl FnOnce(&Opened) -> Option<T>) -> Option<T> {
    let mut all = lock_opened();
    all.retain(|o| o.origin.strong_count() > 0);
    find_opened(&all, path).and_then(f)
}
/// Avoid waiting for an agent when the host considers releasing an idle editor.
pub(crate) fn try_idle_turn() -> Option<agents::Turn> {
    agents::person_now()
}

/// The open files with unsaved changes, those of agents too, in all panes. A file whose changes were all
/// undone may still be among them.
pub fn unsaved_files() -> Vec<PathBuf> {
    let open: Vec<_> = lock_opened().iter().filter_map(|o| Some((o.origin.upgrade()?, o.place.path().clone()))).collect();
    open.into_iter().filter(|(origin, _)| origin.unsaved().unwrap_or(true)).map(|(_, path)| path).collect()
}
/// What the engine says of these files as they stand, with what is unsaved in those that are open. `None`
/// when none is. Answers are kept by `input` and the first file's revision, so `input` has to tell apart
/// what the others hold.
fn ask_open(files: &[PathBuf], op: &str, mut input: Value) -> Result<Option<Value>, String> {
    let open: Vec<_> = files.iter().filter_map(|f| Some((f.to_string_lossy(), opened_at(f, |o| o.origin.upgrade())?))).collect();
    let Some((first, origin)) = open.first() else { return Ok(None) };
    input["path"] = first.as_ref().into();
    input["docs"] = open.iter().map(|(file, o)| (file.to_string(), Value::from(o.handle().to_string()))).collect::<serde_json::Map<_, _>>().into();
    origin.ask(op, &input).map(Some)
}
/// The text of a file as it stands: with what is unsaved, when it is open somewhere.
pub(crate) fn text_of(path: &Path) -> Result<String, String> {
    if let Some(origin) = opened_at(path, |o| o.origin.upgrade()) {
        return decode_snapshot(origin.text()?);
    }
    fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

impl Document {
    pub fn open(path: &Path) -> Result<Self, String> {
        let stamp = Stamp::of(path);
        let engine = open_session(path)?;
        Ok(Self {
            stamp,
            path: path.to_owned(),
            place: Arc::new(Common {
                path: Mutex::new(path.to_owned()),
                shared: AtomicBool::new(false),
                opened: engine.revision(),
                saved: AtomicU64::new(engine.revision()),
            }),
            saved: SavePoint::at(engine.revision()),
            engine,
            news: vec![],
            displaced: vec![],
            steps: Default::default(),
        })
    }
    /// Another view of the document when it is already open: with a drawing, and a copy of the sheet, of
    /// its own. What is changed, undone or saved in one is so in all of them, once they have caught up.
    /// A file that someone else wrote is read again, unless changes would be lost.
    pub fn open_shared(path: &Path) -> Result<Self, String> {
        loop {
            let was = find_opened(&lock_opened(), path).map(|o| Arc::as_ptr(&o.place) as usize);
            if let Some(view) = Self::view_of(path)? {
                return Ok(view);
            }
            let doc = Self::open(path)?;
            let mut all = lock_opened();
            // Another thread may have opened it meanwhile.
            if find_opened(&all, path).is_some_and(|o| Some(Arc::as_ptr(&o.place) as usize) != was) {
                drop(all);
                continue;
            }
            all.push(Opened { place: doc.place.clone(), origin: doc.engine.origin(), steps: doc.steps.beside(), stamp: doc.stamp });
            return Ok(doc);
        }
    }
    fn view_of(path: &Path) -> Result<Option<Self>, String> {
        let Some((origin, place, steps, stamp)) = opened_at(path, |o| Some((o.origin.upgrade()?, o.place.clone(), o.steps.beside(), o.stamp))) else {
            return Ok(None);
        };
        let _turn = agents::person();
        place.shared.store(true, Ordering::Relaxed);
        let engine = origin.view()?;
        let revision = engine.revision();
        let path = place.path().clone();
        let mut doc = Self { path, saved: SavePoint::at(place.opened), place, engine, stamp, news: vec![], displaced: vec![], steps };
        // The log tells what was done, and the steps know which revision was which step.
        if revision != doc.place.opened {
            let saved = doc.place.saved.load(Ordering::Relaxed);
            let changes = doc.engine.since(doc.place.opened)?;
            if changes.last().map(|c| c.revision) != Some(revision) {
                doc.track_log(&changes, revision);
            }
            for c in changes {
                doc.track_change(&c);
                if c.revision == saved {
                    doc.saved = SavePoint::at(saved);
                }
            }
            if !doc.engine.has_redo() {
                doc.steps.clear_redo();
            }
        }
        if !doc.engine.unsaved()? {
            doc.saved = SavePoint::at(revision);
        }
        Ok((doc.saved.dirty(revision) || !doc.written_elsewhere()).then_some(doc))
    }
    /// Whether its file was opened anew since, because someone else had written it.
    pub fn superseded(&self) -> bool {
        let path = self.place.path().clone();
        opened_at(&path, |o| Some(!Arc::ptr_eq(&o.place, &self.place))).unwrap_or(false)
    }
    /// Changes when the document does, or is saved, in any of its views once they have caught up.
    pub fn mark(&self) -> (u64, u64) {
        (self.engine.revision(), self.place.saved.load(Ordering::Relaxed))
    }
    /// Whether no other view shows it.
    pub fn alone(&self) -> bool {
        self.engine.views() < 2
    }
    /// The engine's number for the open document, the same in all of its views.
    pub fn handle(&self) -> u64 {
        self.engine.handle()
    }
    /// Whether it is a view of the same open document.
    pub fn same_as(&self, other: &Self) -> bool {
        self.engine.handle() == other.engine.handle()
    }
    /// It may have been saved under another name in another view.
    fn follow_name(&mut self) {
        let place = self.place.path();
        if *place != self.path {
            self.path = place.clone();
        }
    }
    /// Whether the person has something to undo, and to redo.
    pub fn steps(&self) -> (bool, bool) {
        (self.steps.last().is_some(), self.steps.next(0).is_some())
    }
    pub fn history(&self) -> &steps::Steps {
        &self.steps
    }
    /// Takes back the last step as if it had never been.
    pub fn take_back(&mut self) -> Result<(), String> {
        self.undo()?;
        self.steps.forget();
        Ok(())
    }
    /// Resolve an editable top-level UUID or an unambiguous reference.
    pub fn find(&mut self, address: &str) -> Result<u64, String> {
        let _turn = agents::person();
        let found = self.engine.find(address);
        if found.is_err() && self.behind()? {
            // Perhaps an agent has just made it.
            drop(self.turn()?);
            return self.engine.find(address);
        }
        found
    }
    /// What the canvas draws for a review. Ask again after an edit.
    pub fn review(&mut self, focus: &ReviewFocus) -> Result<Review, String> {
        let _turn = agents::person();
        self.engine.review(focus)
    }
    /// A pad or pin, by UUID or as `U3.5`.
    pub fn child(&mut self, address: &str) -> Result<Child, String> {
        let _turn = self.turn()?;
        self.engine.child(address)
    }
    /// What an edit that places something would place, as it looks after the flips and turns that follow it.
    pub fn ghost(&mut self, edits: &[Edit]) -> Result<Vec<Item>, String> {
        let _turn = agents::person();
        self.engine.ghost(edits)
    }
    /// Which unit of which part a symbol is.
    pub fn unit_of(&self, id: u64) -> Result<Unit, String> {
        let _turn = agents::person();
        self.engine.unit_of(id)
    }
    /// What a net class would know the net of an item by. A bus is all of its nets.
    pub fn class_net(&mut self, id: u64) -> Result<Option<String>, String> {
        let _turn = agents::person();
        self.engine.class_net(id)
    }
    /// The nets of the board, or of the whole project of a schematic.
    pub fn all_nets(&mut self) -> Result<Vec<String>, String> {
        let _turn = agents::person();
        self.engine.all_nets()
    }
    /// The pins of all symbols on the sheet, with the label that each has to itself.
    pub fn swappable(&mut self) -> Result<std::sync::Arc<Vec<Swappable>>, String> {
        let _turn = agents::person();
        self.engine.swappable()
    }
    /// The pins of the sheets on this one, each by the number it is selected by.
    pub fn sheet_pin_spots(&mut self) -> Result<Vec<(u64, PinSpot)>, String> {
        let _turn = agents::person();
        self.engine.sheet_pin_spots()
    }
    /// What an edit of whole items takes when these are chosen on a sheet, some of which may be pins.
    pub fn in_place_of_pins(&self, ids: &[u64]) -> Result<Vec<u64>, String> {
        self.engine.in_place_of_pins(ids)
    }
    /// The name of a sheet's pin as the file has it.
    pub fn pin_name(&self, id: u64) -> Result<String, String> {
        self.engine.pin_name(id)
    }
    /// The item that a piece belongs to, or the item itself.
    pub fn owner(&self, id: u64) -> Result<u64, String> {
        self.engine.owner(id)
    }
    /// The ends on a sheet that nothing is connected to, where a click starts a wire.
    pub fn free_ends(&mut self) -> Result<Vec<LooseEnd>, String> {
        let _turn = self.turn()?;
        self.engine.free_ends()
    }
    /// The labels that change places when these units of a part exchange theirs.
    pub fn unit_labels(&mut self, ids: &[u64]) -> Result<Vec<Vec<u64>>, String> {
        let _turn = agents::person();
        self.engine.unit_labels(ids)
    }
    /// The nets in a bus as its sheet names them, and the point of it nearest to `near`.
    pub fn bus_nets(&mut self, id: u64, near: XY) -> Result<(XY, Vec<String>), String> {
        let _turn = agents::person();
        self.engine.bus_nets(id, near)
    }
    /// What a setting of a schematic's item can be, when it is one of a few.
    pub fn sheet_choices(&self, id: u64, key: &str, now: &str) -> Vec<String> {
        let _turn = agents::person();
        self.engine.sheet_choices(id, key, now)
    }
    pub fn uuid(&self, id: u64) -> Result<String, String> {
        self.engine.uuid(id)
    }
    /// The document for this thread alone, up to date with what agents did. Hold it for as long as
    /// the answer to one call matters to the next.
    pub fn turn(&mut self) -> Result<agents::Turn, String> {
        let turn = agents::person();
        self.follow_name();
        if self.behind()? {
            let from = self.engine.revision();
            self.engine.refresh()?;
            let changes = self.engine.since(from)?;
            let unsaved = self.engine.unsaved()?;
            self.took(changes, unsaved);
        } else if self.served() && self.saved.dirty(self.engine.revision()) && !self.engine.unsaved()? {
            // An agent saved it.
            self.saved = SavePoint::at(self.engine.revision());
        }
        Ok(turn)
    }
    /// Items are changed by UUID, so only an edit that looks at what is under a point needs to
    /// catch up first.
    fn turn_for(&mut self, edit: &Edit) -> Result<agents::Turn, String> {
        match edit {
            Edit::Move { .. } | Edit::Rotate { .. } | Edit::Delete { .. } | Edit::SetProperty { .. } => Ok(agents::person()),
            _ => self.turn(),
        }
    }
    /// The document for this thread alone, as it was last read. `None` when someone else has it.
    pub fn turn_now(&self) -> Option<agents::Turn> {
        agents::person_now()
    }
    /// Whether agents have changed it since it was read.
    pub fn behind(&mut self) -> Result<bool, String> {
        if !self.served() {
            return Ok(false);
        }
        let _turn = agents::person();
        Ok(self.engine.current()? != self.engine.revision())
    }
    /// To catch up on another thread: `reader().read()` there, then `install` here.
    pub fn reader(&self) -> Reader {
        self.engine.reader()
    }
    pub fn install(&mut self, reader: Reader) {
        self.follow_name();
        if let Some((changes, unsaved)) = self.engine.install(reader) {
            self.took(changes, unsaved);
        }
    }
    fn track_log(&mut self, changes: &[Change], revision: u64) {
        if changes.last().map(|c| c.revision) != Some(revision) {
            // Blood reports an empty log for a gap beyond its 4096-event
            // window. Old step IDs can no longer be matched to this stack.
            if self.saved.observed != revision {
                self.steps = steps::Steps::default();
                self.saved.unreachable = true;
            }
            return;
        }
        for c in changes {
            self.track_change(c);
        }
    }

    fn track_change(&mut self, c: &Change) {
        self.saved.record(c.revision, c.replay_of);
        if c.redo_cleared {
            self.steps.clear_redo();
        }
        if c.actor.is_empty() {
            if c.undo {
                self.steps.replay(c.redo, c.replay_of, c.revision);
            } else {
                self.steps.edit(c.revision);
            }
        }
    }

    fn took(&mut self, changes: Vec<Change>, unsaved: bool) {
        let revision = self.engine.revision();
        self.track_log(&changes, revision);
        if !unsaved {
            self.saved = SavePoint::at(revision);
        }
        if !self.engine.has_redo() {
            self.steps.clear_redo();
        }
        self.news.extend(changes);
    }
    /// Whether it can change other than here: agents may be editing it through the KiCad API, or it has more views.
    pub fn served(&self) -> bool {
        self.place.shared.load(Ordering::Relaxed) || agents::attached(self.engine.handle())
    }
    /// Whether the file is no longer the one read or written here.
    pub fn written_elsewhere(&self) -> bool {
        Stamp::of(&self.place.path()) != self.saved_stamp()
    }
    fn saved_stamp(&self) -> Option<Stamp> {
        agents::saved_stamp(self.engine.handle()).or(self.stamp)
    }
    /// Whether agents are kept out because the file changed on disk.
    pub fn changed_on_disk(&self) -> bool {
        agents::changed_on_disk(self.engine.handle())
    }
    /// Stop agents from editing it, before it is closed. Not while another view shows it.
    pub fn withdraw(&mut self) {
        if self.engine.views() < 2 {
            agents::withdraw(self.engine.handle());
        }
        self.engine.give_up();
    }
    /// Claims made through the KiCad API, and the copies of those made here.
    pub fn claims(&self) -> Vec<agents::Claim> {
        agents::claims(self.engine.handle())
    }
    pub fn forget_claims(&self, tokens: &[u64]) {
        agents::forget(self.engine.handle(), tokens);
    }
    pub fn take_news(&mut self) -> Vec<Change> {
        std::mem::take(&mut self.news)
    }
    pub fn take_displaced(&mut self) -> Vec<String> {
        std::mem::take(&mut self.displaced)
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn revision(&self) -> u64 {
        self.engine.revision()
    }
    /// Areas are [left, top, right, bottom] in mm. Only local human input
    /// should use None, which asks Blood to take over overlapping claims.
    pub fn claim(
        &mut self,
        actor: Option<&str>,
        ids: &[u64],
        areas: &[[f64; 4]],
        ttl_ms: u64,
    ) -> Result<u64, String> {
        let _turn = agents::person();
        self.engine
            .claim(Actor::from_optional(actor)?, ids, areas, ttl_ms)
    }
    pub fn heartbeat(
        &mut self,
        actor: Option<&str>,
        token: u64,
        ttl_ms: u64,
    ) -> Result<(), String> {
        let _turn = agents::person();
        self.engine
            .heartbeat(Actor::from_optional(actor)?.blood_id(), token, ttl_ms)
    }
    pub fn release(&mut self, actor: Option<&str>, token: u64) -> Result<(), String> {
        let _turn = agents::person();
        self.engine
            .release(Actor::from_optional(actor)?.blood_id(), token)
    }
    /// The event page keeps Blood's native UUIDs and nanometres.
    pub fn changes(&mut self, since: u64, limit: u32) -> Result<Value, String> {
        let _turn = agents::person();
        self.engine.changes(since, limit)
    }
    pub fn conflict(&mut self, actor: Option<&str>) -> Result<Value, String> {
        let _turn = agents::person();
        self.engine
            .conflict(Actor::from_optional(actor)?.blood_id())
    }
    pub fn notices(&mut self, actor: Option<&str>, clear: bool) -> Result<Value, String> {
        let _turn = agents::person();
        self.engine
            .notices(Actor::from_optional(actor)?.blood_id(), clear)
    }
    pub fn hold(&mut self, id: u64, on: bool) -> Result<(), String> {
        let _turn = agents::person();
        self.engine.hold(id, on)
    }
    pub fn zone_query(&mut self, input: &Value) -> Result<Value, String> {
        let _turn = self.turn()?;
        let reply = self.engine.zone_read("QueryNetPoursAndIslands", input)?;
        serde_json::from_str(&reply).map_err(|e| format!("Invalid Blood zone records: {e}"))
    }
    /// Returns one preview S-expression without touching the document.
    pub fn zone_patch(&mut self, input: &Value) -> Result<String, String> {
        let _turn = self.turn()?;
        self.engine.zone_read("zone.patch", input)
    }
    /// Commit contours already validated for electrical clearance and connectivity.
    /// None is reserved for the local user. IPC must supply the originating actor.
    pub fn commit_zones(
        &mut self,
        actor: Option<&str>,
        base_seq: u64,
        replacements: &[Value],
    ) -> Result<(), String> {
        let who = match actor {
            Some(id) => Actor::agent(id)?,
            None => Actor::Person,
        };
        if replacements.is_empty() {
            return Err("No zone replacements".into());
        }
        self.mutate(who, Step::Edit, |engine, id| {
            engine.commit_zones(id, base_seq, replacements)
        })
    }
    /// Eviction must fail closed even if the cached save point looks clean.
    pub(crate) fn clean_for_release(&mut self) -> bool {
        let Ok(_turn) = self.turn() else { return false };
        matches!(self.engine.unsaved(), Ok(false)) && !self.dirty()
    }

    pub fn dirty(&mut self) -> bool {
        if self.served() {
            let _turn = agents::person();
            if self.behind().unwrap_or(true) {
                return true;
            }
            // Also when an agent saved it.
            if !self.engine.unsaved().unwrap_or(true) {
                return false;
            }
        }
        self.saved.dirty(self.engine.revision())
    }
    /// Render the current in-memory revision, including unsaved edits by every
    /// actor. A snapshot never advances the save point or changes the path.
    pub fn text(&mut self) -> Result<String, String> {
        let _turn = self.turn()?;
        decode_snapshot(self.engine.render()?)
    }
    pub fn save(&mut self) -> Result<(), String> {
        let _turn = agents::person();
        self.follow_name();
        self.save_as(&self.path.clone())
    }
    pub fn save_as(&mut self, path: &Path) -> Result<(), String> {
        let _turn = self.turn()?;
        if self.path.extension() != path.extension() {
            return Err("Save As requires the original KiCad file type".into());
        }
        let same_file = path == self.path || fs::canonicalize(path).is_ok_and(|p| {
            fs::canonicalize(&self.path).is_ok_and(|original| p == original)
        });
        let expected = if same_file {
            Some(self.saved_stamp().ok_or("Cannot verify the original file. Use Save As.")?)
        } else {
            None
        };
        // An agent may hold a chart. That must not keep the rest from being saved.
        let _ = self.mutate(Actor::Person, Step::Edit, |engine, id| engine.write_charts(id));
        let text = self.text()?;
        let stamp = write_checked(path, text.as_bytes(), expected).map_err(|e| format!("Saving {}: {e}", path.display()))?;
        self.engine.mark_saved()?;
        agents::saved(self.engine.handle(), path, stamp);
        self.stamp = stamp;
        self.path = path.to_owned();
        *self.place.path() = path.to_owned();
        self.place.saved.store(self.engine.revision(), Ordering::Relaxed);
        self.saved = SavePoint::at(self.engine.revision());
        Ok(())
    }
    /// Show a sheet as it is in this project and place: a sheet used more than once has other
    /// references in each. `path` is the full one, from the root's UUID on. True when the scene has to be read again.
    /// Draws again with what the project file says now.
    pub fn reread_project(&mut self) -> Result<(), String> {
        let _turn = agents::person();
        self.engine.reread_project()
    }
    pub fn show_copy(&mut self, project: &str, path: &str) -> Result<bool, String> {
        let _turn = self.turn()?;
        self.engine.show_copy(project, path)
    }
    /// The project and the path of the copy of the sheet that is shown.
    pub fn shown_copy(&self) -> Option<(String, String)> {
        self.engine.shown_copy()
    }
    /// The net of every wire, junction and label of the copy shown, by uuid. A bus goes by its own name.
    pub fn item_nets(&mut self) -> Result<Vec<(String, String)>, String> {
        let _turn = self.turn()?;
        self.engine.item_nets()
    }
    pub(crate) fn field_revision(&mut self) -> Result<u64, String> {
        let _turn = self.turn()?;
        self.engine.current()
    }
    pub(crate) fn remote_keys(&self) -> BTreeSet<String> {
        self.engine.remote_keys()
    }
    pub(crate) fn show_remote(&mut self, fields: HashMap<String, String>) -> Result<bool, String> {
        let _turn = self.turn()?;
        self.engine.show_remote(fields)
    }
    /// Tells the texts of a sheet what page it is and where. True when the scene has to be read again.
    pub fn show_place(&mut self, place: Place) -> Result<bool, String> {
        let _turn = self.turn()?;
        self.engine.show_place(place)
    }
    /// A number that changes when a sheet symbol of a schematic does.
    pub fn sheets_mark(&self) -> u64 {
        self.engine.sheets_mark()
    }
    /// Live in-memory `(symbol_count, wire_count)` for a schematic document.
    pub fn symbol_and_wire_counts(&self) -> (usize, usize) {
        self.engine.symbol_and_wire_counts()
    }
    /// Gives the wires of a schematic the colours of their net classes as they are now. True when
    /// the scene has to be read again.
    pub fn show_classes(&mut self) -> Result<bool, String> {
        let _turn = self.turn()?;
        self.engine.show_classes()
    }
    /// Whether a `reader` has to work out the net class colours of a schematic again.
    pub fn classes_stale(&self) -> bool {
        self.engine.classes_stale()
    }
    /// Whether such a reader changed the drawing since this was last asked.
    pub fn take_redrawn(&mut self) -> bool {
        self.engine.take_redrawn()
    }
    pub fn scene(&mut self) -> Result<Scene, String> {
        self.engine.scene()
    }
    pub fn hit(&mut self, at: XY, tolerance_mm: f64) -> Result<Option<u64>, String> {
        let _turn = self.turn()?;
        if !at.into_iter().all(f64::is_finite) || !tolerance_mm.is_finite() || tolerance_mm < 0. {
            return Err("Invalid hit-test coordinates or tolerance".into());
        }
        self.engine.hit(at, tolerance_mm)
    }
    /// What is under the cursor among what `scene` shows.
    pub fn hit_seen(&mut self, at: XY, tolerance_mm: f64, scene: &Scene) -> Result<Option<u64>, String> {
        let _turn = self.turn()?;
        if !at.into_iter().all(f64::is_finite) || !tolerance_mm.is_finite() || tolerance_mm < 0. {
            return Err("Invalid hit-test coordinates or tolerance".into());
        }
        self.engine.hit_seen(at, tolerance_mm, scene)
    }
    /// All that is under the cursor among what `scene` shows, the likeliest first.
    pub fn hits_seen(&mut self, at: XY, tolerance_mm: f64, scene: &Scene) -> Result<Vec<u64>, String> {
        let _turn = self.turn()?;
        if !at.into_iter().all(f64::is_finite) || !tolerance_mm.is_finite() || tolerance_mm < 0. {
            return Err("Invalid hit-test coordinates or tolerance".into());
        }
        self.engine.hits_seen(at, tolerance_mm, scene)
    }
    /// Every net of a board: its class, its parts and its length.
    pub fn net_rows(&mut self) -> Result<Vec<NetRow>, String> {
        let _turn = agents::person();
        self.engine.net_rows(&self.path)
    }
    /// The nets of the last read board that still miss connections.
    pub fn unrouted(&mut self) -> Result<Vec<Unrouted>, String> {
        self.engine.unrouted()
    }
    pub fn loose(&mut self, ids: &[u64]) -> Result<Vec<Loose>, String> {
        self.engine.loose(ids)
    }
    pub fn targets(&mut self, net: &str, from: XY) -> Result<Vec<XY>, String> {
        Ok(self.route_targets(net, from)?.into_iter().map(|p| p.at).collect())
    }
    pub(crate) fn route_targets(&mut self, net: &str, from: XY) -> Result<Vec<RouteTarget>, String> {
        self.engine.targets(net, from)
    }
    /// Only electrical anchors and admissible copper terminate a route.
    pub fn connects(&mut self, at: XY) -> Result<bool, String> {
        let _turn = self.turn()?;
        if !at.into_iter().all(f64::is_finite) {
            return Err("Invalid connection coordinates".into());
        }
        self.engine.connects(at)
    }
    /// Return the selection-filter kind and the item's lock state.
    pub fn kind(&mut self, id: u64) -> Result<(String, bool), String> {
        let _turn = agents::person();
        let (kind, locked) = self.engine.kind(id)?;
        let kind = match kind.as_str() {
            "segment" => "track".to_owned(),
            "gr_text" => "text".to_owned(),
            _ => kind,
        };
        Ok((kind, locked))
    }
    /// Net name and number of pads, including nets with no assigned pads.
    pub fn nets(&mut self) -> Result<Vec<(String, usize)>, String> {
        let _turn = agents::person();
        self.engine.nets()
    }
    /// Where the pads of these parts are, by the part's reference and the pad's net.
    pub fn pads_of(&mut self, parts: &BTreeSet<String>) -> Result<HashMap<(String, String), Vec<XY>>, String> {
        let _turn = agents::person();
        self.engine.pads_of(parts)
    }
    pub fn net_items(&mut self, name: &str) -> Result<Vec<u64>, String> {
        let _turn = agents::person();
        self.engine.net_items(name)
    }
    fn mutate<T>(
        &mut self,
        actor: Actor<'_>,
        step: Step,
        f: impl Fn(&mut dyn Session, &str) -> Result<T, String>,
    ) -> Result<T, String> {
        let _turn = agents::person();
        let before = self.engine.revision();
        let id = actor.blood_id();
        let mut result = f(self.engine.as_mut(), id);
        if actor == Actor::Person {
            // The person is never locked out. Each round ends one claim.
            for _ in 0..64 {
                if !result.as_ref().is_err_and(|e| e.ends_with(CLAIMED)) {
                    break;
                }
                self.displaced.push(self.engine.take_over()?);
                result = f(self.engine.as_mut(), id);
            }
        }
        let result = result?;
        let revision = self.engine.revision();
        if revision != before {
            if self.served() || revision != before + 1 || !matches!(step, Step::Edit) {
                let mut changes = self.engine.since(before)?;
                if let Some(c) = changes.last_mut() {
                    // Older libraries lack direction but the requested final
                    // operation is known even there.
                    if c.revision == revision && c.undo && c.replay_of == 0 {
                        c.redo = matches!(step, Step::Redo);
                    }
                }
                self.track_log(&changes, revision);
                changes.retain(|c| c.revision < revision);
                self.news.extend(changes);
            } else {
                self.saved.record(revision, 0);
                if actor == Actor::Person {
                    self.steps.edit(revision);
                }
            }
        }
        if !self.engine.has_redo() {
            self.steps.clear_redo();
        }
        agents::ring();
        Ok(result)
    }

    /// Every item of a board, those of footprints left out.
    /// The copper and what touches what, for cleaning it up.
    pub fn drawings(&mut self) -> Result<tidy_drawings::Drawings, String> {
        let _turn = self.turn()?;
        self.engine.drawings()
    }
    /// The board, to be counted without keeping the document busy.
    pub fn counting(&mut self) -> Result<statistics::Counting, String> {
        let _turn = self.turn()?;
        let path = self.path.clone();
        self.engine.counting(&path)
    }
    pub fn copper(&mut self) -> Result<cleanup::Copper, String> {
        let _turn = self.turn()?;
        self.engine.all_copper_pieces()
    }
    /// The pads of a footprint, in the order of the file, and whether it is on the back.
    pub fn looks(&mut self, id: u64) -> Result<(Vec<pads::Look>, bool), String> {
        let _turn = self.turn()?;
        self.engine.looks(id)
    }
    /// The footprint whose pad is here, and which of its pads it is. One on `layer` comes first.
    pub fn pad_at(&mut self, at: XY, tolerance: f64, layer: &str) -> Result<Option<(u64, usize)>, String> {
        let _turn = self.turn()?;
        self.engine.pad_at(at, tolerance, layer)
    }
    /// The pads and vias that can have teardrops.
    pub fn drop_sites(&mut self) -> Result<Vec<teardrops::Site>, String> {
        let _turn = self.turn()?;
        self.engine.drop_sites()
    }
    pub fn lines(&mut self) -> Result<Vec<Line>, String> {
        let _turn = self.turn()?;
        self.engine.lines()
    }
    /// Where these items are, and all footprints when `parts`.
    pub fn spots(&mut self, ids: &[u64], parts: bool) -> Result<Vec<Spot>, String> {
        let _turn = self.turn()?;
        self.engine.spots(ids, parts)
    }
    /// How many corners this would make, and how many do not fit.
    pub fn corners(&mut self, ids: &[u64], how: crate::editors::tools::Corner) -> Result<Tally, String> {
        let _turn = self.turn()?;
        self.engine.corners(ids, how)
    }
    /// How many of these would be left as they are.
    pub fn mending(&mut self, ids: &[u64], how: crate::editors::tools::Mend) -> Result<usize, String> {
        let _turn = self.turn()?;
        self.engine.mending(ids, how)
    }
    /// These with the rest of every microvia stack that one of them belongs to.
    /// The footprint of a chosen pad, and which of its pads it is.
    pub fn pad_place(&self, id: u64) -> Result<(u64, usize), String> {
        self.engine.pad_place(id)
    }
    pub fn whole_stacks(&mut self, ids: &[u64]) -> Result<Vec<u64>, String> {
        let _turn = self.turn()?;
        self.engine.whole_stacks(ids)
    }
    /// The microvia stack that these belong to.
    pub fn stack_at(&mut self, ids: &[u64]) -> Result<Option<via_stacks::Placed>, String> {
        let _turn = self.turn()?;
        self.engine.stack_at(ids)
    }
    /// What a stack put down at `at`, or on the grid at `grid`, starts on. `stack_fits` goes by its net's rules.
    pub fn stack_footing(&mut self, stack: &Stack, at: XY, grid: XY, reach: f64) -> Result<via_stacks::Footing, String> {
        let _turn = agents::person();
        self.engine.stack_footing(stack, at, grid, reach)
    }
    /// Whether the first `steps` vias of a stack have room, and the tracks between them.
    pub fn stack_fits(&mut self, net: &str, stack: &Stack, steps: usize) -> Result<bool, String> {
        let _turn = agents::person();
        self.engine.stack_fits(net, stack, steps)
    }
    /// What an outset can go around: a drawing, or the pads of a footprint with their numbers.
    pub fn outset_sources(&mut self, id: u64) -> Result<Vec<(String, outset::Source)>, String> {
        let _turn = self.turn()?;
        self.engine.outset_sources(id)
    }
    /// The ends of these wires, buses or drawn lines of a sheet.
    pub fn wires(&mut self, ids: &[u64]) -> Result<Vec<[XY; 2]>, String> {
        let _turn = self.turn()?;
        self.engine.wires(ids)
    }
    /// The labels that lie on these wires and buses and are not locked: which, on which of them, where.
    pub fn wire_labels(&mut self, ids: &[u64]) -> Result<Vec<(u64, usize, XY)>, String> {
        let _turn = self.turn()?;
        self.engine.wire_labels(ids)
    }
    /// Which of these zones can become one.
    pub fn merging(&mut self, ids: &[u64]) -> Result<Merging, String> {
        let _turn = self.turn()?;
        self.engine.merging(ids)
    }
    pub fn zones(&mut self) -> Result<Vec<ZoneLine>, String> {
        let _turn = self.turn()?;
        self.engine.zones()
    }
    /// Take hold of a track, a via or several tracks at `at`, for `drag_lead`. `None` for anything else.
    pub fn hold_track(&mut self, ids: &[u64], at: XY, free: bool, alone: bool) -> Result<Option<Held>, String> {
        let _turn = self.turn()?;
        self.engine.hold_track(ids, at, free, alone)
    }
    /// The same for footprints, or for vias, tracks and footprints together.
    pub fn hold_block(&mut self, ids: &[u64], at: XY) -> Result<Option<Held>, String> {
        let _turn = self.turn()?;
        self.engine.hold_block(ids, at)
    }
    pub fn drag_lead(&mut self, held: &Held, to: XY, way: Way) -> Result<Dragged, String> {
        let _turn = self.turn()?;
        self.engine.drag_lead(held, to, way)
    }
    /// What comes along when these are dragged on a sheet.
    pub fn pulled(&mut self, ids: &[u64]) -> Result<Pulled, String> {
        let _turn = self.turn()?;
        self.engine.pulled(ids)
    }
    /// What these turn about, or mirror at.
    pub fn pivot(&mut self, ids: &[u64], turn: bool) -> Result<Pivot, String> {
        let _turn = self.turn()?;
        self.engine.pivot(ids, turn)
    }
    /// The one angle that these stand at together, first chosen first.
    pub fn orientation(&mut self, ids: &[u64]) -> Result<f64, String> {
        let _turn = self.turn()?;
        self.engine.orientation(ids)
    }
    /// The points of a zone or a drawing. None for what has none to take hold of.
    pub fn figure(&mut self, id: u64) -> Result<Option<Drawn>, String> {
        let _turn = self.turn()?;
        self.engine.figure(id)
    }
    /// For each pad, track and via of these, the footprint that its shortest open connection leads to.
    pub fn nearest_open(&mut self, ids: &[u64]) -> Result<Vec<u64>, String> {
        let _turn = self.turn()?;
        self.engine.nearest_open(ids)
    }
    /// The footprints at the other end of the ratsnest from these.
    pub fn facing(&mut self, ids: &[u64]) -> Result<Vec<u64>, String> {
        let _turn = self.turn()?;
        self.engine.facing(ids)
    }
    /// What the net classes ask of these nets.
    pub fn net_sizes(&mut self, nets: std::collections::BTreeSet<String>) -> Result<std::collections::HashMap<String, NetSizes>, String> {
        let _turn = self.turn()?;
        self.engine.net_sizes(&self.path, nets)
    }
    /// Skip hits that belong to no group, such as a track over a pad.
    pub(crate) fn group_member_at(&mut self, at: XY, tolerance: f64, scene: &Scene) -> Result<Option<u64>, String> {
        let _turn = self.turn()?;
        self.engine.group_member_at(at, tolerance, scene)
    }
    /// The smallest enclosing PCB group and all its non-group members.
    /// With expand set, selecting all members steps out to the next parent.
    pub fn parent_group(&mut self, ids: &[u64], expand: bool) -> Result<Option<(u64, Vec<u64>)>, String> {
        let _turn = self.turn()?;
        self.engine.parent_group(ids, expand)
    }
    /// The tracks and vias joined to these items: up to the next junction, pad or whatever adds
    /// something, or exactly `reach` far.
    pub fn connection(&mut self, ids: &[u64], reach: Option<Reach>) -> Result<Vec<u64>, String> {
        let _turn = self.turn()?;
        self.engine.connection(ids, reach)
    }
    /// The items as text for the clipboard. On a board `from` is the place they are held by.
    pub fn copy_out(&mut self, ids: &[u64], from: XY) -> Result<String, String> {
        let _turn = self.turn()?;
        self.engine.copy_out(ids, from)
    }
    /// What the texts among the items say, as they are shown: a line for each.
    pub fn said(&mut self, ids: &[u64]) -> Result<String, String> {
        let _turn = self.turn()?;
        self.engine.said(ids)
    }
    pub fn apply(&mut self, edit: &Edit) -> Result<Vec<u64>, String> {
        let _turn = self.turn_for(edit)?;
        self.mutate(Actor::Person, Step::Edit, |engine, id| {
            engine.apply(id, edit)
        })
    }
    /// A board's `general`, `layers` or `setup`, as it is now.
    pub fn section(&self, name: &str) -> Result<crate::editors::sexpr::Sexpr, String> {
        let _turn = agents::person();
        self.engine.section(name)
    }
    /// A clipboard with a new `drill_map`, `drill_chart` or `stackup_table`, and the layer it is for.
    pub fn new_drawing(&mut self, kind: &str, layer: &str) -> Result<(String, String), String> {
        let _turn = self.turn()?;
        self.engine.new_drawing(kind, layer)
    }
    /// Replace some of those sections in one undo step.
    pub fn put_sections(&mut self, label: &str, sections: &[crate::editors::sexpr::Sexpr]) -> Result<(), String> {
        self.mutate(Actor::Person, Step::Edit, |engine, id| engine.put_sections(id, label, sections))
    }
    pub fn undo(&mut self) -> Result<(), String> {
        self.mutate(Actor::Person, Step::Undo, |engine, id| engine.undo(id))
    }
    pub fn redo(&mut self) -> Result<(), String> {
        self.mutate(Actor::Person, Step::Redo, |engine, id| engine.redo(id))
    }
    pub fn apply_actor(&mut self, actor: &str, edit: &Edit) -> Result<Vec<u64>, String> {
        let _turn = self.turn_for(edit)?;
        self.mutate(Actor::agent(actor)?, Step::Edit, |engine, id| {
            engine.apply(id, edit)
        })
    }
    pub fn undo_actor(&mut self, actor: &str) -> Result<(), String> {
        self.mutate(Actor::agent(actor)?, Step::Undo, |engine, id| {
            engine.undo(id)
        })
    }
    pub fn redo_actor(&mut self, actor: &str) -> Result<(), String> {
        self.mutate(Actor::agent(actor)?, Step::Redo, |engine, id| {
            engine.redo(id)
        })
    }
    pub fn layers(&mut self) -> Result<Vec<LayerInfo>, String> {
        self.engine.layers()
    }
    pub fn properties(&mut self, id: u64) -> Result<Properties, String> {
        let _turn = agents::person();
        self.engine.properties(id)
    }
    /// What could be edited of a board's item if these properties were set, one after the other. Nothing changes.
    pub fn tried(&mut self, id: u64, changes: &[(String, String)]) -> Result<Properties, String> {
        let _turn = agents::person();
        self.engine.tried(id, changes)
    }
    pub fn check(&mut self) -> Result<Vec<Marker>, String> {
        let report = self.start_check()?.run()?;
        self.markers(&report)
    }
}

pub mod agents;
mod annotate;
pub mod steps;
mod blood;
pub use blood::{BackKind, BackLine, BackOptions, SchematicUpdate, plan_back_annotation, BoardUpdate, UpdateKind, UpdateLine, UpdateOptions, FootprintLine, FootprintPlan, Placed, Shelf, Taking, PadChanges, Child, FILL_STALE, Fill, Filled, Reader, length, Loose, NetRow, RouteTarget, Unrouted};
mod checks;
pub(crate) mod drawing_import;
pub use annotate::{Annotation, Numbering};
use blood::open_session;
pub use blood::clipboard::{Glimpse, counted_clip, glimpse, glimpse_after, is_symbol_clip};
pub use blood::arrange::Spot;
pub use blood::on_pins::{PinSpot, leads};
pub use blood::{loose_ends::LooseEnd, pin_swaps::Swappable};
pub(crate) use blood::renew;
pub use blood::bulk::{Class, Line, NetSizes};
pub(crate) use blood::look::{dashes, picked, symbol_hatch};
pub(crate) use blood::sheet_settings::{color as read_color, color_name};
pub(crate) use blood::cleanup;
pub use blood::{outset, pads, statistics, teardrops, via_stacks};
pub(crate) use blood::look::pattern as net_pattern;
/// The nets that a bus of this name has by itself, without aliases.
pub(crate) fn bus_members(name: &str) -> Vec<String> {
    blood::sheet_nets::members(name, &HashMap::new())
}
pub(crate) use blood::tidy_drawings;
pub use blood::corner_cuts::Tally;
pub(crate) use blood::pictures::clipping as picture_clip;
pub(crate) use blood::plates::choices as plate_choices;
pub use blood::zone_shapes::Merging;
pub use blood::connection::Reach;
pub use blood::dimensions::Dimension;
pub use blood::units::{Unit, placed_units};
pub(crate) use blood::unit_letter;
pub(crate) use blood::dimensions;
pub(crate) use blood::ellipses;
pub(crate) use blood::corner_cuts::center as arc_center;
pub use blood::figures::{Drawn, ZoneLine};
pub(crate) use blood::figures;
pub(crate) use blood::board_edits::NEW_NET;
pub use blood::pieces::{is_pad, is_piece, is_sheet_field};
pub use blood::pivots::Pivot;
pub(crate) use blood::pivots::clip_angle;
pub use blood::sheet_drag::{Pulled, Swing};
pub use blood::track_drag::{Dragged, Held};
pub(crate) use blood::new_copies;
pub(crate) use blood::{text_vars::{Place, of_part as part_field, expand as expand_text, evaluate as evaluate_text, of_project, plain as net_shown}, clipboard::{part_units, references}, placement::{footprint_files, library_footprints, library_symbols}, back_nets::stacked as stacked_pins, sheet_nets::members, instances::reference_unit};
pub(crate) use checks::root_sheet;
/// Where KiCad keeps its settings.
pub(crate) fn kicad_settings() -> Option<std::path::PathBuf> {
    checks::home().map(|h| h.0)
}
pub use checks::{Check, Report};

#[test]
fn document_can_move_from_worker_to_ui() {
    fn assert_send<T: Send>() {}
    assert_send::<Document>();
}

#[test]
fn ipc_history_cannot_fall_back_to_person() {
    assert_eq!(Actor::Person.blood_id(), "");
    for invalid in ["", " ", "agent\0power", "\n", " agent-rf"] {
        assert!(Actor::agent(invalid).is_err());
    }
    for id in ["agent-power", "agent-rf", "human", "機器"] {
        assert_eq!(Actor::agent(id).unwrap().blood_id(), id);
    }
}

fn decode_snapshot(bytes: Vec<u8>) -> Result<String, String> {
    if bytes.is_empty() {
        return Err("Blood returned an empty document".into());
    }
    String::from_utf8(bytes)
        .map_err(|e| format!("Invalid Blood document encoding: {}", e.utf8_error()))
}

#[test]
fn live_snapshot_preserves_utf8_and_line_endings() {
    let input = "; Ω  元件\r\n(kicad_pcb)\r\n";
    assert_eq!(decode_snapshot(input.as_bytes().to_vec()).unwrap(), input);
    assert!(decode_snapshot(vec![]).is_err());
    assert!(decode_snapshot(vec![0xff]).is_err());
}

#[cfg(test)]
#[path = "engine/views_tests.rs"]
mod views_tests;
