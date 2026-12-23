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

/// Commit a complete Blood writer result in the destination directory. Do not
/// truncate a live design on failed writes, or replace a user's symlink.
pub(crate) fn persist(path: &Path, bytes: &[u8]) -> io::Result<()> {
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
            (fs::canonicalize(path)?, Some(meta.permissions()))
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
        fs::rename(&tmp, &target)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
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
    canvas::{Scene, XY},
    editors::tools::Edit,
};
use std::path::PathBuf;

pub use blood::preview;
use serde_json::Value;

type Properties = Vec<(String, String, bool)>;

/// A document is opened by the background executor and moved to the pane.
/// Mutations require a unique borrow. The save point tracks Blood revisions.
pub struct Document {
    path: PathBuf,
    engine: Box<dyn Session + Send>,
    saved: u64,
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
    fn find(&mut self, address: &str) -> Result<u64, String>;
    fn uuid(&self, id: u64) -> Result<String, String>;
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

    fn mark_saved(&mut self) -> Result<(), String>;
    fn zone_read(&mut self, op: &str, input: &Value) -> Result<String, String>;
    fn commit_zones(
        &mut self,
        actor: &str,
        base_seq: u64,
        replacements: &[Value],
    ) -> Result<(), String>;
    fn revision(&self) -> u64;
    fn render(&mut self) -> Result<Vec<u8>, String>;
    fn scene(&mut self) -> Result<Scene, String>;
    fn hit(&mut self, at: XY, tolerance_mm: f64) -> Result<Option<u64>, String>;
    fn connects(&mut self, at: XY) -> Result<bool, String>;
    fn kind(&mut self, id: u64) -> Result<(String, bool), String>;
    fn nets(&mut self) -> Result<Vec<(String, usize)>, String>;
    fn net_items(&mut self, name: &str) -> Result<Vec<u64>, String>;
    fn apply(&mut self, actor: &str, edit: &Edit) -> Result<Vec<u64>, String>;
    fn undo(&mut self, actor: &str) -> Result<(), String>;
    fn redo(&mut self, actor: &str) -> Result<(), String>;
    fn layers(&mut self) -> Result<Vec<LayerInfo>, String>;
    fn properties(&mut self, id: u64) -> Result<Properties, String>;
}

impl Document {
    pub fn open(path: &Path) -> Result<Self, String> {
        let engine = open_session(path)?;
        Ok(Self {
            path: path.to_owned(),
            saved: engine.revision(),
            engine,
        })
    }
    /// Resolve an editable top-level UUID or an unambiguous reference.
    pub fn find(&mut self, address: &str) -> Result<u64, String> {
        self.engine.find(address)
    }
    pub fn uuid(&self, id: u64) -> Result<String, String> {
        self.engine.uuid(id)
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
        self.engine
            .claim(Actor::from_optional(actor)?, ids, areas, ttl_ms)
    }
    pub fn heartbeat(
        &mut self,
        actor: Option<&str>,
        token: u64,
        ttl_ms: u64,
    ) -> Result<(), String> {
        self.engine
            .heartbeat(Actor::from_optional(actor)?.blood_id(), token, ttl_ms)
    }
    pub fn release(&mut self, actor: Option<&str>, token: u64) -> Result<(), String> {
        self.engine
            .release(Actor::from_optional(actor)?.blood_id(), token)
    }
    /// The event page keeps Blood's native UUIDs and nanometres.
    pub fn changes(&mut self, since: u64, limit: u32) -> Result<Value, String> {
        self.engine.changes(since, limit)
    }
    pub fn conflict(&mut self, actor: Option<&str>) -> Result<Value, String> {
        self.engine
            .conflict(Actor::from_optional(actor)?.blood_id())
    }
    pub fn notices(&mut self, actor: Option<&str>, clear: bool) -> Result<Value, String> {
        self.engine
            .notices(Actor::from_optional(actor)?.blood_id(), clear)
    }
    pub fn hold(&mut self, id: u64, on: bool) -> Result<(), String> {
        self.engine.hold(id, on)
    }
    pub fn zone_query(&mut self, input: &Value) -> Result<Value, String> {
        let reply = self.engine.zone_read("QueryNetPoursAndIslands", input)?;
        serde_json::from_str(&reply).map_err(|e| format!("Invalid Blood zone records: {e}"))
    }
    /// Returns one preview S-expression without touching the document.
    pub fn zone_patch(&mut self, input: &Value) -> Result<String, String> {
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
        self.engine
            .commit_zones(who.blood_id(), base_seq, replacements)
    }
    pub fn dirty(&self) -> bool {
        self.saved != self.engine.revision()
    }
    /// Render the current in-memory revision, including unsaved edits by every
    /// actor. A snapshot never advances the save point or changes the path.
    pub fn text(&mut self) -> Result<String, String> {
        decode_snapshot(self.engine.render()?)
    }
    pub fn save(&mut self) -> Result<(), String> {
        self.save_as(&self.path.clone())
    }
    pub fn save_as(&mut self, path: &Path) -> Result<(), String> {
        if self.path.extension() != path.extension() {
            return Err("Save As requires the original KiCad file type".into());
        }
        let text = self.text()?;
        persist(path, text.as_bytes()).map_err(|e| format!("Saving {}: {e}", path.display()))?;
        self.engine.mark_saved()?;
        self.path = path.to_owned();
        self.saved = self.engine.revision();
        Ok(())
    }
    pub fn scene(&mut self) -> Result<Scene, String> {
        self.engine.scene()
    }
    pub fn hit(&mut self, at: XY, tolerance_mm: f64) -> Result<Option<u64>, String> {
        if !at.into_iter().all(f64::is_finite) || !tolerance_mm.is_finite() || tolerance_mm < 0. {
            return Err("Invalid hit-test coordinates or tolerance".into());
        }
        self.engine.hit(at, tolerance_mm)
    }
    /// Only electrical anchors and admissible copper terminate a route.
    pub fn connects(&mut self, at: XY) -> Result<bool, String> {
        if !at.into_iter().all(f64::is_finite) {
            return Err("Invalid connection coordinates".into());
        }
        self.engine.connects(at)
    }
    /// Return the selection-filter kind and the item's lock state.
    pub fn kind(&mut self, id: u64) -> Result<(String, bool), String> {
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
        self.engine.nets()
    }
    pub fn net_items(&mut self, name: &str) -> Result<Vec<u64>, String> {
        self.engine.net_items(name)
    }
    pub fn apply(&mut self, edit: &Edit) -> Result<Vec<u64>, String> {
        self.engine.apply(Actor::Person.blood_id(), edit)
    }
    pub fn undo(&mut self) -> Result<(), String> {
        self.engine.undo(Actor::Person.blood_id())
    }
    pub fn redo(&mut self) -> Result<(), String> {
        self.engine.redo(Actor::Person.blood_id())
    }
    pub fn apply_actor(&mut self, actor: &str, edit: &Edit) -> Result<Vec<u64>, String> {
        self.engine.apply(Actor::agent(actor)?.blood_id(), edit)
    }
    pub fn undo_actor(&mut self, actor: &str) -> Result<(), String> {
        self.engine.undo(Actor::agent(actor)?.blood_id())
    }
    pub fn redo_actor(&mut self, actor: &str) -> Result<(), String> {
        self.engine.redo(Actor::agent(actor)?.blood_id())
    }
    pub fn layers(&mut self) -> Result<Vec<LayerInfo>, String> {
        self.engine.layers()
    }
    pub fn properties(&mut self, id: u64) -> Result<Properties, String> {
        self.engine.properties(id)
    }
    pub fn check(&mut self) -> Result<Vec<Marker>, String> {
        let report = self.start_check()?.run()?;
        self.markers(&report)
    }
}

mod blood;
mod checks;
pub use checks::{Check, Report};
use blood::open_session;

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
