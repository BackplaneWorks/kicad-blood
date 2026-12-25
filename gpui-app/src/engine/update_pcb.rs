//! Update PCB from Schematic: the board's parts are matched to the schematic's symbols and take over
//! what the schematic says of them. Worked out first, then written as one undoable step.
use super::board_edits::{flip_footprint, fresh};
use super::*;
use crate::editors::schematic_hierarchy::HierarchyTree;
use crate::editors::sexpr::{Sexpr, atom, list, num, quote};
use crate::canvas::Rect;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UpdateOptions {
    /// Match by reference where the link to the symbol is missing or another's, and mend the link.
    pub relink: bool,
    /// Remove parts the schematic does not have. Locked and board-only parts stay.
    pub delete_extra: bool,
    /// Exchange a part for the footprint the schematic names now.
    pub replace: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateKind {
    Add,
    Remove,
    Replace,
    Change,
    /// Copper that takes a net's new name.
    Net,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UpdateLine {
    pub kind: UpdateKind,
    pub reference: String,
    pub value: String,
    pub footprint: String,
    pub detail: String,
}

/// What the board would become.
#[derive(Default)]
pub struct BoardUpdate {
    pub lines: Vec<UpdateLine>,
    pub warnings: Vec<String>,
    pub(super) batch: Batch,
    pub(super) revision: u64,
    /// Tells the sheets it was made from: their nets may change without a line of the list doing so.
    pub sheets: u64,
}

pub(super) const MATCHES: &str = "The board already matches the schematic";

/// A symbol as the netlist gives it.
pub(super) struct Part {
    reference: String,
    value: String,
    footprint: String,
    /// The link a new part gets.
    path: String,
    /// Every unit's link: a part on the board may have been given any of them.
    units: Vec<String>,
    sheet: String,
    file: String,
    flags: Vec<(&'static str, bool)>,
    fields: Vec<(String, String)>,
}

pub(super) struct Node {
    pub(super) net: String,
    function: String,
    kind: String,
}

/// Properties the netlist adds for itself, or that are written elsewhere on a part.
fn is_field(name: &str) -> bool {
    !matches!(name, "Reference" | "Value" | "Footprint" | "Sheetname" | "Sheetfile" | "dnp" | "private")
        && !name.starts_with("ki_")
        && !name.starts_with("exclude_from_")
}

pub(super) fn word(n: &Sexpr, key: &str) -> String {
    n.get(key).map(|c| c.arg(0)).unwrap_or_default()
}

/// What the sheets say of a reference that the netlist leaves out.
#[derive(Default)]
pub struct Drawn {
    /// The link of every unit; the netlist gives one unit's.
    units: Vec<String>,
    /// Attributes of a footprint, and whether it has them.
    flags: Vec<(&'static str, bool)>,
}
pub type Sheets = BTreeMap<String, Drawn>;

pub(super) fn read_sheets(read: &Schematic) -> Sheets {
    let tree = &read.tree;
    let sheets: BTreeMap<&Path, &Sexpr> = read.files.iter().map(|(path, sheet)| (path.as_path(), sheet)).collect();
    let mut out = Sheets::new();
    for node in tree.nodes.iter().filter(|n| !n.missing && !n.looped) {
        let Some(sheet) = sheets.get(node.file.as_path()) else { continue };
        let here = node.board_path();
        let place = tree.kicad_instance_path(node);
        for symbol in sheet.all("symbol") {
            let path = symbol
                .get("instances")
                .into_iter()
                .flat_map(|i| i.all("project"))
                .flat_map(|p| p.all("path"))
                .find(|p| p.arg(0) == place);
            if let Some(path) = path {
                let drawn = out.entry(word(path, "reference")).or_default();
                drawn.units.push(format!("{here}/{}", word(symbol, "uuid")));
                for (key, flag) in [("in_bom", "exclude_from_bom"), ("in_pos_files", "exclude_from_pos_files")] {
                    let said = symbol.get(key).map(|v| v.arg(0));
                    if let Some(said) = said.filter(|_| drawn.flags.iter().all(|f| f.0 != flag)) {
                        drawn.flags.push((flag, said == "no"));
                    }
                }
            }
        }
    }
    out
}

pub(super) fn read_netlist(n: &Sexpr, folder: &Path) -> R<(Vec<Part>, BTreeMap<(String, String), Node>)> {
    let folder = folder.to_string_lossy();
    let mut parts = vec![];
    for c in n.get("components").ok_or("The netlist lists no parts")?.all("comp") {
        let own: Vec<(String, String)> = c.all("property").map(|p| (word(p, "name"), word(p, "value"))).collect();
        // KiCad lists the person's own fields in both places.
        let listed = c.get("fields").into_iter().flat_map(|f| f.all("field")).map(|f| (word(f, "name"), f.arg(1)));
        let said = |key: &str| own.iter().find(|p| p.0 == key).map(|p| p.1.clone()).unwrap_or_default();
        let mut fields: Vec<(String, String)> = vec![];
        for (name, value) in listed.chain(own.iter().cloned()) {
            if is_field(&name) && fields.iter().all(|f| f.0 != name) {
                fields.push((name, value));
            }
        }
        for (key, name) in [("datasheet", "Datasheet"), ("description", "Description")] {
            if let Some(v) = c.get(key) {
                fields.push((name.into(), v.arg(0)));
            }
        }
        let file = said("Sheetfile");
        // One id for each unit of the symbol, after the path of its sheet. Older engines wrote both as one.
        let sheet = c.at(&["sheetpath", "tstamps"]).map(|s| s.arg(0)).unwrap_or_default();
        let ids = c.get("tstamps").map(|t| (0..t.items().len().saturating_sub(1)).map(|i| t.arg(i)).collect()).unwrap_or(vec![]);
        let links: Vec<String> = ids
            .into_iter()
            .map(|id: String| if id.starts_with('/') { id } else { format!("{}/{id}", sheet.trim_end_matches('/')) })
            .collect();
        parts.push(Part {
            reference: word(c, "ref"),
            value: word(c, "value"),
            footprint: word(c, "footprint"),
            path: links.first().cloned().unwrap_or_default(),
            units: links,
            sheet: c.at(&["sheetpath", "names"]).map(|s| s.arg(0)).unwrap_or_default(),
            file: file.strip_prefix(&*folder).map(|f| f.trim_start_matches('/').to_owned()).unwrap_or(file),
            flags: vec![("dnp", own.iter().any(|p| p.0 == "dnp"))],
            fields,
        });
    }
    let mut nodes = BTreeMap::new();
    for net in n.get("nets").ok_or("The netlist lists no nets")?.all("net") {
        let name = word(net, "name");
        for p in net.all("node") {
            let mut kind = word(p, "pintype");
            if name.starts_with("unconnected-(") && !kind.contains("no_connect") {
                kind += "+no_connect";
            }
            let node = Node { net: name.clone(), function: word(p, "pinfunction"), kind };
            nodes.insert((word(p, "ref"), word(p, "pin")), node);
        }
    }
    // A pad's function is the pin's name, an underscore and its number. Engines that leave the
    // number out do so on every pin, and a pin may itself be called Pin_1, so look at all of them.
    let numbered = |pin: &str, n: &Node| n.function.is_empty() || n.function.ends_with(&format!("_{pin}"));
    if !nodes.iter().all(|((_, pin), n)| numbered(pin, n)) {
        for ((_, pin), n) in nodes.iter_mut().filter(|(_, n)| !n.function.is_empty()) {
            n.function = format!("{}_{pin}", n.function);
        }
    }
    Ok((parts, nodes))
}

pub(super) fn property<'a>(fp: &'a Sexpr, name: &str) -> Option<&'a Sexpr> {
    fp.all("property").find(|p| p.arg(0) == name)
}
pub(super) fn said(fp: &Sexpr, name: &str) -> String {
    property(fp, name).map(|p| p.arg(1)).unwrap_or_default()
}
pub(super) fn has(fp: &Sexpr, attribute: &str) -> bool {
    fp.get("attr").is_some_and(|a| a.items().iter().any(|w| w.text() == attribute))
}
pub(super) fn on_back(fp: &Sexpr) -> bool {
    word(fp, "layer") == "B.Cu"
}

/// Set a text property, adding a hidden one when the part has none. False when it said so already.
fn say(fp: &mut Sexpr, name: &str, value: &str) -> bool {
    if let Some(p) = fp.items_mut().iter_mut().find(|p| p.key() == "property" && p.arg(0) == name) {
        if p.arg(1) == value {
            return false;
        }
        p.items_mut()[2] = quote(value);
        // The outlines drawn for the old words.
        p.items_mut().retain(|c| c.key() != "render_cache");
        return true;
    }
    let back = on_back(fp);
    let mut effects = vec![list(
        "font",
        [list("size", [num(1.), num(1.)]), list("thickness", [num(0.15)])],
    )];
    if back {
        effects.push(list("justify", [atom("mirror")]));
    }
    let angle = fp.at(&["transform", "rotate"]).and_then(|r| r.num(0)).or_else(|| fp.get("at")?.num(2)).unwrap_or(0.);
    let node = list(
        "property",
        [
            quote(name),
            quote(value),
            list("at", [num(0.), num(0.), num(angle)]),
            list("unlocked", [atom("yes")]),
            list("layer", [quote(if back { "B.Fab" } else { "F.Fab" })]),
            list("hide", [atom("yes")]),
            fresh(),
            list("effects", effects),
        ],
    );
    let after = fp.items().iter().rposition(|p| p.key() == "property").map_or(fp.items().len(), |i| i + 1);
    fp.items_mut().insert(after, node);
    true
}

/// Set a one-word child such as `(path "…")`. False when it said so already.
pub(super) fn name(fp: &mut Sexpr, key: &str, value: &str) -> bool {
    if word(fp, key) == value {
        return false;
    }
    if fp.get(key).is_some() {
        fp.set(list(key, [quote(value)]));
        return true;
    }
    let after = fp
        .items()
        .iter()
        .rposition(|p| matches!(p.key(), "property" | "path" | "sheetname"))
        .map_or(fp.items().len(), |i| i + 1);
    fp.items_mut().insert(after, list(key, [quote(value)]));
    true
}

pub(super) fn set_flag(fp: &mut Sexpr, flag: &str, on: bool) -> bool {
    if has(fp, flag) == on {
        return false;
    }
    match fp.get_mut("attr") {
        Some(a) if on => a.items_mut().push(atom(flag)),
        Some(a) => a.items_mut().retain(|w| w.text() != flag),
        None => fp.set(list("attr", [atom(flag)])),
    }
    // An empty list does not read back.
    fp.items_mut().retain(|c| c.key() != "attr" || c.items().len() > 1);
    true
}

/// How a part reads now against the schematic. Pads that change net are told to `moved`.
fn bring_up(
    fp: &mut Sexpr, part: &Part, nodes: &BTreeMap<(String, String), Node>, moved: &mut dyn FnMut(&str, &str),
) -> Vec<String> {
    let mut told = vec![];
    let old = said(fp, "Reference");
    if say(fp, "Reference", &part.reference) {
        told.push(format!("was {old}"));
    }
    let old = said(fp, "Value");
    if say(fp, "Value", &part.value) {
        told.push(format!("value {old} → {}", part.value));
    }
    for (field, value) in &part.fields {
        if say(fp, field, value) {
            told.push(format!("{field} {value}"));
        }
    }
    // A link to another unit of the same symbol is as good.
    let path = Some(word(fp, "path")).filter(|p| part.units.contains(p)).unwrap_or_else(|| part.path.clone());
    // Every part has these two, if only empty.
    for field in ["Datasheet", "Description"] {
        if property(fp, field).is_none() {
            say(fp, field, "");
        }
    }
    let links = [("path", &path), ("sheetname", &part.sheet), ("sheetfile", &part.file)];
    if links.map(|(key, v)| name(fp, key, v)).contains(&true) {
        told.push("link to its symbol".into());
    }
    for &(flag, on) in &part.flags {
        if set_flag(fp, flag, on) {
            told.push(format!("{} {}", flag.replace('_', " "), if on { "on" } else { "off" }));
        }
    }
    let mut nets = vec![];
    for pad in fp.items_mut().iter_mut().filter(|p| p.key() == "pad") {
        let number = pad.arg(0);
        if number.is_empty() {
            continue;
        }
        let before = word(pad, "net");
        let node = nodes.get(&(part.reference.clone(), number.clone()));
        let after = node.map(|n| n.net.as_str()).unwrap_or_default();
        moved(&before, after);
        if before != after {
            let line = format!("pad {number} {} → {}", or_none(&before), or_none(after));
            if !nets.contains(&line) {
                nets.push(line);
            }
        }
        let says = node.map_or(["", "", ""], |n| [n.net.as_str(), &n.function, &n.kind]);
        for (key, v) in ["net", "pinfunction", "pintype"].into_iter().zip(says) {
            if v.is_empty() {
                pad.items_mut().retain(|c| c.key() != key);
            } else if word(pad, key) != v {
                if key != "net" && !told.iter().any(|t| t == "pin names") {
                    told.push("pin names".into());
                }
                pad.set(list(key, [quote(v)]));
            }
        }
    }
    told.extend(nets);
    told
}
fn or_none(net: &str) -> &str {
    if net.is_empty() { "no net" } else { net }
}

/// A part's own extent around its origin, from its pads and drawing.
fn extent(fp: &Sexpr) -> Rect {
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    let mut take = |[x, y]: XY, r: f64| {
        b = [b[0].min(x - r), b[1].min(y - r), b[2].max(x + r), b[3].max(y + r)];
    };
    for c in fp.items() {
        if c.key() == "pad" {
            let size = c.xy("size").unwrap_or([0.; 2]);
            c.xy("at").into_iter().for_each(|p| take(p, size[0].max(size[1]) / 2.));
        } else if c.key().starts_with("fp_") && !c.key().starts_with("fp_text") {
            let r = match (c.xy("center"), c.xy("end")) {
                (Some(a), Some(e)) => (a[0] - e[0]).hypot(a[1] - e[1]),
                _ => 0.,
            };
            ["start", "mid", "end", "center"].iter().filter_map(|k| c.xy(k)).for_each(|p| take(p, r));
            c.get("pts").into_iter().flat_map(|p| p.all("xy")).for_each(|p| {
                take([p.num(0).unwrap_or(0.), p.num(1).unwrap_or(0.)], 0.);
            });
        }
    }
    if b[0] > b[2] { [-1., -1., 1., 1.] } else { b }
}

impl Doc {
    /// The part's new footprint where the old one is, on its side, under its uuid.
    pub(super) fn exchanged(&self, old: &Sexpr, id: &str) -> R<Sexpr> {
        let at = old.at(&["transform", "translate"]).or_else(|| old.get("at")).ok_or("The part has no place")?;
        let at = [at.num(0).unwrap_or(0.), at.num(1).unwrap_or(0.)];
        let angle = old.at(&["transform", "rotate"]).and_then(|r| r.num(0)).or_else(|| old.get("at")?.num(2)).unwrap_or(0.);
        let back = on_back(old);
        let mut new = self.footprint(id, at, if back { 180. - angle } else { angle })?;
        if back {
            flip_footprint(&mut new, at[0], self.copper())?;
        }
        if let Some(u) = board_edits::identity(old) {
            new.set(list("uuid", [quote(&u.arg(0))]));
        }
        if old.flag("locked") {
            new.items_mut().insert(2, list("locked", [atom("yes")]));
        }
        // What the part says stays, also in fields the library knows nothing of.
        for p in old.all("property") {
            if property(&new, &p.arg(0)).is_some() {
                say(&mut new, &p.arg(0), &p.arg(1));
            } else {
                let after = new.items().iter().rposition(|c| c.key() == "property").map_or(new.items().len(), |i| i + 1);
                new.items_mut().insert(after, p.clone());
            }
        }
        Ok(new)
    }

    pub(super) fn plan_board_update(
        &mut self, netlist: &Sexpr, mut sheets: Sheets, options: UpdateOptions,
    ) -> R<BoardUpdate> {
        if self.kind != KB_DOC_BOARD {
            return Err("Only a board can be updated from a schematic".into());
        }
        self.named_nets()?;
        let (mut parts, nodes) = read_netlist(netlist, &self.folder)?;
        for p in &mut parts {
            let drawn = sheets.remove(&p.reference).unwrap_or_default();
            p.units = drawn.units;
            p.flags.extend(drawn.flags);
            if !p.units.contains(&p.path) {
                p.units.push(p.path.clone());
            }
        }
        let mut out = BoardUpdate { revision: self.rev, ..Default::default() };
        let mut there: Vec<(Raw, Sexpr)> = vec![];
        for t in self.items.iter().filter(|t| t.kind == KB_ITEM_FOOTPRINT) {
            there.push((*t, self.expression(*t)?));
        }
        let mut by_path: BTreeMap<String, usize> = BTreeMap::new();
        let mut by_name: BTreeMap<String, usize> = BTreeMap::new();
        for (i, (_, fp)) in there.iter().enumerate() {
            let path = word(fp, "path");
            if !path.is_empty() {
                by_path.entry(path).or_insert(i);
            }
            by_name.entry(said(fp, "Reference")).or_insert(i);
        }

        // What each net's pads are on afterwards.
        let mut became: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut used = BTreeSet::new();
        let mut added: Vec<(&Part, Sexpr)> = vec![];
        for part in &parts {
            let line = |kind, detail| UpdateLine {
                kind,
                reference: part.reference.clone(),
                value: part.value.clone(),
                footprint: part.footprint.clone(),
                detail,
            };
            let found = if options.relink { by_name.get(&part.reference) } else { part.units.iter().find_map(|u| by_path.get(u)) };
            let Some(&i) = found.filter(|i| !used.contains(*i)) else {
                if part.footprint.is_empty() {
                    out.warnings.push(format!("{} has no footprint", part.reference));
                    continue;
                }
                match self.footprint(&part.footprint, [0.; 2], 0.) {
                    Ok(mut fp) => {
                        bring_up(&mut fp, part, &nodes, &mut |_, _| {});
                        added.push((part, fp));
                        out.lines.push(line(UpdateKind::Add, "new part".into()));
                    }
                    Err(e) => out.warnings.push(format!("{}: {} cannot be read: {e}", part.reference, part.footprint)),
                }
                continue;
            };
            used.insert(i);
            let old = &there[i].1;
            let mut fp = old.clone();
            let mut kind = UpdateKind::Change;
            let mut told = vec![];
            if !part.footprint.is_empty() && fp.arg(0) != part.footprint {
                if !options.replace {
                    out.warnings.push(format!("{} keeps {}; the schematic names {}", part.reference, fp.arg(0), part.footprint));
                } else {
                    let mut named = old.clone();
                    board_edits::by_uuid(&mut named);
                    let old = &named;
                    match self.exchanged(old, &part.footprint) {
                        Ok(new) => {
                            told.push(format!("{} → {}", fp.arg(0), part.footprint));
                            fp = new;
                            kind = UpdateKind::Replace;
                        }
                        Err(e) => out.warnings.push(format!("{}: {} cannot be read: {e}", part.reference, part.footprint)),
                    }
                }
            }
            if kind == UpdateKind::Replace {
                // The new pads have no net yet; the old ones tell where the copper was.
                bring_up(&mut old.clone(), part, &nodes, &mut |a, b| {
                    became.entry(a.into()).or_default().insert(b.into());
                });
                bring_up(&mut fp, part, &nodes, &mut |_, _| {});
            } else {
                told.extend(bring_up(&mut fp, part, &nodes, &mut |a, b| {
                    became.entry(a.into()).or_default().insert(b.into());
                }));
            }
            if fp != *old {
                out.lines.push(line(kind, told.join(", ")));
                out.batch.put.push(fp);
            }
        }

        let mut extra = 0;
        for (i, (raw, fp)) in there.iter().enumerate() {
            if used.contains(&i) || has(fp, "board_only") {
                continue;
            }
            if !options.delete_extra {
                extra += 1;
                continue;
            }
            let reference = said(fp, "Reference");
            if fp.flag("locked") {
                out.warnings.push(format!("{reference} is not in the schematic, but it is locked and stays"));
                continue;
            }
            out.lines.push(UpdateLine {
                kind: UpdateKind::Remove,
                reference,
                value: said(fp, "Value"),
                footprint: fp.arg(0),
                detail: "not in the schematic".into(),
            });
            out.batch.gone.push(*raw);
        }
        if extra > 0 {
            out.warnings.push(if extra == 1 {
                "1 part is not in the schematic and stays".into()
            } else {
                format!("{extra} parts are not in the schematic and stay")
            });
        }

        self.rename_copper(&became, &nodes, &mut out)?;
        self.lay_out(added, &mut out);
        Ok(out)
    }

    /// Tracks, vias and zones follow a net whose pads all went to one other.
    fn rename_copper(
        &self, became: &BTreeMap<String, BTreeSet<String>>, nodes: &BTreeMap<(String, String), Node>, out: &mut BoardUpdate,
    ) -> R<()> {
        let nets: BTreeSet<&str> = nodes.values().map(|n| n.net.as_str()).collect();
        let mut counts: BTreeMap<(&str, &str), usize> = BTreeMap::new();
        let mut left: BTreeMap<&str, usize> = BTreeMap::new();
        for t in &self.items {
            if t.parent != KB_NONE || t.net_len == 0 || !matches!(t.kind, KB_ITEM_TRACK | KB_ITEM_VIA | KB_ITEM_ZONE) {
                continue;
            }
            let net = self.text_at(t.net_off, t.net_len)?;
            let to = became.get_key_value(net).filter(|b| b.1.len() == 1).and_then(|b| b.1.first());
            match to {
                Some(to) if to == net => {}
                Some(to) if !to.is_empty() => {
                    let mut n = self.expression(*t)?;
                    n.set(list("net", [quote(to)]));
                    out.batch.put.push(n);
                    *counts.entry((net, to)).or_default() += 1;
                }
                _ if nets.contains(net) => {
                    if became.get(net).is_some_and(|b| b.len() > 1) {
                        *left.entry(net).or_default() += 1;
                    }
                }
                _ => *left.entry(net).or_default() += 1,
            }
        }
        for ((from, to), n) in counts {
            out.lines.push(UpdateLine {
                kind: UpdateKind::Net,
                reference: to.into(),
                value: String::new(),
                footprint: String::new(),
                detail: format!("{n} tracks, vias and zones of {from}"),
            });
        }
        for (net, n) in left {
            out.warnings.push(format!("{n} tracks, vias and zones stay on {net}, whose pads went elsewhere. Run DRC"));
        }
        Ok(())
    }

    /// New parts stand in rows to the right of the board, sheet by sheet.
    fn lay_out(&self, mut added: Vec<(&Part, Sexpr)>, out: &mut BoardUpdate) {
        const GAP: f64 = 1.;
        let mm = |v: i64| v as f64 / 1e6;
        let mut board = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        for t in self.items.iter().filter(|t| t.x0 <= t.x1 && t.prim_count > 0) {
            board = [board[0].min(mm(t.x0)), board[1].min(mm(t.y0)), board[2].max(mm(t.x1)), board[3].max(mm(t.y1))];
        }
        if board[0] > board[2] {
            board = [0., 0., 100., 100.];
        }
        added.sort_by(|a, b| {
            let key = |p: &Part| (p.sheet.clone(), crate::editors::library::natural(&p.reference));
            key(a.0).cmp(&key(b.0))
        });
        let grid = |v: f64| (v / 0.5).ceil() * 0.5;
        let left = grid(board[2] + 5.);
        let area: f64 = added.iter().map(|(_, f)| extent(f)).map(|b| (b[2] - b[0] + GAP) * (b[3] - b[1] + GAP)).sum();
        let width = (area * 1.5).sqrt().max(40.);
        let (mut x, mut y, mut tall, mut sheet) = (left, grid(board[1]), 0f64, None);
        for (part, mut fp) in added {
            let b = extent(&fp);
            let size = [b[2] - b[0], b[3] - b[1]];
            let next = sheet.is_some_and(|s| s != &part.sheet);
            if x > left && (next || x + size[0] > left + width) {
                (x, y, tall) = (left, grid(y + tall + if next { 4. * GAP } else { GAP }), 0.);
            }
            sheet = Some(&part.sheet);
            let at = [grid(x - b[0]), grid(y - b[1])];
            // It was made at the origin. Its dimensions, pictures and barcodes are in board coordinates.
            board_edits::shift(&mut fp, at);
            x = at[0] + b[2] + GAP;
            tall = tall.max(at[1] + b[3] - y);
            out.batch.made.push(out.batch.put.len());
            out.batch.put.push(fp);
        }
    }
}

/// A schematic as an update reads it: as it stands, with what is unsaved in any pane or by any agent.
pub(super) struct Schematic {
    pub(super) tree: HierarchyTree,
    pub(super) files: Vec<(PathBuf, Sexpr)>,
    pub(super) netlist: Sexpr,
    /// Tells its contents from others.
    pub(super) mark: u64,
}

pub(super) fn schematic(root: &Path) -> R<Schematic> {
    use std::hash::{Hash, Hasher};
    // No agent changes a sheet between the tree, the sheets and the netlist.
    let _turn = agents::person();
    let mut mark = std::hash::DefaultHasher::new();
    let mut read: BTreeMap<PathBuf, Sexpr> = BTreeMap::new();
    let tree = HierarchyTree::read(root, &mut |file| {
        if let Some(known) = read.get(file) {
            return Ok(known.clone());
        }
        let text = text_of(file)?;
        (file, &text).hash(&mut mark);
        let sheet = sexpr::parse(&text).map_err(|e| format!("{}: {e}", file.display()))?;
        read.insert(file.to_owned(), sheet.clone());
        Ok(sheet)
    })?;
    fs::read(root.with_extension("kicad_pro")).ok().hash(&mut mark);
    let mark = mark.finish();
    let files: Vec<_> = tree.unique_files().into_iter().filter_map(|f| read.remove_entry(&f)).collect();
    let paths: Vec<_> = files.iter().map(|f| f.0.clone()).collect();
    let live = ask_open(&paths, "SchExportNetlist", serde_json::json!({ "root": root, "mark": mark.to_string() })).transpose();
    let reply = live
        .unwrap_or_else(|| dispatch("sch.export_netlist", &serde_json::json!({ "schematic": root })))
        .map_err(|e| format!("Cannot read the schematic: {e}"))?;
    if let Some(e) = reply["error"].as_str() {
        return Err(format!("Cannot read the schematic: {e}"));
    }
    let text = reply["netlist"].as_str().ok_or("The engine gave no netlist")?;
    Ok(Schematic { tree, files, netlist: sexpr::parse(text).map_err(|e| e.to_string())?, mark })
}

impl Document {
    /// What updating this board from its schematic, as that stands, would change.
    pub fn plan_update(&mut self, root: &Path, options: UpdateOptions) -> R<BoardUpdate> {
        let read = schematic(root)?;
        let _turn = self.turn()?;
        let plan = self.engine.plan_update(&read.netlist, read_sheets(&read), options)?;
        Ok(BoardUpdate { sheets: read.mark, ..plan })
    }

    /// Carry out a plan as one step. Gives the ids of the new parts.
    pub fn update_board(&mut self, update: BoardUpdate) -> R<Vec<u64>> {
        if update.lines.is_empty() {
            return Err(MATCHES.into());
        }
        let adds = !update.batch.made.is_empty();
        let ids = self.mutate(Actor::Person, Step::Edit, |engine, id| {
            // A plan is carried out once.
            engine.commit_update(id, update.again())
        })?;
        Ok(if adds { ids } else { vec![] })
    }
}

impl BoardUpdate {
    fn again(&self) -> Self {
        Self {
            batch: Batch { put: self.batch.put.clone(), gone: self.batch.gone.clone(), made: self.batch.made.clone(), ..Batch::default() },
            revision: self.revision,
            ..Default::default()
        }
    }
}

#[cfg(test)]
#[path = "update_pcb_tests.rs"]
mod tests;

#[test]
#[ignore = "KICAD_TEST_FILE pointing to KiCad issue23403.kicad_sch"]
fn separate_project_roots_use_board_links_without_the_top_uuid() {
    let file = std::env::var_os("KICAD_TEST_FILE").unwrap();
    let sheets = read_sheets(&schematic(Path::new(&file)).unwrap());
    assert_eq!(sheets["C1"].units, ["/721e2e69-2870-4f3f-9d5a-3b28fa2c5f6b/6dcb05a7-9e4a-4970-ba31-6b35737319d7"]);
}
