//! Pour every layer on one detached board. Install all layers of each zone together
//! in a single undoable edit after checking the live revision.
use super::board_edits::{Batch, fracture, identity};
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
    /// Those of copper first: older engines know only how to fill these.
    layers: Vec<String>,
    copper: usize,
    revision: u64,
    /// The project's settings and custom rules, which set the clearances.
    project: Option<String>,
    dru: Option<String>,
}
#[derive(serde::Deserialize)]
struct BoardFill {
    rules: bool,
    base_seq: u64,
    replacements: Vec<Replacement>,
    /// The text of all the teardrops the board is to have. None when it has none to do with them.
    #[serde(default)]
    drops: Option<Vec<String>>,
    /// Older engines say nothing of these.
    #[serde(default)]
    rings: Vec<Ring>,
}
/// The layers on which a pad or via without its unused ones keeps a ring, as a pour joins it there.
#[derive(serde::Deserialize)]
struct Ring {
    uuid: String,
    layers: Vec<String>,
}
#[derive(serde::Deserialize)]
struct Replacement {
    uuid: String,
    layer: String,
    pours: Vec<Contour>,
}
#[derive(serde::Deserialize)]
struct Contour {
    points: Vec<PointNm>,
    #[serde(default)]
    island: bool,
}
#[derive(serde::Deserialize)]
struct PointNm {
    x: i64,
    y: i64,
}
type Pour = Vec<Contour>;
/// Every zone's copper, by UUID and layer.
pub struct Filled {
    revision: u64,
    zones: BTreeMap<String, BTreeMap<usize, Pour>>,
    layers: Vec<String>,
    pub(super) drops: Option<Vec<String>>,
    /// By the pad's or via's UUID. One that is not here keeps what it has.
    rings: HashMap<(u64, u64), Vec<String>>,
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
        self.query(op, input, room)?.ok_or_else(|| format!("Blood does not support {op}"))
    }

    fn query<T: serde::de::DeserializeOwned>(&self, op: &str, input: &Value, room: u64) -> R<Option<T>> {
        let mut unsupported = false;
        let bytes = serde_json::to_vec(input).map_err(|e| e.to_string())?;
        let reply = read(room, |p, n, r| loop {
            let code = unsafe {
                api().kb_doc_engine_dispatch(self.0, op.as_ptr(), op.len(), bytes.as_ptr(), bytes.len(), p, n, r)
            };
            unsupported = code == KB_E_NOT_FOUND;
            if code != KB_E_BUSY {
                break code;
            }
            // Another worker is reading the same copy.
            std::thread::sleep(std::time::Duration::from_micros(200));
        });
        if unsupported {
            return Ok(None);
        }
        serde_json::from_slice(&reply?).map(Some).map_err(|e| format!("Invalid Blood zone data: {e}"))
    }
}
impl Drop for Copy {
    fn drop(&mut self) {
        unsafe { api().kb_doc_close(self.0) };
    }
}

// Old engines accept an unknown "teardrops" request field and return ordinary
// pours. Installing those would silently leave missing or obsolete copper.
const NEED_DROPS: &str = "Update the Blood engine to rebuild teardrops. No zones were changed";

impl Fill {
    // Only for older libraries. Match pcbnew.teardrops.in_use, including the
    // project-only settings for track ends and T-junctions.
    fn needs_teardrops(&self) -> R<bool> {
        let tracks = self.project.as_deref().and_then(|s| serde_json::from_str(s).ok()).is_some_and(|p| {
            [teardrops::TRACK, teardrops::JUNCTION].iter().any(|&i| teardrops::Style::of_project(&p, i).on)
        });
        let text = String::from_utf8_lossy(&self.text);
        if !tracks && !text.match_indices("teardrop").any(|(i, _)| !text[..i].ends_with("legacy_")) {
            return Ok(false);
        }
        let board = sexpr::parse(&text).map_err(|_| "Cannot check the board for teardrops")?;
        let flag = |n: &Sexpr, key: &str| n.get(key).is_some_and(|f| f.arg(0) != "no")
            || n.items().iter().skip(1).any(|a| a.items().is_empty() && a.text() == key);
        if board.get("general").is_some_and(|g| flag(g, "legacy_teardrops")) {
            return Ok(false);
        }
        if board.all("zone").any(|z| z.get("attr").is_some_and(|a| a.get("teardrop").is_some())) {
            return Ok(board.get("version").and_then(|v| v.num(0)).unwrap_or(0.) >= 20230517.);
        }
        let enabled = |n: &Sexpr| n.get("teardrops").is_some_and(|t| flag(t, "enabled"));
        let sites = tracks || board.all("via").any(enabled)
            || board.all("footprint").chain(board.all("module")).any(|f| f.all("pad").any(enabled));
        Ok(sites)
    }

    pub fn run(self) -> R<Filled> {
        library()?;
        let supported = sections::section_id("teardrops").is_ok();
        if !supported && self.needs_teardrops()? {
            return Err(NEED_DROPS.into());
        }
        if let Some(filled) = self.parallel()? {
            return Ok(filled);
        }
        if supported && self.needs_teardrops()? {
            return Err(NEED_DROPS.into());
        }
        self.legacy()
    }

    fn parallel(&self) -> R<Option<Filled>> {
        let copy = Copy::open(&self.text)?;
        let mut info = kicad_ffi_Info::default();
        status("info", unsafe { api().kb_doc_info(copy.0, &mut info) })?;
        let input = json!({
            "base_seq": info.revision,
            "project": self.project.as_deref().unwrap_or_default(),
            "dru": self.dru.as_deref().unwrap_or_default(),
            "teardrops": true,
        });
        let Some(reply) = copy.query::<BoardFill>("RefillBoard", &input, 8 << 20)? else {
            return Ok(None);
        };
        if reply.base_seq != info.revision {
            return Err(STALE.into());
        }
        self.collect_board(reply).map(Some)
    }

    fn collect_board(&self, reply: BoardFill) -> R<Filled> {
        let mut zones = BTreeMap::<String, BTreeMap<usize, Pour>>::new();
        for Replacement { uuid, layer, pours } in reply.replacements {
            let i = self.layers.iter().position(|l| *l == layer)
                .ok_or_else(|| format!("Unknown zone layer {layer}"))?;
            if uuid_words(&uuid).is_none() || pours.iter().any(|p| p.points.len() < 3) {
                return Err(format!("Invalid zone geometry for {uuid} on {layer}"));
            }
            // RefillBoard has already fractured the polygons, including hole bridges.
            if zones.entry(uuid.clone()).or_default().insert(i, pours).is_some() {
                return Err(format!("Repeated fill for {uuid} on {layer}"));
            }
        }
        if zones.is_empty() && reply.drops.is_none() {
            return Err("The board has no zones".into());
        }
        let mut rings = HashMap::new();
        for Ring { uuid, layers } in reply.rings {
            let id = uuid_words(&uuid).ok_or_else(|| format!("Invalid UUID {uuid} for the rings of a pad or via"))?;
            if let Some(odd) = layers.iter().find(|l| !self.layers[..self.copper].contains(l)) {
                return Err(format!("Unknown layer {odd} for the rings of {uuid}"));
            }
            rings.insert(id, layers);
        }
        Ok(Filled { revision: self.revision, zones, layers: self.layers.clone(), drops: reply.drops, rings, ruled: reply.rules })
    }

    /// Older libraries only expose per-zone rings.
    fn legacy(self) -> R<Filled> {
        let text = &self.text;
        let copies = std::thread::scope(|s| {
            let all: Vec<_> = self
                .layers[..self.copper]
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
            return Err("The board has no zones".into());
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
                            let rings: Vec<Vec<[i64; 2]>> = reply["rings"][0]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .map(|r| r.as_array().into_iter().flatten().filter_map(|p| Some([p["x"].as_i64()?, p["y"].as_i64()?])).collect())
                                .collect();
                            let pour = fracture(rings).into_iter().map(|ring| Contour {
                                points: ring.into_iter().map(|[x, y]| PointNm { x, y }).collect(),
                                island: false,
                            }).collect();
                            zones.lock().unwrap().entry(zone.to_owned()).or_default().insert(l, pour);
                        }
                        Ok(())
                    })
                })
                .collect();
            all.into_iter().try_for_each(|t| t.join().map_err(|_| "Filling failed unexpectedly".to_string())?)
        })?;
        Ok(Filled { revision: self.revision, zones: zones.into_inner().unwrap(), layers: self.layers, drops: None, rings: HashMap::new(), ruled: ruled.into_inner() })
    }
}

// KiCad changed the meaning of polygon edges before it stopped numbering nets.
pub(super) const UNSTROKED_SINCE: i64 = 20250210;
pub(super) const NAMED_NETS_SINCE: i64 = 20251028;

fn before_outline(n: &mut Sexpr, child: Sexpr) {
    let at = n.items().iter().position(|c| matches!(c.key(), "fill" | "polygon" | "filled_polygon"))
        .unwrap_or(n.items().len());
    n.items_mut().insert(at, child);
}

pub(super) fn unstroked(n: &mut Sexpr) {
    let marker = list("filled_areas_thickness", [atom("no")]);
    if n.get("filled_areas_thickness").is_some() {
        n.set(marker);
    } else {
        before_outline(n, marker);
    }
}

fn mark_filled(n: &mut Sexpr) {
    if let Some(fill) = n.get_mut("fill") {
        let fields = fill.items_mut();
        fields.retain(|c| !matches!(c.text().as_str(), "yes" | "no"));
        fields.insert(1, atom("yes"));
    } else {
        before_outline(n, list("fill", [atom("yes")]));
    }
}

fn zone_flags(n: &mut Sexpr, version: i64) {
    let poured = n.get("filled_polygon").is_some() || n.get("fill_segments").is_some();
    if poured {
        mark_filled(n);
    } else if version < UNSTROKED_SINCE {
        // Only empty outlines can change convention without recomputing the copper.
        unstroked(n);
    }
}

/// Gives the pads or the via in `n` their layers. As the engine writes them into a file, those
/// that keep all their copper get no list.
fn put_rings(n: &mut Sexpr, rings: &HashMap<(u64, u64), Vec<String>>) {
    const KEY: &str = "zone_layer_connections";
    if n.key() == "footprint" || n.key() == "module" {
        n.items_mut().iter_mut().filter(|c| c.key() == "pad").for_each(|p| put_rings(p, rings));
        return;
    }
    let Some(layers) = identity(n).and_then(|i| rings.get(&uuid_words(&i.arg(0))?)) else { return };
    if n.get(KEY).is_some() || n.flag("remove_unused_layers") || n.flag("start_end_only") {
        let order: &[&str] = if n.key() == "pad" { &pads::ORDER } else { &padstack::VIA };
        pads::put(n, order, KEY, Some(list(KEY, layers.iter().map(|l| quote(l)))));
    }
}

impl Doc {
    pub(super) fn prepare_zones(&mut self, items: &mut [Sexpr]) -> R<()> {
        let version = self.file_version()?;
        let mut codes = None;
        for n in items.iter_mut().filter(|n| n.key() == "zone") {
            zone_flags(n, version);
            if version >= NAMED_NETS_SINCE || n.get("net").is_some_and(|net| net.num(0).is_some()) {
                continue;
            }
            let name = n.get("net").map(|net| net.arg(0)).unwrap_or_default();
            let code = if name.is_empty() {
                0
            } else {
                if codes.is_none() {
                    let board = sexpr::parse(&decode_snapshot(self.render()?)?).map_err(|e| e.to_string())?;
                    codes = Some(board.all("net").filter_map(|net| Some((net.arg(1), net.arg(0).parse::<u32>().ok()?)))
                        .collect::<BTreeMap<_, _>>());
                }
                *codes.as_ref().unwrap().get(&name).ok_or_else(|| format!("No net {name} on this board"))?
            };
            n.items_mut().retain(|c| !matches!(c.key(), "net" | "net_name"));
            n.items_mut().insert(1, list("net", [atom(&code.to_string())]));
            n.items_mut().insert(2, list("net_name", [quote(&name)]));
        }
        Ok(())
    }

    pub(super) fn start_fill(&mut self) -> R<Fill> {
        if self.kind != KB_DOC_BOARD {
            return Err("Only a board has zones".into());
        }
        let of = |copper: bool| self.layers.iter().filter(move |l| l.copper == copper).map(|l| l.name.clone());
        let (copper, layers) = (of(true).count(), of(true).chain(of(false)).collect());
        Ok(Fill { text: self.render()?, layers, copper, revision: self.rev, project: None, dru: None })
    }
    pub(super) fn install_fill(&mut self, actor: &str, filled: &Filled) -> R<Vec<u64>> {
        if filled.revision != self.rev {
            return Err(STALE.into());
        }
        let legacy = self.file_version()? < UNSTROKED_SINCE;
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
            n.items_mut().retain(|c| !matches!(c.key(), "filled_polygon" | "fill_segments"));
            if legacy {
                unstroked(&mut n);
            }
            mark_filled(&mut n);
            // The outline comes first, then the copper, then any custom properties.
            let at = n.items().iter().rposition(|c| c.key() == "polygon").map_or(n.items().len(), |i| i + 1);
            let copper = layers.iter().flat_map(|(l, pour)| pour.iter().map(move |ring| (l, ring))).map(|(l, ring)| {
                let points = ring.points.iter().map(|p| list("xy", [num(mm(p.x)), num(mm(p.y))]));
                let mut fields = vec![list("layer", [quote(&filled.layers[*l])])];
                if ring.island {
                    fields.push(list("island", [atom("yes")]));
                }
                fields.push(list("pts", points));
                list("filled_polygon", fields)
            });
            n.items_mut().splice(at..at, copper.collect::<Vec<Sexpr>>());
            if n != old {
                batch.put.push(n);
            }
        }
        if !filled.rings.is_empty() {
            // A pad is written with its footprint, and that once.
            let mut owners = std::collections::BTreeSet::new();
            for (i, t) in self.items.iter().enumerate().filter(|(_, t)| filled.rings.contains_key(&(t.uuid_hi, t.uuid_lo))) {
                match t.kind {
                    KB_ITEM_VIA => owners.insert(i),
                    KB_ITEM_PAD if t.parent != KB_NONE => owners.insert(t.parent as usize),
                    _ => false,
                };
            }
            for i in owners {
                let old = self.expression(self.items[i])?;
                let mut n = old.clone();
                put_rings(&mut n, &filled.rings);
                if n != old {
                    batch.put.push(n);
                }
            }
        }
        let mut keys = batch.put.iter().map(|n| identity(n).and_then(|i| uuid_words(&i.arg(0))).ok_or("The item has no UUID")).collect::<Result<Vec<_>, _>>()?;
        if let Some(drops) = &filled.drops {
            self.put_drops(drops, &mut batch, &mut keys)?;
        }
        if batch.put.is_empty() && batch.gone.is_empty() {
            return Ok(vec![]);
        }
        self.commit_keyed(actor, "Fill zones", batch, keys, sections::board_item)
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

#[test]
fn board_fill_groups_layers_but_rejects_duplicate_layer() {
    let fill = Fill {
        text: vec![], layers: vec!["F.Cu".into(), "B.Cu".into()],
        copper: 1, revision: 42, project: None, dru: None,
    };
    let reply = |second: &str| {
        let row = |layer: &str| json!({
            "uuid": "00000000-0000-4000-8000-000000000001", "layer": layer,
            "pours": [{"points": [{"x":1,"y":2},{"x":0,"y":0},{"x":3,"y":1}], "island":true}]
        });
        serde_json::from_value(json!({
            "base_seq":0, "rules":true, "replacements":[row("B.Cu"), row(second)]
        })).unwrap()
    };
    let done = fill.collect_board(reply("F.Cu")).unwrap();
    assert_eq!(done.revision, 42);
    assert_eq!(done.zones.len(), 1);
    let layers = done.zones.values().next().unwrap();
    assert_eq!(layers.len(), 2);
    assert!(layers[&1][0].island);
    assert!(fill.collect_board(reply("B.Cu")).is_err());
    assert!(fill.collect_board(reply("In1.Cu")).is_err());
}

#[test]
fn rings_go_to_the_pads_and_vias_they_are_for() {
    let id = |n: u32| format!("00000000-0000-4000-8000-{n:012}");
    let fill = Fill { text: vec![], layers: ["F.Cu", "In1.Cu", "B.Cu", "F.SilkS"].map(String::from).to_vec(), copper: 3, revision: 1, project: None, dru: None };
    let reply = |rings: Value| serde_json::from_value::<BoardFill>(json!({"base_seq":0, "rules":true, "replacements":[], "drops":[], "rings":rings})).unwrap();
    let rows = json!([{"uuid":id(1), "layers":["In1.Cu"]}, {"uuid":id(2), "layers":[]}, {"uuid":id(4), "layers":["In1.Cu"]}]);
    let rings = fill.collect_board(reply(rows)).unwrap().rings;
    assert!(fill.collect_board(reply(json!([{"uuid":id(1), "layers":["In7.Cu"]}]))).is_err());
    // A zone can lie on silkscreen, a ring cannot.
    assert!(fill.collect_board(reply(json!([{"uuid":id(1), "layers":["F.SilkS"]}]))).is_err());
    let silk = json!({"base_seq":0, "rules":true, "replacements":[{"uuid":id(5), "layer":"F.SilkS", "pours":[]}], "rings":[]});
    assert_eq!(fill.collect_board(serde_json::from_value(silk).unwrap()).unwrap().zones[&id(5)].keys().collect::<Vec<_>>(), [&3]);
    assert!(fill.collect_board(reply(json!([{"uuid":"x", "layers":[]}]))).is_err());
    let after = |text: String| {
        let mut n = sexpr::parse(&text).unwrap();
        put_rings(&mut n, &rings);
        n.compact()
    };
    let via = |n: u32, own: &str| format!("(via (at 1 1) (size 1) (drill 0.5) (layers \"F.Cu\" \"B.Cu\"){own} (net \"A\") (uuid \"{}\"))", id(n));
    let less = " (remove_unused_layers yes) (keep_end_layers yes) (free yes)";
    assert_eq!(after(via(1, less)), via(1, &format!("{less} (zone_layer_connections \"In1.Cu\")")));
    // An empty list clears it, and what is not named stays.
    let kept = format!("{less} (zone_layer_connections \"In1.Cu\")");
    assert_eq!(after(via(2, &kept)), via(2, &format!("{less} (zone_layer_connections)")));
    assert_eq!(after(via(3, &kept)), via(3, &kept));
    assert_eq!(after(via(4, "")), via(4, ""));
    let pads = |a: &str, b: &str| {
        let pad = |n: u32, own: &str| format!("(pad \"{n}\" thru_hole circle (at 0 0) (size 2 2) (drill 1) (layers \"*.Cu\") (remove_unused_layers yes) (keep_end_layers no){own} (net \"A\") (uuid \"{}\"))", id(n));
        format!("(footprint \"F\" (uuid \"{}\") {} {})", id(9), pad(1, a), pad(3, b))
    };
    assert_eq!(after(pads(" (zone_layer_connections)", " (zone_layer_connections \"B.Cu\")")), pads(" (zone_layer_connections \"In1.Cu\")", " (zone_layer_connections \"B.Cu\")"));
}

/// A refill gives the lists that the engine works out, along with the copper, and in one step.
#[test]
#[ignore = "KB_TEST_BOARD with zones and with vias or pads without their unused layers"]
fn rings_and_pours_share_one_undo_step() {
    let mut doc = Document::open(&std::path::PathBuf::from(std::env::var_os("KB_TEST_BOARD").unwrap())).unwrap();
    let before = doc.text().unwrap();
    let fill = doc.start_fill().unwrap().run().unwrap();
    let rings = fill.rings.clone();
    assert!(!rings.is_empty(), "the engine says nothing of rings");
    doc.finish_fill(None, fill).unwrap();
    let text = doc.text().unwrap();
    let board = sexpr::parse(&text).unwrap();
    let all: Vec<_> = board.all("via").chain(board.all("footprint").flat_map(|f| f.all("pad"))).collect();
    let mut seen = 0;
    for n in &all {
        if let Some(layers) = identity(n).and_then(|i| rings.get(&uuid_words(&i.arg(0))?)) {
            let own: Vec<String> = n.get("zone_layer_connections").expect("a list").items()[1..].iter().map(Sexpr::text).collect();
            assert_eq!(&own, layers);
            seen += 1;
        }
    }
    eprintln!("{seen} pads and vias, {} with rings", rings.values().filter(|l| !l.is_empty()).count());
    if let Some(out) = std::env::var_os("KICAD_TEST_OUT") {
        std::fs::write(out, &text).unwrap();
    }
    assert!(seen >= rings.len());
    doc.undo().unwrap();
    assert!(before == doc.text().unwrap());
}

#[test]
#[ignore = "real Blood library and KB_TEST_BOARD with zones"]
fn refill_board_undo() {
    let path = std::path::PathBuf::from(std::env::var_os("KB_TEST_BOARD").unwrap());
    let mut doc = Document::open(&path).unwrap();
    let before = doc.text().unwrap();
    let start = std::time::Instant::now();
    let fill = doc.start_fill().unwrap();
    let result = fill.parallel().unwrap().expect("RefillBoard support");
    eprintln!("{} zones, {} layers in {:?}", result.zones.len(),
        result.zones.values().map(|layers| layers.len()).sum::<usize>(), start.elapsed());
    assert_eq!(result.ruled, fill.project.is_some() || fill.dru.is_some());
    assert!(!doc.finish_fill(None, result).unwrap().is_empty());
    eprintln!("including install {:?}", start.elapsed());
    doc.undo().unwrap();
    assert!(before == doc.text().unwrap());
}

#[test]
fn zone_edge_convention_survives_edits_until_refill() {
    for flag in ["", "(fill no (thermal_gap 0.3))", "(fill (thermal_gap 0.3))", "(fill yes)"] {
        let mut zone = sexpr::parse(&format!("(zone {flag} (polygon) (filled_polygon))")).unwrap();
        zone_flags(&mut zone, 20241229);
        assert!(zone.get("filled_areas_thickness").is_none());
        assert_eq!(zone.get("fill").unwrap().arg(0), "yes");
        assert_eq!(zone.get("fill").unwrap().arg(1), "");
        assert_eq!(zone.get("fill").unwrap().get("thermal_gap").is_some(), flag.contains("thermal_gap"));
        let once = zone.clone();
        zone_flags(&mut zone, 20241229);
        assert_eq!(zone, once);
    }
    let mut zone = sexpr::parse("(zone (fill (thermal_gap 0.3)) (polygon))").unwrap();
    zone_flags(&mut zone, 20250210);
    assert!(zone.get("filled_areas_thickness").is_none());
    zone_flags(&mut zone, 20250209);
    assert_eq!(zone.get("filled_areas_thickness").unwrap().arg(0), "no");
    assert_eq!(zone.get("fill").unwrap().arg(0), "");
}

#[test]
fn older_fill_engines_must_not_silently_skip_generated_copper() {
    let needs = |version: u32, items: &str, target: &str| Fill {
        text: format!("(kicad_pcb (version {version}) {items})").into_bytes(),
        layers: vec![], copper: 1, revision: 0, dru: None,
        project: Some(json!({"board":{"design_settings":{"teardrop_parameters":[
            {"td_target_name":target,"td_enabled":true}
        ]}}}).to_string()),
    }.needs_teardrops().unwrap();
    let zone = "(zone (attr (teardrop (type padvia))))";
    assert!(needs(20250101, zone, ""));
    assert!(!needs(20230101, zone, ""));
    assert!(!needs(20250101, "(general (legacy_teardrops yes))", "td_track_end"));
    assert!(needs(20250101, "(via (teardrops (enabled yes)))", ""));
    assert!(needs(20250101, "(footprint F (pad 1 (teardrops (enabled))))", ""));
    assert!(!needs(20250101, "(via (teardrops (enabled no)))", "td_round_shape"));
    assert!(needs(20250101, "", "td_track_end"));
    assert!(needs(20250101, "", "td_t_junction"));
}

#[test]
#[ignore = "KB_TEST_BOARD with ordinary pours and no enabled teardrops, e.g. interf_u"]
fn refill_requires_teardrop_support_only_when_in_use() {
    let mut doc = Document::open(&std::path::PathBuf::from(std::env::var_os("KB_TEST_BOARD").unwrap())).unwrap();
    let before = doc.text().unwrap();
    let ordinary = doc.start_fill().unwrap().run().unwrap();
    assert!(!ordinary.zones.is_empty());
    let mut fill = doc.start_fill().unwrap();
    fill.project = Some(json!({"board":{"design_settings":{"teardrop_parameters":[
        {"td_target_name":"td_track_end","td_enabled":true}
    ]}}}).to_string());
    if sections::section_id("teardrops").is_ok() {
        assert!(fill.run().unwrap().drops.is_some());
    } else {
        // This same library would otherwise report a successful pour.
        assert!(fill.parallel().unwrap().unwrap().drops.is_none());
        assert_eq!(fill.run().err().as_deref(), Some(NEED_DROPS));
    }
    assert!(before == doc.text().unwrap());
}

#[test]
#[ignore = "KB_TEST_BOARD with connected pads and vias (interf_u) and a teardrop-capable engine"]
fn generated_teardrops_and_pours_share_one_undo_step() {
    use super::teardrops::{Change, Style};
    let path = std::path::PathBuf::from(std::env::var_os("KB_TEST_BOARD").unwrap());
    let mut doc = Document::open(&path).unwrap();
    let original = doc.text().unwrap();
    let sites = doc.drop_sites().unwrap().into_iter().map(|s| (s.id, s.pad)).collect();
    // Use a non-default length so boards already carrying standard drops change too.
    let style = Style { length: 0.45, ..Style::default() };
    doc.apply(&Edit::Teardrops { sites, change: Change::Usual(Box::new([style; 2])) }).unwrap();
    let enabled = doc.text().unwrap();
    assert!(enabled != original);

    let fill = doc.start_fill().unwrap().run().unwrap();
    let count = fill.drops.as_ref().expect("generated teardrops").len();
    assert!(count > 0 && !fill.zones.is_empty());
    doc.finish_fill(None, fill).unwrap();
    let filled = doc.text().unwrap();
    let board = sexpr::parse(&filled).unwrap();
    let drops: Vec<_> = board.all("zone").filter(|z| z.get("attr").is_some_and(|a| a.get("teardrop").is_some())).collect();
    assert_eq!(drops.len(), count);
    assert!(drops.iter().any(|z|
        z.get("layer").is_some_and(|l| l.arg(0).ends_with(".Cu"))
        && z.get("filled_polygon").is_some()));
    eprintln!("{count} generated teardrop zones");
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == enabled);
    doc.redo().unwrap();
    assert!(doc.text().unwrap() == filled);
    doc.undo().unwrap();
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == original);
}
