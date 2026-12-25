//! Prepare additions off-document. Blood validates UUID ownership, claims
//! and the commit as one transaction, with one undo entry per tool gesture.
use super::*;
use crate::editors::{
    library::uuid,
    sexpr::{Sexpr, atom, list, num, quote},
    tools::Leg,
};
use serde_json::json;

fn point(key: &str, p: XY) -> R<Sexpr> {
    for x in p {
        units(x)?;
    }
    Ok(list(key, p.map(num)))
}
pub(super) fn fresh() -> Sexpr {
    list("uuid", [uuid()])
}
/// New UUIDs throughout. A group inside names the new ones of what it has in here.
pub(super) fn renew(node: &mut Sexpr) {
    fn each(n: &mut Sexpr, new: &mut HashMap<String, String>) {
        if matches!(n.key(), "uuid" | "tstamp") {
            let made = fresh();
            new.entry(n.arg(0)).or_insert_with(|| made.arg(0));
            *n = made;
        } else if let Sexpr::List(children) = n {
            children.iter_mut().for_each(|c| each(c, new));
        }
    }
    let mut new = HashMap::new();
    each(node, &mut new);
    name_members(node, &|m| Some(new.get(m).cloned().unwrap_or(m.to_owned())));
}
/// The members of all groups in here by other names. Those without one are left out.
pub(super) fn name_members(node: &mut Sexpr, name: &dyn Fn(&str) -> Option<String>) {
    if node.key() == "group" && let Some(members) = node.get_mut("members") {
        let mut all: Vec<String> = (0..members.items().len() - 1).filter_map(|i| name(&members.arg(i))).collect();
        // As KiCad files them.
        all.sort();
        *members = list("members", all.iter().map(|m| quote(m)));
    } else if let Sexpr::List(children) = node {
        children.iter_mut().for_each(|c| name_members(c, name));
    }
}
fn position([x, y]: XY, angle: f64) -> R<Sexpr> {
    for n in [x, y, angle] {
        units(n)?;
    }
    Ok(list("at", [num(x), num(y), num(angle)]))
}
pub(super) fn wire(points: &[XY], bus: bool) -> R<Vec<Sexpr>> {
    let mut out = Vec::new();
    for pair in points.windows(2) {
        let a = point("xy", pair[0])?;
        let b = point("xy", pair[1])?;
        if a == b {
            continue;
        }
        out.push(list(
            if bus { "bus" } else { "wire" },
            [
                list("pts", [a, b]),
                list(
                    "stroke",
                    [list("width", [num(0.)]), list("type", [atom("default")])],
                ),
                fresh(),
            ],
        ));
    }
    Ok(out)
}

impl Doc {
    pub(super) fn route(
        &mut self,
        legs: &[Leg],
        vias: &[XY],
        spans: &[Option<crate::editors::tools::Span>],
        width: f64,
        size: f64,
        drill: f64,
        check: bool,
    ) -> R<(String, Vec<Value>, Vec<Sexpr>)> {
        let start = match legs.first() {
            Some(first) => *first.points.first().ok_or("Missing route start")?,
            None if vias.len() == 1 => vias[0],
            None => return Err("Missing route start".into()),
        };
        let copper: Vec<_> = self.layers.iter().filter(|l| l.copper).collect();
        let mut mask = 0u64;
        let mut layers = Vec::new();
        for l in &copper {
            if !(0..64).contains(&l.id) || l.id % 2 != 0 {
                return Err("Routing requires KiCad 10 copper ordinals".into());
            }
            mask |= 1u64 << l.id;
            layers.push(json!({"mask":1u64<<l.id,"name":l.name}));
        }
        let layers_at_start: Vec<_> = copper
            .iter()
            .filter(|l| legs.first().is_none_or(|leg| leg.layer == l.name))
            .map(|l| l.id)
            .collect();
        if layers_at_start.is_empty() {
            return Err("Route must start on copper".into());
        }
        let (x, y) = (units(start[0])?, units(start[1])?);
        let mut nets = std::collections::BTreeSet::new();
        for index in read(16, |p, n, r| unsafe {
            api().kb_hit_test(
                self.h,
                x,
                y,
                1000,
                layers_at_start.as_ptr(),
                layers_at_start.len(),
                p,
                n,
                r,
            )
        })? {
            let t = self.items[index as usize];
            if t.net_len == 0 || !matches!(t.kind, KB_ITEM_PAD | KB_ITEM_TRACK | KB_ITEM_VIA) {
                continue;
            }
            nets.insert(self.text_at(t.net_off, t.net_len)?.to_owned());
        }
        if nets.len() != 1 {
            return Err("Start on copper with one unambiguous net".into());
        }
        let net = nets.pop_first().unwrap();
        let mut path = Vec::new();
        let mut add = |a: XY, b: XY, w: f64, bits: u64| -> R<()> {
            let coord = |p: XY| -> R<Value> { Ok(json!({"x":units(p[0])?,"y":units(p[1])?})) };
            path.push(json!({"a":coord(a)?,"b":coord(b)?,"trace":{"net":1,"width":units(w)?,"layers":bits}}));
            Ok(())
        };
        for (i, leg) in legs.iter().enumerate() {
            let l = copper
                .iter()
                .find(|l| l.name == leg.layer)
                .ok_or("Unknown route layer")?;
            if i > 0
                && (leg.points.is_empty()
                    || leg.points.first() != legs[i - 1].points.last()
                    || !vias.contains(&leg.points[0]))
            {
                return Err("Disconnected route legs".into());
            }
            for p in leg.points.windows(2) {
                if units(p[0][0])? != units(p[1][0])? || units(p[0][1])? != units(p[1][1])? {
                    add(p[0], p[1], width, 1u64 << l.id)?;
                }
            }
        }
        if spans.len() > vias.len() {
            return Err("More kinds of via than vias".into());
        }
        let mut partial = vec![];
        for (i, &v) in vias.iter().enumerate() {
            match spans.get(i).and_then(Option::as_ref) {
                Some(span) => partial.push((v, span)),
                None => add(v, v, size, mask)?,
            }
        }
        // They stand in the route as copper on their layers. What they are is written below.
        let whole = path.len();
        for (at, span) in &partial {
            path.push(self.span_copper(*at, span)?);
        }
        if path.is_empty() {
            return Err("Empty route".into());
        }
        // Reject direct foreign-copper intersections. A full project DRC is
        // still needed for clearance classes and manufacturing constraints.
        let collisions = if check {
            self.zone_read(
                "route.board_hits",
                &json!({"net":net,"path":path,"copper":0,"edge":0,"hole":0,"cached_pours":false}),
            )?
        } else {
            "[]".into()
        };
        if !serde_json::from_str::<Vec<Value>>(&collisions)
            .map_err(|e| e.to_string())?
            .is_empty()
        {
            return Err("Blood found an obstacle on this route".into());
        }
        let ids: Vec<_> = path[..whole].iter().map(|_| uuid().text()).collect();
        let additions = preview(
            "route.additions",
            &json!({"world":[],"path":path[..whole],"layers":layers,"ids":ids,"names":[{"net":1,"name":net}],"drill":units(drill)?}),
        )?;
        let records = additions
            .as_array()
            .filter(|a| a.len() == ids.len())
            .ok_or("Blood rejected route additions")?;
        let mut nodes = records
            .iter()
            .zip(ids)
            .map(|(r, id)| {
                let s = sexpr::parse(r["sexpr"].as_str().ok_or("Missing route item")?)
                    .map_err(|e| e.to_string())?;
                if !matches!(s.key(), "segment" | "via")
                    || s.get("uuid").is_none_or(|u| u.arg(0) != id)
                {
                    return Err("Mismatched route addition".into());
                }
                Ok(s)
            })
            .collect::<R<Vec<_>>>()?;
        for (at, span) in partial {
            match &span.stack {
                Some(stack) => {
                    let stack = crate::editors::via_stacks::Stack { hops: vec![at], ends: span.ends.clone(), ..(**stack).clone() };
                    nodes.extend(self.stack_nodes(&stack, &net, None, false)?.0);
                }
                None => nodes.push(self.span_node(&net, at, span)?),
            }
        }
        Ok((net, path, nodes))
    }

    /// What the edit adds, and the symbol's drawing with its id when the sheet has none yet.
    pub(super) fn made(&mut self, edit: &Edit) -> R<(Vec<Sexpr>, Option<(Sexpr, (u64, u64))>)> {
        let mut definition = None;
        let nodes = match edit {
            Edit::PlaceUnit { like, unit, at, angle, over } if self.kind == KB_DOC_SCHEMATIC => vec![self.next_unit(*like, *unit, *at, *angle, *over)?],
            Edit::PlaceSymbol { lib_id, at, angle, numbers, part } if self.kind == KB_DOC_SCHEMATIC => {
                let (placed, import) = self.symbol(lib_id, *at, *angle, numbers.as_ref(), part)?;
                if let Some(def) = import {
                    let (mut hi, mut lo) = (0, 0);
                    status("symbol definition ID", unsafe {
                        api().kb_definition_id(lib_id.as_ptr(), lib_id.len(), &mut hi, &mut lo)
                    })?;
                    definition = Some((def, (hi, lo)));
                }
                vec![placed]
            }
            Edit::PlaceFootprint { lib_id, at, angle } if self.kind == KB_DOC_BOARD => {
                vec![self.footprint(lib_id, *at, *angle)?]
            }
            Edit::Wire { points, bus } if self.kind == KB_DOC_SCHEMATIC => wire(points, *bus)?,
            Edit::Junction { at } if self.kind == KB_DOC_SCHEMATIC => vec![list(
                "junction",
                [
                    point("at", *at)?,
                    list("diameter", [num(0.)]),
                    list("color", [0.; 4].map(num)),
                    fresh(),
                ],
            )],
            Edit::NoConnect { at } if self.kind == KB_DOC_SCHEMATIC => {
                vec![list("no_connect", [point("at", *at)?, fresh()])]
            }
            Edit::Label { at, text, kind, turn, shape } if self.kind == KB_DOC_SCHEMATIC => {
                position(*at, *turn)?;
                vec![self.new_label(*kind, text, *at, *turn, shape)]
            }
            Edit::BusEntry { at, size } if self.kind == KB_DOC_SCHEMATIC => {
                point("at", *at)?;
                point("size", *size)?;
                vec![self.entry(*at, *size)]
            }
            _ => return Err("Unsupported placement for this document".into()),
        };
        if nodes.is_empty() {
            return Err("No items to add".into());
        }
        Ok((nodes, definition))
    }
    pub(super) fn insert(&mut self, actor: &str, edit: &Edit) -> R<Vec<u64>> {
        let (nodes, definition) = self.made(edit)?;
        let mut keys = Vec::new();
        for node in &nodes {
            let pair = uuid_words(&node.get("uuid").ok_or("Missing item UUID")?.arg(0))
                .ok_or("Invalid item UUID")?;
            if self.stable.contains_key(&pair) || keys.contains(&pair) {
                return Err("Duplicate item UUID".into());
            }
            keys.push(pair);
        }
        let label = nodes[0].key();
        let (dots, spare) = if matches!(edit, Edit::Wire { .. } | Edit::BusEntry { .. } | Edit::PlaceSymbol { .. } | Edit::PlaceUnit { .. }) {
            let (mut put, mut its) = (nodes.clone(), keys.clone());
            if let Some((def, key)) = &definition {
                put.push(def.clone());
                its.push(*key);
            }
            self.joints(Doing::Write(&put, &its, vec![], None))?
        } else {
            Default::default()
        };
        let mut tx = 0;
        status("begin insertion", unsafe {
            api().kb_tx_begin(
                self.h,
                actor.as_ptr(),
                actor.len(),
                label.as_ptr(),
                label.len(),
                &mut tx,
            )
        })?;
        if let Err(e) = self.stage_joints(tx, &dots, &spare) {
            status("rollback", unsafe { api().kb_tx_rollback(self.h, tx) })?;
            return Err(e);
        }
        for (node, &(hi, lo)) in definition
            .iter()
            .map(|(n, k)| (n, k))
            .chain(nodes.iter().zip(&keys))
        {
            let text = node.compact();
            if let Err(e) = status("insert", unsafe {
                api().kb_tx_put(self.h, tx, hi, lo, text.as_ptr(), text.len())
            }) {
                status("rollback", unsafe { api().kb_tx_rollback(self.h, tx) })?;
                return Err(e);
            }
        }
        if let Err(e) = self.stage_drops(tx) {
            status("rollback", unsafe { api().kb_tx_rollback(self.h, tx) })?;
            return Err(e);
        }
        status("commit insertion", unsafe {
            api().kb_tx_commit(self.h, tx, &mut self.rev)
        })?;
        self.refresh()?;
        keys.iter()
            .map(|k| {
                self.stable
                    .get(k)
                    .copied()
                    .ok_or_else(|| "Committed item missing from scene".into())
            })
            .collect()
    }
}

/// A new part's reference: `R12` becomes `R?`. A library footprint's `REF**` stays, as in KiCad.
fn ref_placeholder(reference: &str) -> String {
    if reference.ends_with("**") {
        return reference.to_string();
    }
    format!(
        "{}?",
        reference.trim_end_matches(|c: char| c.is_ascii_digit() || c == '?')
    )
}

/// Take a symbol's number away, in its field and in every sheet it stands in.
pub(super) fn unnumber(symbol: &mut Sexpr) {
    for c in symbol.items_mut() {
        match c.key() {
            "property" if c.arg(0) == "Reference" && c.items().len() >= 3 => {
                let text = ref_placeholder(&c.arg(1));
                c.items_mut()[2] = quote(&text);
            }
            "instances" => {
                for path in c.items_mut().iter_mut().filter(|p| p.key() == "project") {
                    for path in path.items_mut().iter_mut().filter(|p| p.key() == "path") {
                        if let Some(r) = path.get("reference").map(|r| ref_placeholder(&r.arg(0))) {
                            path.set(list("reference", [quote(&r)]));
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

impl Doc {
    /// Resolve the same registrations and disabled names as the chooser.
    pub(super) fn library_footprint(&self, lib: &str) -> Option<PathBuf> {
        let (group, part) = library_id(lib)?;
        if let Some((_, dir)) = registrations(&self.folder).into_iter().find(|l| l.0 == group) {
            return dir.map(|d| d.join(format!("{part}.kicad_mod"))).filter(|p| p.is_file());
        }
        library_file("FOOTPRINT", PathBuf::from(format!("{group}.pretty")).join(format!("{part}.kicad_mod")))
    }
    pub(super) fn footprint(&self, lib: &str, at: XY, angle: f64) -> R<Sexpr> {
        let file = if lib.ends_with(".kicad_mod") { Some(PathBuf::from(lib)) } else { self.library_footprint(lib) };
        let mut node = if let Some(path) = file {
            let path = path.as_path();
            let mut n = sexpr::parse(&fs::read_to_string(path).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
            // The Backplane KiCad fork wraps the footprint in a library list.
            if n.key() == "kicad_footprint_lib" {
                n = n.get("footprint").ok_or("The file holds no footprint")?.clone();
            }
            if n.key() == "module" {
                n = old_footprint::modern(&n);
            }
            if n.key() != "footprint" || n.items().len() < 2 {
                return Err("Expected KiCad footprint".into());
            }
            if !lib.ends_with(".kicad_mod") {
                // By the name the library has in the table, which its folder need not have.
                n.items_mut()[1] = quote(lib);
            } else if let Some(name) = path.parent().and_then(|dir| dir.file_name()).and_then(|s| s.to_str()).and_then(|s| s.strip_suffix(".pretty")) {
                // Called like its file, whatever it says in there.
                let own = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| n.arg(0));
                n.items_mut()[1] = quote(&format!("{name}:{own}"));
            }
            n
        } else {
            let t = self
                .items
                .iter()
                .find(|t| {
                    t.kind == KB_ITEM_FOOTPRINT
                        && self.text_at(t.name_off, t.name_len) == Ok(lib)
                        && t.layer == 0
                })
                .ok_or("Use an existing front-side footprint ID or a .kicad_mod path")?;
            self.expression(*t)?
        };
        board_edits::by_uuid(&mut node);
        // Up to KiCad 7 this stood in a text's place.
        for t in node.items_mut().iter_mut().filter(|t| matches!(t.key(), "property" | "fp_text")) {
            let Some(i) = t.items().iter().position(|c| c.key() == "at" && c.flag("unlocked")) else { continue };
            t.items_mut()[i].items_mut().retain(|w| w.text() != "unlocked");
            t.items_mut().insert(i + 1, list("unlocked", [atom("yes")]));
        }
        let prev = node
            .at(&["transform", "rotate"])
            .and_then(|n| n.num(0))
            .or_else(|| node.get("at")?.num(2))
            .unwrap_or(0.);
        units(angle)?;
        let delta = angle - prev;
        let was = node.at(&["transform", "translate"]).or_else(|| node.get("at"));
        let was = was.map_or([0.; 2], |p| [p.num(0).unwrap_or(0.), p.num(1).unwrap_or(0.)]);
        board_edits::carry(&mut node, was, delta, at)?;
        node.items_mut().retain(|c| {
            !matches!(
                c.key(),
                "version"
                    | "generator"
                    | "generator_version"
                    | "at"
                    | "path"
                    | "sheetname"
                    | "sheetfile"
                    | "locked"
                    | "placed"
                    | "tstamp"
                    | "transform"
                    | "uuid"
                    | "dnp"
            )
        });
        node.set(list("layer", [quote("F.Cu")]));
        node.items_mut().insert(
            3,
            list(
                "transform",
                [
                    point("translate", at)?,
                    list("rotate", [num(angle)]),
                    list("scale", [num(1.), num(1.)]),
                ],
            ),
        );
        node.items_mut().insert(3, fresh());
        for child in node.items_mut() {
            if child.key() == "pad" {
                child.items_mut().retain(|n| {
                    !matches!(
                        n.key(),
                        "net" | "pinfunction" | "pintype" | "zone_layer_connections"
                    )
                })
            }
            if matches!(child.key(), "property" | "fp_text")
                && child.arg(0).eq_ignore_ascii_case("reference")
                && child.items().len() >= 3
            {
                let text = ref_placeholder(&child.arg(1));
                child.items_mut()[2] = quote(&text);
            }
            if matches!(child.key(), "pad" | "property" | "fp_text") {
                crate::editors::library::transform(child, &|p| p, delta)
            }
        }
        renew(&mut node);
        // Libraries may leave these out; on a board each is an item of its own.
        for child in node.items_mut().iter_mut().filter(|c| matches!(c.key(), "pad" | "property" | "zone" | "dimension") || c.key().starts_with("fp_")) {
            if child.get("uuid").is_none() && !child.arg(0).starts_with("ki_") {
                child.items_mut().push(fresh());
            }
        }
        let there: BTreeSet<String> = node.items().iter().filter_map(|c| Some(c.get("uuid")?.arg(0))).collect();
        name_members(&mut node, &|m| there.contains(m).then(|| m.to_owned()));
        Ok(node)
    }

    /// From the project's own libraries or KiCad's. A sheet may be in a folder inside the project's.
    pub(super) fn definition(&self, id: &str) -> R<Sexpr> {
        library_symbols(&self.folder, [id]).remove(id).unwrap_or_else(|| Err("Expected Library:Symbol".into()))
    }
    fn symbol(&mut self, lib: &str, at: XY, angle: f64, numbers: Option<&crate::editors::tools::Numbers>, part: &crate::editors::tools::Part) -> R<(Sexpr, Option<Sexpr>)> {
        if angle % 90. != 0. {
            return Err("Symbols rotate in 90 degree steps".into());
        }
        let tree = sexpr::parse(&decode_snapshot(self.render()?)?).map_err(|e| e.to_string())?;
        let existing = tree
            .get("lib_symbols")
            .and_then(|n| n.all("symbol").find(|n| n.arg(0) == lib));
        let import = if existing.is_none() {
            Some(self.definition(lib)?)
        } else {
            None
        };
        let def = existing.or(import.as_ref()).ok_or("Missing symbol")?;
        if def.get("extends").is_some() {
            return Err("Unresolved derived symbol".into());
        }
        let (unit, most) = (part.unit.max(1), units::count(def));
        if unit > most {
            return Err(format!("{lib} has {most} unit{}", if most == 1 { "" } else { "s" }));
        }
        let mut node = list(
            "symbol",
            [
                list("lib_id", [quote(lib)]),
                position(at, angle)?,
                list("unit", [num(unit as f64)]),
                fresh(),
            ],
        );
        for flag in ["exclude_from_sim", "in_bom", "on_board", "in_pos_files"] {
            if let Some(f) = def.get(flag) {
                node.set(f.clone())
            }
        }
        let (s, c) = angle.to_radians().sin_cos();
        for property in def.all("property").filter(|p| !p.arg(0).starts_with("ki_")) {
            let mut p = property.clone();
            if p.arg(0) == "Reference" && p.items().len() >= 3 {
                let text = ref_placeholder(&p.arg(1));
                p.items_mut()[2] = quote(&text);
            }
            if p.arg(0) == "Footprint" && p.items().len() >= 3 && !part.footprint.is_empty() {
                p.items_mut()[2] = quote(&part.footprint);
            }
            let [x, y] = p.xy("at").unwrap_or_default();
            let a = p.get("at").and_then(|n| n.num(2)).unwrap_or(0.);
            p.set(position([at[0] + x * c - y * s, at[1] - x * s - y * c], a)?);
            renew(&mut p);
            node.items_mut().push(p);
        }
        for part in def.all("symbol") {
            // A placed symbol has the pins of all units, as in KiCad.
            if !part.arg(0).ends_with("_0") && !part.arg(0).ends_with("_1") {
                continue;
            }
            for pin in part.all("pin") {
                if let Some(n) = pin.get("number") {
                    node.items_mut()
                        .push(list("pin", [quote(&n.arg(0)), fresh()]))
                }
            }
        }
        let reference = node
            .all("property")
            .find(|p| p.arg(0) == "Reference")
            .ok_or("Missing library reference")?
            .arg(1);
        let mut instances =
            if let Some(template) = tree.all("symbol").find_map(|s| s.get("instances")) {
                template.clone()
            } else {
                let (project, here) = self.copy();
                let path = match here {
                    Some(here) => here.to_owned(),
                    None => format!("/{}", tree.get("uuid").ok_or("Missing root sheet UUID")?.arg(0)),
                };
                list(
                    "instances",
                    [list(
                        "project",
                        [
                            quote(project),
                            list("path", [quote(&path)]),
                        ],
                    )],
                )
            };
        for project in instances
            .items_mut()
            .iter_mut()
            .filter(|p| p.key() == "project")
        {
            for path in project.items_mut().iter_mut().filter(|p| p.key() == "path") {
                path.set(list("reference", [quote(&reference)]));
                path.set(list("unit", [num(unit as f64)]));
            }
        }
        node.items_mut().push(instances);
        if let Some(numbers) = numbers {
            let (project, here) = self.copy();
            clipboard::number(&mut [&mut node], project, here, numbers);
        }
        autoplace::arrange(&mut node, def, None);
        Ok((node, import))
    }
}

fn library_id(id: &str) -> Option<(&str, &str)> {
    let (lib, name) = id.split_once(':')?;
    [lib, name]
        .iter()
        .all(|s| {
            !s.is_empty() && !s.contains(['/', char::from(92), ':']) && *s != "." && *s != ".."
        })
        .then_some((lib, name))
}

/// KiCad's own libraries, shared with `symbol_browser::discover_libraries`.
fn library_folders(kind: &str) -> Vec<PathBuf> {
    crate::editors::symbol_browser::library_folders(kind)
}
/// `Library:Footprint` for all there are: the project's and the person's own libraries, then KiCad's.
pub(crate) fn library_footprints(folder: &Path) -> Vec<String> {
    footprint_files(folder).into_iter().map(|f| f.0).collect()
}
fn registrations(folder: &Path) -> Vec<(String, Option<PathBuf>)> {
    use crate::editors::lib_tables::{FP, globals, resolve};
    let mut entries = Vec::new();
    let dirs = library_folders("FOOTPRINT");
    let stock = dirs.iter().find(|p| p.is_dir()).map(PathBuf::as_path);
    for file in std::iter::once(folder.join(FP)).chain(globals(FP)) {
        let Some(root) = fs::read_to_string(file).ok().and_then(|s| sexpr::parse(&s).ok()) else { continue };
        for lib in root.all("lib") {
            let (Some(name), Some(uri)) = (lib.get("name"), lib.get("uri")) else { continue };
            let dir = if lib.flag("disabled") { None } else {
                resolve(&uri.arg(0), Some(folder), stock, false, &|k| std::env::var(k).ok())
            };
            entries.push((name.arg(0), dir));
        }
    }
    entries
}
/// The same with their files.
pub(crate) fn footprint_files(folder: &Path) -> Vec<(String, PathBuf)> {
    let mut seen = std::collections::HashSet::new();
    let mut libraries: Vec<_> = registrations(folder).into_iter().filter(|(name, _)| seen.insert(name.clone()))
        .filter_map(|(name, dir)| Some((name, dir?))).collect();
    // One folder of them all, the first that is there, as looking up a footprint does.
    let stock = library_folders("FOOTPRINT").into_iter().find(|dir| dir.is_dir());
    let mut stock: Vec<PathBuf> = stock.and_then(|dir| fs::read_dir(dir).ok()).into_iter().flatten().flatten().map(|e| e.path()).collect();
    stock.sort();
    libraries.extend(stock.into_iter().filter_map(|dir| Some((dir.file_name()?.to_str()?.strip_suffix(".pretty")?.to_owned(), dir))).filter(|l| seen.insert(l.0.clone())));

    let parts = |(name, dir): (String, PathBuf)| {
        let files = fs::read_dir(dir).into_iter().flatten().flatten();
        let mut parts: Vec<(String, PathBuf)> = files.filter_map(|e| Some((format!("{name}:{}", e.file_name().to_str()?.strip_suffix(".kicad_mod")?), e.path()))).collect();
        parts.sort();
        parts
    };
    libraries.into_iter().flat_map(parts).collect()
}
fn library_file(kind: &str, relative: PathBuf) -> Option<PathBuf> {
    library_folders(kind).into_iter().map(|base| base.join(&relative)).find(|path| path.is_file())
}

/// These symbols as their libraries have them now. Each file is read once, however many it has.
pub(crate) fn library_symbols<'a>(folder: &Path, ids: impl IntoIterator<Item = &'a str>) -> BTreeMap<String, R<Sexpr>> {
    let project = folder.ancestors().take(3).find(|dir| dir.join("sym-lib-table").is_file()).unwrap_or(folder);
    let listed = crate::editors::symbol_browser::discover_libraries(Some(project));
    let find = |lib: &str| -> R<PathBuf> {
        let file = listed.iter().find(|l| l.nickname == lib).map(|l| l.path.clone());
        file
            .ok_or_else(|| format!("Cannot locate {lib}.kicad_sym. Set KICAD10_SYMBOL_DIR"))
    };
    let mut files: BTreeMap<&str, R<Sexpr>> = BTreeMap::new();
    let one = |id: &'a str| -> R<Sexpr> {
        let (lib, name) = library_id(id).ok_or("Expected Library:Symbol")?;
        let read = |path: &Path| crate::editors::symbol_browser::read_library(path, name);
        let path = find(lib)?;
        // Of one kept as a folder only what this symbol needs is read.
        let mut def = if path.is_dir() {
            resolve_symbol(&read(&path)?, name, 0)?
        } else {
            resolve_symbol(files.entry(lib).or_insert_with(|| read(&path)).as_ref().map_err(Clone::clone)?, name, 0)?
        };
        def.items_mut()[1] = quote(id);
        // Older libraries number their fields. KiCad does not write that any more.
        for field in def.items_mut().iter_mut().filter(|n| n.key() == "property") {
            field.items_mut().retain(|n| n.key() != "id");
        }
        Ok(def)
    };
    let mut one = one;
    ids.into_iter().map(|id| (id.to_owned(), one(id))).collect()
}

fn resolve_symbol(library: &Sexpr, name: &str, depth: usize) -> R<Sexpr> {
    if depth >= 32 {
        return Err("Cyclic or overly deep symbol inheritance".into());
    }
    let cell = library
        .all("symbol")
        .find(|s| s.arg(0) == name)
        .ok_or_else(|| format!("Symbol {name} not found"))?;
    let Some(base) = cell.get("extends") else {
        return Ok(cell.clone());
    };
    let parent = base.arg(0);
    let mut out = resolve_symbol(library, &parent, depth + 1)?;
    out.items_mut()[1] = quote(name);
    for unit in out.items_mut().iter_mut().filter(|u| u.key() == "symbol") {
        let old = unit.arg(0);
        let suffix = old
            .strip_prefix(&parent)
            .ok_or("Unexpected inherited unit name")?;
        unit.items_mut()[1] = quote(&format!("{name}{suffix}"));
    }
    for child in cell.items().iter().skip(2) {
        match child.key() {
            // Whether it goes on boards and into lists is up to the symbol that all is derived from.
            "extends" | "exclude_from_sim" | "in_bom" | "on_board" | "in_pos_files" => continue,
            // What it leaves empty is as in the symbol it is derived from.
            "property"
                if child.arg(1).is_empty()
                    && matches!(child.arg(0).as_str(), "Reference" | "Value" | "Footprint" | "Datasheet" | "Description" | "ki_keywords" | "ki_fp_filters")
                    && out.all("property").any(|p| p.arg(0) == child.arg(0)) => {}
            "property" | "symbol" => {
                out.items_mut()
                    .retain(|c| c.key() != child.key() || c.arg(0) != child.arg(0));
                out.items_mut().push(child.clone());
            }
            _ => out.set(child.clone()),
        }
    }
    Ok(out)
}

/// Many of KiCad's own symbols on one sheet, for its ERC to compare with the library.
#[test]
#[ignore = "requires KICAD10_SYMBOL_DIR and KICAD_TEST_OUT; KICAD_TEST_EACH takes one of so many"]
fn library_symbols_are_as_kicad_has_them() {
    use crate::editors::symbol_browser::{discover_libraries, scan};
    let each = std::env::var("KICAD_TEST_EACH").map_or(10, |v| v.parse().unwrap());
    let mut all = scan(&discover_libraries(None));
    all.sort_by(|a, b| a.lib_id.cmp(&b.lib_id));
    let ids: Vec<String> = all.into_iter().step_by(each).map(|s| s.lib_id).collect();
    let mut defs = String::new();
    let mut placed = String::new();
    for (i, (id, def)) in library_symbols(Path::new("/"), ids.iter().map(String::as_str)).into_iter().enumerate() {
        defs.push_str(&def.unwrap_or_else(|e| panic!("{id}: {e}")).to_file());
        let at = [(i % 60) as f64 * 101.6, (i / 60) as f64 * 101.6];
        placed.push_str(&format!("(symbol (lib_id {}) (at {} {} 0) (unit 1) (uuid \"20000000-0000-4000-8000-{i:012}\") (property \"Reference\" \"X{i}\" (at 0 0 0)))\n", quote(&id).compact(), at[0], at[1]));
    }
    let text = format!("(kicad_sch (version 20260306) (generator \"eeschema\") (generator_version \"10.0\") (uuid \"11111111-1111-4111-8111-111111111111\") (paper \"A0\") (lib_symbols {defs}) {placed} (sheet_instances (path \"/\" (page \"1\"))))");
    fs::write(PathBuf::from(std::env::var_os("KICAD_TEST_OUT").unwrap()).join("many.kicad_sch"), text).unwrap();
    println!("{} symbols", ids.len());
}

#[test]
fn derived_units_and_fields() {
    let lib=sexpr::parse(r#"(kicad_symbol_lib (symbol "A" (property "Value" "A") (symbol "A_1_1")) (symbol "B" (extends "A") (property "Value" "B")) (symbol "C" (extends "C")))"#).unwrap();
    let flat = resolve_symbol(&lib, "B", 0).unwrap();
    assert_eq!(flat.get("symbol").unwrap().arg(0), "B_1_1");
    assert_eq!(flat.get("property").unwrap().arg(1), "B");
    assert!(flat.get("extends").is_none());
    assert!(resolve_symbol(&lib, "C", 0).is_err());
    let lib = sexpr::parse(r#"(kicad_symbol_lib
        (symbol "A" (property "Footprint" "P:SO-8") (property "Datasheet" "a.pdf") (property "ki_fp_filters" "SO*") (property "Extra" "x"))
        (symbol "B" (extends "A") (property "Footprint" "" (at 9 9 0)) (property "Datasheet" "b.pdf") (property "ki_fp_filters" "") (property "Extra" ""))
        (symbol "C" (extends "B") (property "Footprint" "") (property "Datasheet" "")))"#).unwrap();
    let flat = resolve_symbol(&lib, "C", 0).unwrap();
    let field = |key: &str| flat.all("property").filter(|p| p.arg(0) == key).map(|p| p.arg(1)).collect::<Vec<_>>();
    assert_eq!([field("Footprint"), field("Datasheet"), field("ki_fp_filters"), field("Extra")], [["P:SO-8"], ["b.pdf"], ["SO*"], [""]]);
}

#[test]
#[ignore = "requires a KiCad 10 board with tracks and footprints, FM1 sheets, kicad-cli and Blood"]
fn insert_and_reopen() {
    let mut board =
        Document::open(Path::new(&std::env::var_os("KICAD_TEST_BOARD").unwrap())).unwrap();
    let initial = board.text().unwrap();
    let scene = board.scene().unwrap();
    let mut last_error = String::new();
    let mut added = Vec::new();
    for item in scene.items() {
        let Shape::Line(a, b, width) = item.shape else {
            continue;
        };
        if item.layer != 0 || width <= 0. || board.kind(item.id).unwrap().0 != "track" {
            continue;
        }
        let mid = [(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.];
        let leg = Leg {
            layer: "F.Cu".into(),
            points: vec![a, mid, b],
        };
        match board.apply_actor(
            "route-agent",
            &Edit::Route {
                legs: vec![leg],
                vias: vec![],
                spans: vec![],
                width,
                via_size: 0.6,
                via_drill: 0.3,
                keep_loops: false, shove: false,
            },
        ) {
            Ok(ids) => {
                added = ids;
                break;
            }
            Err(e) => {
                last_error = e;
            }
        }
        if !last_error.contains("obstacle") && !last_error.contains("unambiguous") {
            break;
        }
    }
    assert_eq!(added.len(), 2, "{last_error}");
    assert_eq!(board.kind(added[0]).unwrap().0, "track");
    let fp = scene
        .items()
        .iter()
        .find(|x| board.kind(x.id).unwrap().0 == "footprint")
        .unwrap();
    let lib_id = board
        .properties(fp.id)
        .unwrap()
        .into_iter()
        .find(|p| p.0 == "Name")
        .unwrap()
        .1;
    let id = board
        .apply(&Edit::PlaceFootprint {
            lib_id,
            at: [20., 25.],
            angle: 90.,
        })
        .unwrap()[0];
    assert_eq!(board.kind(id).unwrap().0, "footprint");
    board.check().unwrap();
    board.undo().unwrap();
    board.undo_actor("route-agent").unwrap();
    assert!(board.text().unwrap() == initial);
    let path =
        PathBuf::from(std::env::var_os("KICAD_TEST_SHEETS").unwrap()).join("audio.kicad_sch");
    let mut sheet = Document::open(&path).unwrap();
    let original = sheet.text().unwrap();
    let wire = Edit::Wire {
        points: vec![[10., 10.], [15., 10.], [15., 20.]],
        bus: false,
    };
    let ids = sheet.apply(&wire).unwrap();
    assert_eq!(ids.len(), 2);
    let uid = sheet.uuid(ids[0]).unwrap();
    assert_eq!(sheet.find(&uid).unwrap(), ids[0]);
    let mut steps = 1;
    for edit in [
        Edit::PlaceSymbol {
            lib_id: "Device:C_Small".into(),
            at: [25., 25.],
            angle: 90.,
            numbers: None, part: Default::default()
        },
        Edit::PlaceSymbol {
            lib_id: "Device:R".into(),
            at: [35., 25.],
            angle: 0.,
            numbers: None, part: Default::default()
        },
        Edit::Junction { at: [15., 10.] },
        Edit::NoConnect { at: [25., 25.] },
        Edit::Label {
            at: [10., 10.],
            kind: crate::editors::tools::LabelKind::Local,
            text: "TEST".into(), turn: 0., shape: String::new(),
        },
        Edit::Wire {
            points: vec![[35., 20.], [40., 20.]],
            bus: true,
        },
    ] {
        assert_eq!(sheet.apply(&edit).unwrap().len(), 1);
        steps += 1;
    }
    sheet.check().unwrap();
    for _ in 0..steps {
        sheet.undo().unwrap();
    }
    assert!(sheet.text().unwrap() == original);
    assert!(sheet.find(&uid).is_err());
}

#[test]
fn new_parts_have_no_number() {
    assert_eq!(ref_placeholder("R12"), "R?");
    assert_eq!(ref_placeholder("U?"), "U?");
    assert_eq!(ref_placeholder("REF**"), "REF**");
}

/// A part keeps the name its library has in the project's table, not that of the folder.
#[test]
fn a_placed_footprint_is_named_by_its_library() {
    let folder = std::env::temp_dir().join(format!("kb-nickname-{}", std::process::id()));
    fs::create_dir_all(folder.join("Vendor.pretty")).unwrap();
    fs::write(folder.join("fp-lib-table"), r#"(fp_lib_table (lib (name "Local")(type "KiCad")(uri "${KIPRJMOD}/Vendor.pretty")(options "")(descr "")))"#).unwrap();
    fs::write(folder.join("Vendor.pretty/X.kicad_mod"), r#"(footprint "Y" (layer "F.Cu") (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu")))"#).unwrap();
    let mut doc = Doc::default();
    doc.folder = folder.clone();
    assert_eq!(doc.footprint("Local:X", [0., 0.], 0.).unwrap().arg(0), "Local:X");
    let file = folder.join("Vendor.pretty/X.kicad_mod");
    assert_eq!(doc.footprint(file.to_str().unwrap(), [0., 0.], 0.).unwrap().arg(0), "Vendor:X");
    std::mem::forget(doc);
    fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn a_placed_footprint_translates_dimensions_and_assigns_missing_uuid() {
    let tmp = tempfile::Builder::new().prefix("kb-fp-dim-").tempdir().unwrap();
    let lib = tmp.path().join("Dim.pretty");
    fs::create_dir_all(&lib).unwrap();
    let fp_file = lib.join("WithDim.kicad_mod");
    fs::write(
        &fp_file,
        r#"(footprint "WithDim"
            (layer "F.Cu")
            (dimension
                (type aligned)
                (layer "F.SilkS")
                (pts (xy 0 0) (xy 10 0))
                (height 3)
                (format (prefix "") (suffix "") (units 3) (units_format 0) (precision 4) (suppress_zeroes yes))
                (style (thickness 0.1) (arrow_length 0.5) (text_position_mode 0) (arrow_direction outward) (extension_height 0.3) (extension_offset 0.2) (keep_text_aligned yes))
                (gr_text "10" (at 5 3 0) (layer "F.SilkS") (effects (font (size 1 1) (thickness 0.15))))
            )
        )"#,
    )
    .unwrap();
    let mut doc = Doc::default();
    doc.folder = tmp.path().to_path_buf();
    let placed = doc.footprint(fp_file.to_str().unwrap(), [100., 50.], 90.).unwrap();
    let dim = placed.get("dimension").expect("dimension kept on placed footprint");
    assert!(dim.get("uuid").is_some(), "missing dimension uuid must be assigned on placement");
    let pts: Vec<[f64; 2]> = dim
        .get("pts")
        .unwrap()
        .all("xy")
        .map(|xy| [xy.num(0).unwrap(), xy.num(1).unwrap()])
        .collect();
    assert_eq!(pts.len(), 2);
    assert!((pts[0][0] - 100.).abs() < 1e-6 && (pts[0][1] - 50.).abs() < 1e-6);
    assert!((pts[1][0] - 100.).abs() < 1e-6 && (pts[1][1] - 40.).abs() < 1e-6);
    std::mem::forget(doc);
}
