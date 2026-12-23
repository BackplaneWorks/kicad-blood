//! Prepare additions off-document. Blood validates UUID ownership, claims
//! and the commit as one transaction, with one undo entry per tool gesture.
use super::*;
use crate::editors::{
    library::uuid,
    sexpr::{Sexpr, atom, list, num, quote},
    tools::{LabelKind, Leg},
};
use serde_json::json;

fn point(key: &str, p: XY) -> R<Sexpr> {
    for x in p {
        units(x)?;
    }
    Ok(list(key, p.map(num)))
}
fn fresh() -> Sexpr {
    list("uuid", [uuid()])
}
fn renew(node: &mut Sexpr) {
    if matches!(node.key(), "uuid" | "tstamp") {
        *node = fresh();
        return;
    }
    if let Sexpr::List(children) = node {
        for child in children {
            renew(child)
        }
    }
}
fn position([x, y]: XY, angle: f64) -> R<Sexpr> {
    for n in [x, y, angle] {
        units(n)?;
    }
    Ok(list("at", [num(x), num(y), num(angle)]))
}
fn wire(points: &[XY], bus: bool) -> R<Vec<Sexpr>> {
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
    fn route(
        &mut self,
        legs: &[Leg],
        vias: &[XY],
        width: f64,
        size: f64,
        drill: f64,
    ) -> R<Vec<Sexpr>> {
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
        for &v in vias {
            add(v, v, size, mask)?;
        }
        if path.is_empty() {
            return Err("Empty route".into());
        }
        // Reject direct foreign-copper intersections. A full project DRC is
        // still needed for clearance classes and manufacturing constraints.
        let collisions = self.zone_read(
            "route.board_hits",
            &json!({"net":net,"path":path,"copper":0,"edge":0,"hole":0}),
        )?;
        if !serde_json::from_str::<Vec<Value>>(&collisions)
            .map_err(|e| e.to_string())?
            .is_empty()
        {
            return Err("Blood found an obstacle on this route".into());
        }
        let ids: Vec<_> = path.iter().map(|_| uuid().text()).collect();
        let additions = preview(
            "route.additions",
            &json!({"world":[],"path":path,"layers":layers,"ids":ids,"names":[{"net":1,"name":net}],"drill":units(drill)?}),
        )?;
        let records = additions
            .as_array()
            .filter(|a| a.len() == ids.len())
            .ok_or("Blood rejected route additions")?;
        records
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
            .collect()
    }

    pub(super) fn insert(&mut self, actor: &str, edit: &Edit) -> R<Vec<u64>> {
        let nodes = match edit {
            Edit::PlaceSymbol { lib_id, at, angle } if self.kind == KB_DOC_SCHEMATIC => {
                vec![self.symbol(lib_id, *at, *angle)?]
            }
            Edit::PlaceFootprint { lib_id, at, angle } if self.kind == KB_DOC_BOARD => {
                vec![self.footprint(lib_id, *at, *angle)?]
            }
            Edit::Route {
                legs,
                vias,
                width,
                via_size,
                via_drill,
            } if self.kind == KB_DOC_BOARD => {
                self.route(legs, vias, *width, *via_size, *via_drill)?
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
            Edit::Label { at, text, kind } if self.kind == KB_DOC_SCHEMATIC => {
                let name = match kind {
                    LabelKind::Local => "label",
                    LabelKind::Global => "global_label",
                    LabelKind::Hier => "hierarchical_label",
                };
                let mut label = list(
                    name,
                    [
                        quote(text),
                        position(*at, 0.)?,
                        list(
                            "effects",
                            [
                                list("font", [list("size", [num(1.27), num(1.27)])]),
                                list("justify", [atom("left")]),
                            ],
                        ),
                        fresh(),
                    ],
                );
                if name != "label" {
                    label.items_mut().insert(2, list("shape", [atom("input")]))
                }
                vec![label]
            }
            _ => return Err("Unsupported placement for this document".into()),
        };
        if nodes.is_empty() {
            return Err("No items to add".into());
        }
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
        for (node, &(hi, lo)) in nodes.iter().zip(&keys) {
            let text = node.compact();
            if let Err(e) = status("insert", unsafe {
                api().kb_tx_put(self.h, tx, hi, lo, text.as_ptr(), text.len())
            }) {
                status("rollback", unsafe { api().kb_tx_rollback(self.h, tx) })?;
                return Err(e);
            }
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

fn ref_placeholder(reference: &str) -> String {
    format!(
        "{}?",
        reference.trim_end_matches(|c: char| c.is_ascii_digit() || c == '?')
    )
}

impl Doc {
    fn footprint(&self, lib: &str, at: XY, angle: f64) -> R<Sexpr> {
        let mut node = if lib.ends_with(".kicad_mod") {
            let path = Path::new(lib);
            let mut n = sexpr::parse(&fs::read_to_string(path).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
            if n.key() != "footprint" || n.items().len() < 2 {
                return Err("Expected KiCad footprint".into());
            }
            if let Some(name) = path
                .parent()
                .and_then(|dir| dir.file_name())
                .and_then(|s| s.to_str())
                .and_then(|s| s.strip_suffix(".pretty"))
            {
                let id = format!("{name}:{}", n.arg(0));
                n.items_mut()[1] = quote(&id);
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
        if node.get("group").is_some() {
            return Err("Grouped footprints require member remapping".into());
        }
        let prev = node
            .at(&["transform", "rotate"])
            .and_then(|n| n.num(0))
            .or_else(|| node.get("at")?.num(2))
            .unwrap_or(0.);
        units(angle)?;
        let delta = angle - prev;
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
        Ok(node)
    }

    fn symbol(&mut self, lib: &str, at: XY, angle: f64) -> R<Sexpr> {
        if angle % 90. != 0. {
            return Err("Symbols rotate in 90 degree steps".into());
        }
        let tree = sexpr::parse(&decode_snapshot(self.render()?)?).map_err(|e| e.to_string())?;
        let def = tree
            .get("lib_symbols")
            .and_then(|n| n.all("symbol").find(|n| n.arg(0) == lib))
            .ok_or("Symbol definition missing from this sheet's lib_symbols")?;
        if def.get("extends").is_some() {
            return Err("Unresolved derived symbol".into());
        }
        let mut node = list(
            "symbol",
            [
                list("lib_id", [quote(lib)]),
                position(at, angle)?,
                list("unit", [num(1.)]),
                fresh(),
            ],
        );
        for flag in ["exclude_from_sim", "in_bom", "on_board", "in_pos_files"] {
            if let Some(f) = def.get(flag) {
                node.set(f.clone())
            }
        }
        let (s, c) = angle.to_radians().sin_cos();
        for property in def.all("property") {
            let mut p = property.clone();
            if p.arg(0) == "Reference" && p.items().len() >= 3 {
                let text = ref_placeholder(&p.arg(1));
                p.items_mut()[2] = quote(&text);
            }
            let [x, y] = p.xy("at").unwrap_or_default();
            let a = p.get("at").and_then(|n| n.num(2)).unwrap_or(0.);
            p.set(position([at[0] + x * c - y * s, at[1] - x * s - y * c], a)?);
            renew(&mut p);
            node.items_mut().push(p);
        }
        for part in def.all("symbol") {
            if !part.arg(0).ends_with("_0_1")
                && !part.arg(0).ends_with("_1_1")
                && !part.arg(0).ends_with("_0_0")
                && !part.arg(0).ends_with("_1_0")
            {
                continue;
            }
            for pin in part.all("pin") {
                if let Some(n) = pin.get("number") {
                    node.items_mut()
                        .push(list("pin", [quote(&n.arg(0)), fresh()]))
                }
            }
        }
        Ok(node)
    }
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
                width,
                via_size: 0.6,
                via_drill: 0.3,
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
        },
        Edit::Junction { at: [15., 10.] },
        Edit::NoConnect { at: [25., 25.] },
        Edit::Label {
            at: [10., 10.],
            kind: LabelKind::Local,
            text: "TEST".into(),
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
