//! Pouring every zone. Clipping a dense plane takes seconds, so it runs on copies of the board,
//! one per copper layer, and the result comes back to the document as one undoable step.
use super::board_edits::{Batch, fracture};
use super::*;
use crate::editors::sexpr::{Sexpr, atom, list, num, quote};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::{Mutex, atomic::{AtomicBool, AtomicUsize, Ordering}};

/// The refusal when the board is no longer the one that was poured.
pub const STALE: &str = "The board changed while its zones were being filled. Fill them again";

/// A board to be poured, detached from the document it came from.
pub struct Fill {
    text: Vec<u8>,
    layers: Vec<String>,
    revision: u64,
    /// The project's settings and custom rules, which set the clearances.
    project: Option<String>,
    dru: Option<String>,
}
type Pour = Vec<Vec<[i64; 2]>>;
/// Every zone's copper, by UUID and layer.
pub struct Filled {
    revision: u64,
    zones: BTreeMap<String, BTreeMap<usize, Pour>>,
    layers: Vec<String>,
    /// The project's rules were applied to every zone.
    pub ruled: bool,
}

/// A private copy of the board.
struct Copy(u64);
impl Copy {
    fn open(text: &[u8]) -> R<Self> {
        let mut h = 0;
        status("open", unsafe { api().kb_doc_open_bytes(text.as_ptr(), text.len(), &mut h) })?;
        Ok(Self(h))
    }
    /// `room` spares a second computation when the answer fits.
    fn ask(&self, op: &str, input: &Value, room: u64) -> R<Value> {
        let bytes = serde_json::to_vec(input).map_err(|e| e.to_string())?;
        let reply = read(room, |p, n, r| loop {
            let code = unsafe {
                api().kb_doc_engine_dispatch(self.0, op.as_ptr(), op.len(), bytes.as_ptr(), bytes.len(), p, n, r)
            };
            if code != KB_E_BUSY {
                break code;
            }
            // Another worker is reading the same copy.
            std::thread::sleep(std::time::Duration::from_micros(200));
        })?;
        serde_json::from_slice(&reply).map_err(|e| format!("Invalid Blood zone data: {e}"))
    }
}
impl Drop for Copy {
    fn drop(&mut self) {
        unsafe { api().kb_doc_close(self.0) };
    }
}

impl Fill {
    pub fn run(self) -> R<Filled> {
        library()?;
        let text = &self.text;
        let copies = std::thread::scope(|s| {
            let all: Vec<_> = self
                .layers
                .iter()
                .map(|layer| {
                    s.spawn(move || -> R<(Copy, u64, Vec<String>)> {
                        let copy = Copy::open(text)?;
                        let mut info = kicad_ffi_Info::default();
                        status("info", unsafe { api().kb_doc_info(copy.0, &mut info) })?;
                        let rows = copy.ask("QueryNetPoursAndIslands", &json!({ "layer": layer }), 1 << 20)?;
                        let zones = rows.as_array().into_iter().flatten();
                        let zones = zones.filter(|r| r["keepout"] != true);
                        Ok((copy, info.revision, zones.filter_map(|r| Some(r["uuid"].as_str()?.to_owned())).collect()))
                    })
                })
                .collect();
            all.into_iter().map(|t| t.join().map_err(|_| "Filling failed unexpectedly".to_string())?).collect::<R<Vec<_>>>()
        })?;
        let jobs: Vec<(usize, &str)> =
            copies.iter().enumerate().flat_map(|(l, c)| c.2.iter().map(move |z| (l, z.as_str()))).collect();
        if jobs.is_empty() {
            return Err("The board has no copper zones".into());
        }
        let next = AtomicUsize::new(0);
        let ruled = AtomicBool::new(self.project.is_some());
        let zones = Mutex::new(BTreeMap::<String, BTreeMap<usize, Pour>>::new());
        // Leave the person's machine some room.
        let workers = std::thread::available_parallelism().map_or(2, |n| n.get() / 2).clamp(1, 12).min(jobs.len());
        std::thread::scope(|s| {
            let all: Vec<_> = (0..workers)
                .map(|_| {
                    s.spawn(|| -> R<()> {
                        while let Some(&(l, zone)) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                            let (copy, revision, _) = &copies[l];
                            let mut request = json!({ "base_seq": revision, "layer": self.layers[l], "uuids": [zone] });
                            if let Some(project) = &self.project {
                                request["project"] = json!(project);
                            }
                            if let Some(dru) = &self.dru {
                                request["dru"] = json!(dru);
                            }
                            let reply = copy.ask("RefillZones", &request, 8 << 20).map_err(|e| {
                                next.store(jobs.len(), Ordering::Relaxed);
                                format!("{} on {}: {e}", zone, self.layers[l])
                            })?;
                            if reply["rules"] != true {
                                ruled.store(false, Ordering::Relaxed);
                            }
                            let rings: Pour = reply["rings"][0]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .map(|r| r.as_array().into_iter().flatten().filter_map(|p| Some([p["x"].as_i64()?, p["y"].as_i64()?])).collect())
                                .collect();
                            let pour = fracture(rings);
                            zones.lock().unwrap().entry(zone.to_owned()).or_default().insert(l, pour);
                        }
                        Ok(())
                    })
                })
                .collect();
            all.into_iter().try_for_each(|t| t.join().map_err(|_| "Filling failed unexpectedly".to_string())?)
        })?;
        Ok(Filled { revision: self.revision, zones: zones.into_inner().unwrap(), layers: self.layers, ruled: ruled.into_inner() })
    }
}

impl Doc {
    pub(super) fn start_fill(&mut self) -> R<Fill> {
        if self.kind != KB_DOC_BOARD {
            return Err("Only a board has zones".into());
        }
        let layers = self.layers.iter().filter(|l| l.copper).map(|l| l.name.clone()).collect();
        Ok(Fill { text: self.render()?, layers, revision: self.rev, project: None, dru: None })
    }
    pub(super) fn install_fill(&mut self, actor: &str, filled: &Filled) -> R<Vec<u64>> {
        if filled.revision != self.rev {
            return Err(STALE.into());
        }
        let mut batch = Batch::default();
        for (uuid, layers) in &filled.zones {
            // A footprint's own zone is stored with the footprint.
            let Some(t) = uuid_words(uuid).and_then(|k| self.stable.get(&k)).and_then(|id| self.index.get(id)) else {
                continue;
            };
            let old = self.expression(self.items[*t])?;
            if old.key() != "zone" {
                continue;
            }
            let mut n = old.clone();
            n.items_mut().retain(|c| c.key() != "filled_polygon");
            if let Some(fill) = n.get_mut("fill") {
                if fill.arg(0) != "yes" {
                    fill.items_mut().insert(1, atom("yes"));
                }
            }
            // The outline comes first, then the copper, then any custom properties.
            let at = n.items().iter().rposition(|c| c.key() == "polygon").map_or(n.items().len(), |i| i + 1);
            let copper = layers.iter().flat_map(|(l, pour)| pour.iter().map(move |ring| (l, ring))).map(|(l, ring)| {
                let points = ring.iter().map(|p| list("xy", [num(mm(p[0])), num(mm(p[1]))]));
                list("filled_polygon", [list("layer", [quote(&filled.layers[*l])]), list("pts", points)])
            });
            n.items_mut().splice(at..at, copper.collect::<Vec<Sexpr>>());
            if n != old {
                batch.put.push(n);
            }
        }
        if batch.put.is_empty() {
            return Ok(vec![]);
        }
        self.commit_batch(actor, "Fill zones", batch)
    }
}

impl Document {
    /// Pour the zones away from the document: `run` the result on another thread, then `finish_fill`.
    pub fn start_fill(&mut self) -> Result<Fill, String> {
        let _turn = self.turn()?;
        let mut fill = self.engine.start_fill()?;
        let beside = |e| std::fs::read_to_string(self.path.with_extension(e)).ok();
        (fill.project, fill.dru) = (beside("kicad_pro"), beside("kicad_dru"));
        Ok(fill)
    }
    pub fn finish_fill(&mut self, actor: Option<&str>, filled: Filled) -> Result<Vec<u64>, String> {
        let _turn = self.turn()?;
        let who = Actor::from_optional(actor)?;
        self.mutate(who, Step::Edit, |engine, id| engine.install_fill(id, &filled))
    }
}
