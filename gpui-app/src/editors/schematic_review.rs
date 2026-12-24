//! Schematic Review Focus resolver: maps requested nets and component references to exact
//! schematic item UUIDs (wires, buses, junctions, labels, power symbols, sheet pins, and
//! connected component symbols) across single-sheet and multi-sheet KiCad hierarchies.
//!
//! Pure data + S-expression geometry (no Blood FFI lock needed), designed to plug into
//! `ReviewFocus::resolve` for both live GPUI canvas dimming/highlighting and PNG snapshots.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use super::schematic_hierarchy::HierarchyTree;
use super::sexpr::{self, Sexpr};
use crate::canvas::{Rect, XY};

/// Quantize a schematic coordinate (mm) to 0.01 mm integer buckets for exact pin/wire joining.
#[inline]
fn bucket(p: XY) -> (i64, i64) {
    ((p[0] * 100.0).round() as i64, (p[1] * 100.0).round() as i64)
}

#[inline]
fn union_rect(a: Option<Rect>, b: Rect) -> Option<Rect> {
    Some(match a {
        Some([x0, y0, x1, y1]) => [
            x0.min(b[0]),
            y0.min(b[1]),
            x1.max(b[2]),
            y1.max(b[3]),
        ],
        None => b,
    })
}

fn sym_prop(node: &Sexpr, key: &str) -> String {
    node.all("property")
        .find(|p| p.arg(0) == key)
        .map(|p| p.arg(1))
        .unwrap_or_default()
}

fn node_uuid(node: &Sexpr) -> String {
    node.get("uuid").map(|u| u.arg(0)).unwrap_or_default()
}

/// Union-Find (Disjoint Set Union) for geometric net connectivity.
struct Dsu {
    parent: Vec<usize>,
}

impl Dsu {
    fn new() -> Self {
        Self { parent: Vec::new() }
    }

    fn make(&mut self) -> usize {
        let id = self.parent.len();
        self.parent.push(id);
        id
    }

    fn find(&mut self, mut x: usize) -> usize {
        while self.parent[x] != x {
            self.parent[x] = self.parent[self.parent[x]];
            x = self.parent[x];
        }
        x
    }

    fn union(&mut self, a: usize, b: usize) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra != rb {
            self.parent[rb] = ra;
        }
    }
}

/// Extracted local pin positions (in KiCad symbol Y-up mm) for a library symbol definition.
#[derive(Debug, Clone, Default)]
struct LibSymbolPins {
    is_power: bool,
    /// Only a power input gives its symbol's value to the net. PWR_FLAG has an output.
    power_in: bool,
    /// `(unit, pin_number, [x, y])` in symbol-local Y-up mm.
    pins: Vec<(u32, String, XY)>,
}

fn parse_lib_symbols(root: &Sexpr) -> HashMap<String, LibSymbolPins> {
    let mut raw: HashMap<String, (Option<String>, LibSymbolPins)> = HashMap::new();
    let Some(lib_syms) = root.get("lib_symbols") else {
        return HashMap::new();
    };
    for sym in lib_syms.all("symbol") {
        let name = sym.arg(0);
        let extends = sym.get("extends").map(|e| e.arg(0));
        let mut info = LibSymbolPins {
            is_power: sym.get("power").is_some(),
            power_in: false,
            pins: Vec::new(),
        };
        for sub in sym.all("symbol") {
            let sub_name = sub.arg(0);
            let mut parts = sub_name.rsplitn(3, '_');
            let _style = parts.next();
            let unit = parts
                .next()
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(0);
            for pin in sub.all("pin") {
                if let Some(at) = pin.xy("at") {
                    let num = pin.get("number").map(|n| n.arg(0)).unwrap_or_default();
                    info.power_in |= pin.arg(0) == "power_in";
                    info.pins.push((unit, num, at));
                }
            }
        }
        raw.insert(name, (extends, info));
    }

    // Resolve `extends` inheritance within lib_symbols.
    let mut out = HashMap::with_capacity(raw.len());
    for (name, (ext, mut info)) in raw.clone() {
        if let Some(base_name) = ext {
            if let Some((_, base)) = raw.get(&base_name) {
                info.is_power |= base.is_power;
                if info.pins.is_empty() {
                    info.pins = base.pins.clone();
                    info.power_in = base.power_in;
                }
            }
        }
        out.insert(name, info);
    }
    out
}

/// Transform a symbol-local Y-up pin position into sheet Y-down coordinates.
pub(crate) fn transform_pin(sym_at: XY, angle_deg: f64, mirror_x: bool, mirror_y: bool, pin_xy: XY) -> XY {
    // KiCad mirrors about the sheet axes, after rotating the library
    // pin. Reversing this order swaps opposite pins on 90° jumpers.
    let [px, py] = pin_xy;
    let (s, c) = angle_deg.to_radians().sin_cos();
    let rx = px * c - py * s;
    let ry = px * s + py * c;
    [
        sym_at[0] + if mirror_y { -rx } else { rx },
        sym_at[1] + if mirror_x { ry } else { -ry },
    ]
}

/// Kind of schematic item matched by a Review Focus query.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SchematicItemKind {
    Wire,
    Bus,
    Junction,
    Label,
    GlobalLabel,
    HierLabel,
    PowerSymbol,
    Symbol,
    Sheet,
}

#[derive(Debug, Clone)]
struct SheetWire {
    uuid: String,
    pts: Vec<XY>,
    is_bus: bool,
    bounds: Rect,
}

#[derive(Debug, Clone)]
struct SheetLabel {
    uuid: String,
    text: String,
    at: XY,
}

#[derive(Debug, Clone)]
struct SheetJunction {
    uuid: String,
    at: XY,
}

#[derive(Debug, Clone)]
struct SheetSymbol {
    uuid: String,
    reference: String,
    value: String,
    at: XY,
    is_power: bool,
    names_net: bool,
    pin_positions: Vec<(String, XY)>,
    bounds: Rect,
}

#[derive(Debug, Clone)]
struct SheetBlock {
    uuid: String,
    bounds: Rect,
    /// `(net name, pin_uuid, at)`. A pin's name is its own sheet's: `/USB_Output/D+`.
    pins: Vec<(String, String, XY)>,
}

/// Parsed connectivity index for a single `.kicad_sch` file.
#[derive(Debug, Clone)]
pub struct SheetConnectivity {
    pub file: PathBuf,
    pub name: String,
    /// Net name -> item UUIDs (wires, junctions, labels, power symbols, sheet blocks).
    pub net_uuids: BTreeMap<String, Vec<String>>,
    /// Net name -> component symbol UUIDs connected to this net.
    pub net_symbols: BTreeMap<String, Vec<String>>,
    /// Names the project assigned to each locally drawn net. A label on
    /// a reused sheet can stand for a different net on each instance.
    pub project_names: BTreeMap<String, BTreeSet<String>>,
    /// Net name -> representative anchor point in mm (for callout pins).
    pub net_anchors: HashMap<String, XY>,
    /// Net name -> bounding box of all wire/label/pin geometry on this sheet.
    pub net_bounds: HashMap<String, Rect>,
    /// Component reference (e.g. "U1") -> symbol UUIDs (multi-unit symbols can have >1).
    pub ref_uuids: BTreeMap<String, Vec<String>>,
    /// Component reference -> anchor point in mm.
    pub ref_anchors: HashMap<String, XY>,
    /// Component reference -> bounding box in mm.
    pub ref_bounds: HashMap<String, Rect>,
}

/// Check if point `p` lies strictly on the orthogonal segment `a`..`b` (for T-junction detection).
fn point_on_ortho_segment(p: (i64, i64), a: (i64, i64), b: (i64, i64)) -> bool {
    if a.0 == b.0 && p.0 == a.0 {
        let (lo, hi) = (a.1.min(b.1), a.1.max(b.1));
        p.1 >= lo && p.1 <= hi
    } else if a.1 == b.1 && p.1 == a.1 {
        let (lo, hi) = (a.0.min(b.0), a.0.max(b.0));
        p.0 >= lo && p.0 <= hi
    } else {
        false
    }
}

impl SheetConnectivity {
    /// Parse a `.kicad_sch` file and solve its local geometric net connectivity.
    pub fn from_file(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
        let name = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        Self::from_str(path.to_path_buf(), name, &text)
    }

    pub fn from_str(file: PathBuf, name: String, text: &str) -> Result<Self, String> {
        let root = sexpr::parse(text).map_err(|e| format!("{}: {e}", file.display()))?;
        Self::with_netlist(file, name, &root, None)
    }

    pub(crate) fn with_netlist(file: PathBuf, name: String, root: &Sexpr, netlist: Option<&Sexpr>) -> Result<Self, String> {
        let lib_pins = parse_lib_symbols(root);

        let mut wires = Vec::new();
        let mut labels = Vec::new();
        let mut junctions = Vec::new();
        let mut symbols = Vec::new();
        let mut sheets = Vec::new();

        for (tag, is_bus) in [("wire", false), ("bus", true)] {
            for w in root.all(tag) {
                let uuid = node_uuid(w);
                let Some(pts_node) = w.get("pts") else {
                    continue;
                };
                let pts: Vec<XY> = pts_node
                    .all("xy")
                    .filter_map(|xy| Some([xy.num(0)?, xy.num(1)?]))
                    .collect();
                if pts.len() < 2 {
                    continue;
                }
                let mut bounds = [pts[0][0], pts[0][1], pts[0][0], pts[0][1]];
                for p in &pts[1..] {
                    bounds[0] = bounds[0].min(p[0]);
                    bounds[1] = bounds[1].min(p[1]);
                    bounds[2] = bounds[2].max(p[0]);
                    bounds[3] = bounds[3].max(p[1]);
                }
                wires.push(SheetWire {
                    uuid,
                    pts,
                    is_bus,
                    bounds,
                });
            }
        }

        for j in root.all("junction") {
            if let Some(at) = j.xy("at") {
                junctions.push(SheetJunction {
                    uuid: node_uuid(j),
                    at,
                });
            }
        }

        for tag in ["label", "global_label", "hierarchical_label"] {
            for l in root.all(tag) {
                if let Some(at) = l.xy("at") {
                    labels.push(SheetLabel {
                        uuid: node_uuid(l),
                        text: l.arg(0),
                        at,
                    });
                }
            }
        }

        for sym in root.all("symbol") {
            let Some(at) = sym.xy("at") else {
                continue;
            };
            let angle = sym.get("at").and_then(|a| a.num(2)).unwrap_or(0.0);
            let mirror = sym.get("mirror").map(|m| m.arg(0)).unwrap_or_default();
            let mirror_x = mirror == "x";
            let mirror_y = mirror == "y";
            let unit = sym
                .get("unit")
                .and_then(|u| u.arg(0).parse::<u32>().ok())
                .unwrap_or(1);
            // A symbol changed on its sheet has its own copy in the sheet's library, under `lib_name`.
            let lib_id = sym.get("lib_name").or_else(|| sym.get("lib_id")).map(|l| l.arg(0)).unwrap_or_default();
            let reference = sym_prop(sym, "Reference");
            let value = sym_prop(sym, "Value");
            let lib_info = lib_pins.get(&lib_id);
            let is_power = reference.starts_with('#')
                || lib_info.is_some_and(|i| i.is_power);

            let names_net = lib_info.map_or(is_power, |i| i.is_power && i.power_in);
            let mut pin_positions = Vec::new();
            let mut bounds = [at[0] - 2.54, at[1] - 2.54, at[0] + 2.54, at[1] + 2.54];
            if let Some(info) = lib_info {
                for (u, num, pxy) in &info.pins {
                    if *u == 0 || *u == unit {
                        let pt = transform_pin(at, angle, mirror_x, mirror_y, *pxy);
                        bounds[0] = bounds[0].min(pt[0]);
                        bounds[1] = bounds[1].min(pt[1]);
                        bounds[2] = bounds[2].max(pt[0]);
                        bounds[3] = bounds[3].max(pt[1]);
                        pin_positions.push((num.clone(), pt));
                    }
                }
            }
            if pin_positions.is_empty() && is_power {
                pin_positions.push(("1".into(), at));
            }

            symbols.push(SheetSymbol {
                uuid: node_uuid(sym),
                reference,
                value,
                at,
                is_power,
                names_net,
                pin_positions,
                bounds,
            });
        }

        for sh in root.all("sheet") {
            let Some(at) = sh.xy("at") else { continue };
            let size = sh.xy("size").unwrap_or([20.0, 20.0]);
            let bounds = [at[0], at[1], at[0] + size[0], at[1] + size[1]];
            let mut pins = Vec::new();
            let own = sym_prop(sh, "Sheetname");
            for p in sh.all("pin") {
                if let Some(pat) = p.xy("at") {
                    pins.push((format!("/{own}/{}", p.arg(0)), node_uuid(p), pat));
                }
            }
            sheets.push(SheetBlock {
                uuid: node_uuid(sh),
                bounds,
                pins,
            });
        }

        // Build DSU over quantized point buckets.
        let mut dsu = Dsu::new();
        let mut pt_id: HashMap<(i64, i64), usize> = HashMap::new();
        let mut intern = |p: XY, dsu: &mut Dsu| -> usize {
            let k = bucket(p);
            *pt_id.entry(k).or_insert_with(|| dsu.make())
        };

        // 1. Connect endpoints of every wire (and bus).
        for w in &wires {
            if w.is_bus {
                continue;
            }
            let first = intern(w.pts[0], &mut dsu);
            for p in &w.pts[1..] {
                let next = intern(*p, &mut dsu);
                dsu.union(first, next);
            }
        }

        // 2. Register junctions, labels, power pins, symbol pins, and sheet pins.
        for j in &junctions {
            intern(j.at, &mut dsu);
        }
        for l in &labels {
            intern(l.at, &mut dsu);
        }
        for s in &symbols {
            for (_, p) in &s.pin_positions {
                intern(*p, &mut dsu);
            }
        }
        for sh in &sheets {
            for (_, _, p) in &sh.pins {
                intern(*p, &mut dsu);
            }
        }

        // 3. Connect junctions (and labels/pins) that sit mid-segment on orthogonal wires.
        let known_points: Vec<((i64, i64), usize)> = pt_id.iter().map(|(&k, &v)| (k, v)).collect();
        for w in &wires {
            if w.is_bus {
                continue;
            }
            let w_id = pt_id[&bucket(w.pts[0])];
            for pair in w.pts.windows(2) {
                let a = bucket(pair[0]);
                let b = bucket(pair[1]);
                for &(pk, pid) in &known_points {
                    if pid != w_id && point_on_ortho_segment(pk, a, b) {
                        dsu.union(w_id, pid);
                    }
                }
            }
        }

        // 4. Collect net names attached to each DSU root (from labels, power symbols, sheet pins).
        let mut root_nets: HashMap<usize, BTreeSet<String>> = HashMap::new();
        let mut name_roots: HashMap<String, Vec<usize>> = HashMap::new();

        for l in &labels {
            if l.text.is_empty() {
                continue;
            }
            let r = dsu.find(pt_id[&bucket(l.at)]);
            root_nets.entry(r).or_default().insert(l.text.clone());
            name_roots.entry(l.text.clone()).or_default().push(r);
        }
        for s in &symbols {
            if s.names_net && !s.value.is_empty() {
                for (_, p) in &s.pin_positions {
                    let r = dsu.find(pt_id[&bucket(*p)]);
                    root_nets.entry(r).or_default().insert(s.value.clone());
                    name_roots.entry(s.value.clone()).or_default().push(r);
                }
            }
        }
        for sh in &sheets {
            for (pname, _, p) in &sh.pins {
                if pname.is_empty() {
                    continue;
                }
                let r = dsu.find(pt_id[&bucket(*p)]);
                root_nets.entry(r).or_default().insert(pname.clone());
                name_roots.entry(pname.clone()).or_default().push(r);
            }
        }

        // Unify DSU roots that share the same net name on this sheet (e.g., two "GND" or "SDA" labels).
        for roots in name_roots.values() {
            if let Some(&first) = roots.first() {
                for &other in &roots[1..] {
                    dsu.union(first, other);
                }
            }
        }

        // Rebuild canonical root -> net names after name-based unification.
        let mut canonical_nets: HashMap<usize, BTreeSet<String>> = HashMap::new();
        for (old_root, names) in root_nets {
            let r = dsu.find(old_root);
            canonical_nets.entry(r).or_default().extend(names);
        }

        // Match through component pins, never by comparing just the last
        // path segment. A child named EN can connect to e.g. /USB_EN2.
        // The local geometry remains authoritative for wire and label UUIDs.
        let mut project_names = BTreeMap::<String, BTreeSet<String>>::new();
        if let Some(nets) = netlist.and_then(|n| n.get("nets")) {
            let mut by_pin = HashMap::new();
            for net in nets.all("net") {
                let Some(name) = net.get("name").map(|n| n.arg(0)) else { continue };
                for pin in net.all("node") {
                    if let (Some(r), Some(p)) = (pin.get("ref"), pin.get("pin")) {
                        by_pin.insert((r.arg(0), p.arg(0)), name.clone());
                    }
                }
            }
            let mut instance_refs = HashMap::new();
            for sym in root.all("symbol") {
                let Some(instances) = sym.get("instances") else { continue };
                let refs: BTreeSet<_> = instances.all("project")
                    .flat_map(|project| project.all("path"))
                    .filter_map(|p| p.get("reference").map(|r| r.arg(0)))
                    .collect();
                instance_refs.insert(node_uuid(sym), refs);
            }
            let mut resolved = HashMap::<usize, BTreeSet<String>>::new();
            for s in symbols.iter().filter(|s| !s.is_power) {
                for (number, p) in &s.pin_positions {
                    let r = dsu.find(pt_id[&bucket(*p)]);
                    let local = canonical_nets.get(&r);
                    for reference in std::iter::once(&s.reference)
                        .chain(instance_refs.get(&s.uuid).into_iter().flatten())
                    {
                        if let Some(net) = by_pin.get(&(reference.clone(), number.clone())) {
                            resolved.entry(r).or_default().insert(net.clone());
                            // Without a label it is under the project's name alone.
                            for alias in local.into_iter().flatten() {
                                project_names.entry(alias.clone()).or_default().insert(net.clone());
                            }
                        }
                    }
                }
            }
            for (point, names) in resolved {
                canonical_nets.entry(point).or_default().extend(names);
            }
        }

        let mut net_uuids: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut net_symbols: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut net_anchors: HashMap<String, XY> = HashMap::new();
        let mut net_bounds: HashMap<String, Rect> = HashMap::new();

        for w in &wires {
            if w.is_bus || w.uuid.is_empty() {
                continue;
            }
            let r = dsu.find(pt_id[&bucket(w.pts[0])]);
            if let Some(names) = canonical_nets.get(&r) {
                for n in names {
                    net_uuids.entry(n.clone()).or_default().insert(w.uuid.clone());
                    net_anchors.entry(n.clone()).or_insert(w.pts[0]);
                    if let Some(b) = union_rect(net_bounds.get(n).copied(), w.bounds) {
                        net_bounds.insert(n.clone(), b);
                    }
                }
            }
        }

        for j in &junctions {
            if j.uuid.is_empty() {
                continue;
            }
            let r = dsu.find(pt_id[&bucket(j.at)]);
            if let Some(names) = canonical_nets.get(&r) {
                for n in names {
                    net_uuids.entry(n.clone()).or_default().insert(j.uuid.clone());
                }
            }
        }

        for l in &labels {
            if l.uuid.is_empty() {
                continue;
            }
            let r = dsu.find(pt_id[&bucket(l.at)]);
            if let Some(names) = canonical_nets.get(&r) {
                for n in names {
                    net_uuids.entry(n.clone()).or_default().insert(l.uuid.clone());
                    // Prefer label coordinates as the callout anchor for a net!
                    net_anchors.insert(n.clone(), l.at);
                    let b = [l.at[0] - 2.0, l.at[1] - 1.5, l.at[0] + 6.0, l.at[1] + 1.5];
                    if let Some(u) = union_rect(net_bounds.get(n).copied(), b) {
                        net_bounds.insert(n.clone(), u);
                    }
                }
            }
        }

        for sh in &sheets {
            for (pname, puuid, pat) in &sh.pins {
                let r = dsu.find(pt_id[&bucket(*pat)]);
                if let Some(names) = canonical_nets.get(&r) {
                    for n in names {
                        if !puuid.is_empty() {
                            net_uuids.entry(n.clone()).or_default().insert(puuid.clone());
                        }
                        if !sh.uuid.is_empty() {
                            net_uuids.entry(n.clone()).or_default().insert(sh.uuid.clone());
                        }
                        net_anchors.entry(n.clone()).or_insert(*pat);
                        if let Some(u) = union_rect(net_bounds.get(n).copied(), sh.bounds) {
                            net_bounds.insert(n.clone(), u);
                        }
                    }
                }
                let _ = pname;
            }
        }

        let mut ref_uuids: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut ref_anchors: HashMap<String, XY> = HashMap::new();
        let mut ref_bounds: HashMap<String, Rect> = HashMap::new();

        for s in &symbols {
            if s.is_power {
                for (_, p) in &s.pin_positions {
                    let r = dsu.find(pt_id[&bucket(*p)]);
                    if let Some(names) = canonical_nets.get(&r) {
                        for n in names {
                            if !s.uuid.is_empty() {
                                net_uuids.entry(n.clone()).or_default().insert(s.uuid.clone());
                            }
                            if let Some(u) = union_rect(net_bounds.get(n).copied(), s.bounds) {
                                net_bounds.insert(n.clone(), u);
                            }
                        }
                    }
                }
                continue;
            }

            if !s.reference.is_empty() && !s.uuid.is_empty() {
                ref_uuids
                    .entry(s.reference.clone())
                    .or_default()
                    .push(s.uuid.clone());
                ref_anchors.entry(s.reference.clone()).or_insert(s.at);
                if let Some(u) = union_rect(ref_bounds.get(&s.reference).copied(), s.bounds) {
                    ref_bounds.insert(s.reference.clone(), u);
                }
            }

            // Record component symbols connected to any focused net.
            for (_, p) in &s.pin_positions {
                let r = dsu.find(pt_id[&bucket(*p)]);
                if let Some(names) = canonical_nets.get(&r) {
                    for n in names {
                        if !s.uuid.is_empty() {
                            net_symbols
                                .entry(n.clone())
                                .or_default()
                                .insert(s.uuid.clone());
                        }
                    }
                }
            }
        }

        Ok(Self {
            file,
            name,
            project_names,
            net_uuids: net_uuids
                .into_iter()
                .map(|(k, v)| (k, v.into_iter().collect()))
                .collect(),
            net_symbols: net_symbols
                .into_iter()
                .map(|(k, v)| (k, v.into_iter().collect()))
                .collect(),
            net_anchors,
            net_bounds,
            ref_uuids,
            ref_anchors,
            ref_bounds,
        })
    }

    /// Look up a net name (exact match first, then case-insensitive fallback, then suffix match
    /// for hierarchical paths like `/USB_Output/VBUS` matching `VBUS`).
    pub fn match_net_key(&self, requested: &str) -> Option<String> {
        if self.net_uuids.contains_key(requested) {
            return Some(requested.to_string());
        }
        let trimmed = requested.rsplit('/').next().unwrap_or(requested);
        if self.net_uuids.contains_key(trimmed) {
            return Some(trimmed.to_string());
        }
        let lower = trimmed.to_ascii_lowercase();
        self.net_uuids
            .keys()
            .find(|k| k.to_ascii_lowercase() == lower)
            .cloned()
    }
}

/// Summary of focused nets/refs found on another sheet in the same schematic hierarchy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrossSheetHit {
    pub sheet_name: String,
    pub sheet_file: PathBuf,
    pub matched_nets: Vec<String>,
    pub matched_refs: Vec<String>,
    pub item_count: usize,
}

/// Resolved schematic review focus for an open sheet + cross-sheet hierarchy awareness.
#[derive(Debug, Clone, Default)]
pub struct SchematicFocusResult {
    pub active_sheet: PathBuf,
    /// Requested net name -> item UUIDs on the active sheet to highlight in that net's color.
    pub net_uuids: BTreeMap<String, Vec<String>>,
    /// Requested net name -> component symbol UUIDs on the active sheet connected to that net.
    pub net_connected_symbols: BTreeMap<String, Vec<String>>,
    /// Requested ref (e.g. "U1") -> symbol UUIDs on the active sheet.
    pub ref_uuids: BTreeMap<String, Vec<String>>,
    /// Anchor coordinates in mm for callouts targeting a ref.
    pub ref_anchors: HashMap<String, XY>,
    /// Anchor coordinates in mm for callouts targeting a net.
    pub net_anchors: HashMap<String, XY>,
    /// Combined bounding box of all focused items on the active sheet (in mm).
    pub bounds: Option<Rect>,
    /// Other sheets in the hierarchy that also contain focused nets or refs.
    pub cross_sheet_hits: Vec<CrossSheetHit>,
    /// Requested net names not found on any sheet in the hierarchy.
    pub missing_nets: Vec<String>,
    /// Requested ref names not found on any sheet in the hierarchy.
    pub missing_refs: Vec<String>,
}

impl SchematicFocusResult {
    /// Return every unique UUID on the active sheet that should stay bright (undimmed).
    pub fn all_focused_uuids(&self) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        for v in self.net_uuids.values() {
            out.extend(v.iter().cloned());
        }
        for v in self.net_connected_symbols.values() {
            out.extend(v.iter().cloned());
        }
        for v in self.ref_uuids.values() {
            out.extend(v.iter().cloned());
        }
        out
    }

    /// Resolve a callout anchor string (either a component ref like `"U1"` or a net name like `"+3V3"`).
    pub fn resolve_anchor(&self, anchor: &str) -> Option<XY> {
        self.ref_anchors
            .get(anchor)
            .or_else(|| self.net_anchors.get(anchor))
            .copied()
    }
}

/// Resolve a Review Focus request (`nets` and `refs`) on `active_sheet`, optionally scanning
/// sibling/child sheets via `root_sch` for cross-sheet hits and accurate `missing_*` reporting.
pub fn resolve_schematic_focus(
    active_sheet: &Path,
    root_sch: Option<&Path>,
    nets: &[String],
    refs: &[String],
) -> Result<SchematicFocusResult, String> {
    let active = SheetConnectivity::from_file(active_sheet)?;
    let mut res = SchematicFocusResult {
        active_sheet: active_sheet.to_path_buf(),
        ..Default::default()
    };

    let mut found_nets_anywhere: BTreeSet<String> = BTreeSet::new();
    let mut found_refs_anywhere: BTreeSet<String> = BTreeSet::new();

    for req_net in nets {
        if let Some(key) = active.match_net_key(req_net) {
            found_nets_anywhere.insert(req_net.clone());
            if let Some(uuids) = active.net_uuids.get(&key) {
                res.net_uuids.insert(req_net.clone(), uuids.clone());
            }
            if let Some(syms) = active.net_symbols.get(&key) {
                res.net_connected_symbols
                    .insert(req_net.clone(), syms.clone());
            }
            if let Some(&anchor) = active.net_anchors.get(&key) {
                res.net_anchors.insert(req_net.clone(), anchor);
            }
            if let Some(&b) = active.net_bounds.get(&key) {
                res.bounds = union_rect(res.bounds, b);
            }
        }
    }

    for req_ref in refs {
        if let Some(uuids) = active.ref_uuids.get(req_ref) {
            found_refs_anywhere.insert(req_ref.clone());
            res.ref_uuids.insert(req_ref.clone(), uuids.clone());
            if let Some(&anchor) = active.ref_anchors.get(req_ref) {
                res.ref_anchors.insert(req_ref.clone(), anchor);
            }
            if let Some(&b) = active.ref_bounds.get(req_ref) {
                res.bounds = union_rect(res.bounds, b);
            }
        }
    }

    // Scan other sheets in the hierarchy for cross-sheet awareness.
    if let Some(root) = root_sch {
        if let Ok(tree) = HierarchyTree::from_root(root) {
            for other_file in tree.unique_files() {
                if other_file == active_sheet {
                    continue;
                }
                let Ok(other) = SheetConnectivity::from_file(&other_file) else {
                    continue;
                };
                let mut hit_nets = Vec::new();
                let mut hit_refs = Vec::new();
                let mut item_count = 0usize;
                for req_net in nets {
                    if let Some(key) = other.match_net_key(req_net) {
                        found_nets_anywhere.insert(req_net.clone());
                        hit_nets.push(req_net.clone());
                        item_count += other.net_uuids.get(&key).map(|v| v.len()).unwrap_or(0);
                    }
                }
                for req_ref in refs {
                    if let Some(uuids) = other.ref_uuids.get(req_ref) {
                        found_refs_anywhere.insert(req_ref.clone());
                        hit_refs.push(req_ref.clone());
                        item_count += uuids.len();
                    }
                }
                if !hit_nets.is_empty() || !hit_refs.is_empty() {
                    res.cross_sheet_hits.push(CrossSheetHit {
                        sheet_name: other.name,
                        sheet_file: other_file,
                        matched_nets: hit_nets,
                        matched_refs: hit_refs,
                        item_count,
                    });
                }
            }
        }
    }

    for req_net in nets {
        if !found_nets_anywhere.contains(req_net) {
            res.missing_nets.push(req_net.clone());
        }
    }
    for req_ref in refs {
        if !found_refs_anywhere.contains(req_ref) {
            res.missing_refs.push(req_ref.clone());
        }
    }

    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_SCH: &str = r##"(kicad_sch (version 20261130) (uuid "root-sch")
  (lib_symbols
    (symbol "Device:R"
      (symbol "R_1_1"
        (pin passive line (at 0 3.81 270) (length 1.27) (name "~") (number "1"))
        (pin passive line (at 0 -3.81 90) (length 1.27) (name "~") (number "2"))
      )
    )
    (symbol "power:+3V3" (power)
      (symbol "+3V3_1_1"
        (pin power_in line (at 0 0 90) (length 0) (name "+3V3") (number "1"))
      )
    )
  )
  (wire (pts (xy 10 10) (xy 20 10)) (uuid "w-vcc-1"))
  (wire (pts (xy 15 10) (xy 15 16.19)) (uuid "w-vcc-t"))
  (junction (at 15 10) (uuid "j-vcc"))
  (label "I2C_SDA" (at 15 23.81 0) (uuid "lbl-sda"))
  (wire (pts (xy 15 23.81) (xy 30 23.81)) (uuid "w-sda-1"))
  (symbol (lib_id "power:+3V3") (at 10 10 0) (unit 1) (uuid "pwr-3v3")
    (property "Reference" "#PWR01" (at 10 8 0))
    (property "Value" "+3V3" (at 10 6 0))
  )
  (symbol (lib_id "Device:R") (at 15 20 0) (unit 1) (uuid "sym-r1")
    (property "Reference" "R1" (at 17 20 0))
    (property "Value" "4.7k" (at 17 22 0))
  )
)"##;

    #[test]
    fn solves_t_junction_power_label_and_connected_symbols() {
        let conn = SheetConnectivity::from_str(
            PathBuf::from("test.kicad_sch"),
            "test".into(),
            SAMPLE_SCH,
        )
        .unwrap();

        // +3V3 connects through w-vcc-1, T-junction j-vcc, w-vcc-t to R1 pin 1 at (15, 16.19)!
        let vcc_uuids = conn.net_uuids.get("+3V3").unwrap();
        assert!(vcc_uuids.contains(&"w-vcc-1".to_string()));
        assert!(vcc_uuids.contains(&"w-vcc-t".to_string()));
        assert!(vcc_uuids.contains(&"j-vcc".to_string()));
        assert!(vcc_uuids.contains(&"pwr-3v3".to_string()));

        let vcc_syms = conn.net_symbols.get("+3V3").unwrap();
        assert!(vcc_syms.contains(&"sym-r1".to_string()));

        // I2C_SDA connects lbl-sda, w-sda-1, and R1 pin 2 at (15, 23.81)!
        let sda_uuids = conn.net_uuids.get("I2C_SDA").unwrap();
        assert!(sda_uuids.contains(&"lbl-sda".to_string()));
        assert!(sda_uuids.contains(&"w-sda-1".to_string()));
        assert!(conn.net_symbols.get("I2C_SDA").unwrap().contains(&"sym-r1".to_string()));

        // R1 ref lookup works
        assert_eq!(conn.ref_uuids.get("R1").unwrap(), &vec!["sym-r1".to_string()]);
    }

    #[test]
    fn mirrored_quarter_turn_preserves_jumper_pin_order() {
        let at = [10., 10.];
        assert_eq!(transform_pin(at, 90., true, false, [-4., 0.]), [10., 6.]);
        assert_eq!(transform_pin(at, 90., true, false, [4., 0.]), [10., 14.]);
        assert_eq!(transform_pin(at, 270., false, true, [0., 4.]), [6., 10.]);
    }

    #[test]
    fn repeated_sheet_uses_each_parent_net_name_on_the_same_wire() {
        let text = SAMPLE_SCH.replace(
            r#"(uuid "sym-r1")"#,
            r#"(uuid "sym-r1") (instances (project "demo"
                (path "/root/a" (reference "R1"))
                (path "/root/b" (reference "R2"))))"#,
        );
        let root = sexpr::parse(&text).unwrap();
        let list = sexpr::parse(r#"(export (nets
            (net (name "/Data1") (node (ref "R1") (pin "2")))
            (net (name "/Data2") (node (ref "R2") (pin "2")))
            (net (name "+3V3") (node (ref "R1") (pin "1")))))"#).unwrap();
        let sheet = SheetConnectivity::with_netlist(
            PathBuf::new(), String::new(), &root, Some(&list),
        ).unwrap();
        for net in ["/Data1", "/Data2"] {
            assert_eq!(sheet.net_uuids[net], sheet.net_uuids["I2C_SDA"]);
            assert!(!sheet.net_uuids[net].iter().any(|id| id == "w-vcc-1"));
        }
    }

    /// Compares with KiCad's netlist: `kicad-cli sch export netlist --format kicadsexpr`.
    #[test]
    #[ignore = "requires KICAD_TEST_SCH and KICAD_TEST_NET"]
    fn nets_reach_the_same_parts_as_in_kicad() {
        let var = |v| PathBuf::from(std::env::var_os(v).unwrap());
        let path = var("KICAD_TEST_SCH");
        let mut doc = crate::engine::Document::open(&path).unwrap();
        let conn = doc.review_connectivity().unwrap();
        let local = SheetConnectivity::from_file(&path).unwrap();
        let text = std::fs::read_to_string(var("KICAD_TEST_NET")).unwrap();
        let list = sexpr::parse(&text).unwrap();
        let of: HashMap<&str, &str> =
            conn.ref_uuids.iter().flat_map(|(r, ids)| ids.iter().map(move |id| (id.as_str(), r.as_str()))).collect();
        let mut nets: HashMap<String, BTreeSet<String>> = HashMap::new();
        for net in list.get("nets").unwrap().all("net") {
            let refs = net.all("node").map(|n| n.get("ref").unwrap().arg(0)).filter(|r| conn.ref_uuids.contains_key(r));
            nets.insert(net.get("name").unwrap().arg(0), refs.collect());
        }
        let (mut same, mut other, mut wrong) = (0, vec![], vec![]);
        for (name, ids) in &local.net_symbols {
            let ours: BTreeSet<String> = ids.iter().map(|id| of[id.as_str()].to_owned()).collect();
            let theirs: Vec<_> = nets.iter().filter(|(n, r)| conn.project_names.get(name).is_some_and(|names| names.contains(*n)) && !r.is_empty()).collect();
            if theirs.is_empty() {
                other.push(name);
            } else if theirs.iter().any(|(net, r)| **r == ours && conn.net_symbols.get(*net) == Some(ids) && conn.net_uuids.contains_key(*net)) {
                same += 1;
            } else {
                wrong.push(format!("{name}: {ours:?} {theirs:?}"));
            }
        }
        eprintln!("{same} same, {} named otherwise {other:?}", other.len());
        assert!(wrong.is_empty() && other.is_empty() && same == local.net_symbols.len(), "{wrong:#?}");
    }

    #[test]
    fn a_power_flag_names_nothing_and_sheet_pins_are_their_sheets() {
        let text = r##"(kicad_sch
  (lib_symbols (symbol "power:PWR_FLAG" (power) (symbol "PWR_FLAG_0_0" (pin power_out line (at 0 0 90) (length 0) (name "") (number "1")))))
  (label "A" (at 0 0 0) (uuid "a")) (label "B" (at 10 0 0) (uuid "b"))
  (symbol (lib_id "power:PWR_FLAG") (at 0 0 0) (unit 1) (uuid "f1") (property "Reference" "#FLG1") (property "Value" "PWR_FLAG"))
  (symbol (lib_id "power:PWR_FLAG") (at 10 0 0) (unit 1) (uuid "f2") (property "Reference" "#FLG2") (property "Value" "PWR_FLAG"))
  (sheet (at 0 0) (size 5 5) (uuid "s1") (property "Sheetname" "One") (pin "D+" bidirectional (at 0 0 0) (uuid "p1")))
  (sheet (at 10 0) (size 5 5) (uuid "s2") (property "Sheetname" "Two") (pin "D+" bidirectional (at 10 0 0) (uuid "p2"))))"##;
        let conn = SheetConnectivity::from_str(PathBuf::new(), String::new(), text).unwrap();
        assert_eq!(conn.net_uuids["A"], ["a", "f1", "p1", "s1"]);
        assert_eq!(conn.net_uuids["/Two/D+"], ["b", "f2", "p2", "s2"]);
        assert!(!conn.net_uuids.contains_key("PWR_FLAG"));
    }

    #[test]
    fn resolves_real_fcc_multi_sheet_focus_if_present() {
        let fcc = Path::new("/home/user/Documents/i2cjak/usb-test-board/usb-test-board.kicad_sch");
        if !fcc.is_file() {
            return;
        }
        let res = resolve_schematic_focus(
            fcc,
            Some(fcc),
            &["GND".into(), "GND2".into(), "+3V3".into(), "NONEXISTENT_NET_XYZ".into()],
            &["U1".into()],
        )
        .unwrap();
        assert!(res.net_uuids.get("GND").is_some_and(|v| !v.is_empty()));
        assert!(res.net_uuids.get("GND2").is_some_and(|v| !v.is_empty()));
        assert!(res.bounds.is_some());
        assert_eq!(res.missing_nets, vec!["NONEXISTENT_NET_XYZ".to_string()]);
        assert!(
            res.cross_sheet_hits
                .iter()
                .any(|h| h.matched_nets.contains(&"GND2".to_string())),
            "Isolated GND2 should appear on USB_Output sub-sheet"
        );
    }
}
