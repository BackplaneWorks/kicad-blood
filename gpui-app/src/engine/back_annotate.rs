//! Update Schematic from PCB: the symbols take over what their footprints say. Worked out first, on
//! the saved sheets and the board as it is, then written to all sheets as one undoable step. The
//! nets are in `back_nets`.
use super::back_nets::{self, Pin};
use super::board_edits::fresh;
use super::update_pcb::{has, name as link, property, read_netlist, said, schematic, word};
use super::*;
use crate::editors::library::natural;
use crate::editors::schematic_hierarchy::HierarchyTree;
use crate::editors::sexpr::{Sexpr, atom, list, num, quote};
use std::collections::{BTreeMap, BTreeSet};

/// KiCad's choices, and what it starts with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BackOptions {
    /// Match by reference and mend the footprints' links. References stay as they are then.
    pub relink: bool,
    pub references: bool,
    pub footprints: bool,
    pub values: bool,
    pub nets: bool,
    pub attributes: bool,
    pub fields: bool,
    /// Exchange units of a part where that explains its nets, before any label is touched.
    pub units: bool,
    /// Exchange pins of a symbol where that explains its nets, before any label is touched. The
    /// symbol gets a drawing of its own, so this is for parts whose pins do the same.
    pub pins: bool,
}

impl Default for BackOptions {
    fn default() -> Self {
        Self { relink: false, references: true, footprints: true, values: true, nets: true, attributes: true, fields: true, units: true, pins: false }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum BackKind {
    Link,
    Reference,
    Unit,
    Pin,
    Footprint,
    Value,
    Attribute,
    Field,
    Net,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BackLine {
    pub kind: BackKind,
    pub reference: String,
    pub detail: String,
}

/// What the schematic would become.
#[derive(Default)]
pub struct SchematicUpdate {
    pub lines: Vec<BackLine>,
    pub warnings: Vec<String>,
    /// The new text of what changes on each sheet.
    pub sheets: Vec<(PathBuf, Vec<Sexpr>)>,
    /// Footprints that are linked to other symbols.
    pub board: Vec<Sexpr>,
}

/// The sheets while they are being changed.
pub(super) struct Sheets {
    pub(super) files: Vec<(PathBuf, Sexpr)>,
    touched: BTreeSet<(usize, usize)>,
    added: Vec<(usize, Sexpr)>,
    pub(super) out: SchematicUpdate,
}

impl Sheets {
    pub(super) fn item(&self, at: (usize, usize)) -> &Sexpr {
        &self.files[at.0].1.items()[at.1]
    }
    pub(super) fn change(&mut self, at: (usize, usize)) -> &mut Sexpr {
        self.touched.insert(at);
        &mut self.files[at.0].1.items_mut()[at.1]
    }
    pub(super) fn add(&mut self, file: usize, item: Sexpr) {
        self.added.push((file, item));
    }
    /// Once, also when each unit or copy says it.
    pub(super) fn tell(&mut self, kind: BackKind, reference: &str, detail: String) {
        let line = BackLine { kind, reference: reference.into(), detail };
        if !self.out.lines.contains(&line) {
            self.out.lines.push(line);
        }
    }
    pub(super) fn warn(&mut self, text: String) {
        if !self.out.warnings.contains(&text) {
            self.out.warnings.push(text);
        }
    }
    /// A single sheet that is being changed.
    pub(super) fn one(sheet: Sexpr) -> Self {
        Self { files: vec![(PathBuf::new(), sheet)], touched: Default::default(), added: vec![], out: Default::default() }
    }
    /// What changed on it.
    pub(super) fn changed(self) -> Vec<Sexpr> {
        self.done().sheets.pop().map(|s| s.1).unwrap_or_default()
    }
    fn done(mut self) -> SchematicUpdate {
        for (i, (file, sheet)) in self.files.iter().enumerate() {
            let items = self.touched.iter().filter(|t| t.0 == i).map(|t| sheet.items()[t.1].clone());
            let items: Vec<_> = items.chain(self.added.iter().filter(|a| a.0 == i).map(|a| a.1.clone())).collect();
            if !items.is_empty() {
                self.out.sheets.push((file.clone(), items));
            }
        }
        let key = |l: &BackLine| (l.kind, natural(&l.reference));
        self.out.lines.sort_by_cached_key(key);
        self.out
    }
}

/// A symbol in one copy of its sheet.
pub(super) struct Copy {
    pub(super) at: (usize, usize),
    pub(super) node: usize,
    /// The full path of the copy, as the symbol's instances have it.
    here: String,
    /// What a footprint calls it.
    link: String,
    pub(super) reference: String,
    pub(super) unit: u32,
    pub(super) power: bool,
    on_board: bool,
    pub(super) pins: Vec<Pin>,
}

/// A footprint that stands for symbols, all units of one part.
pub(super) struct Part<'a> {
    fp: &'a Sexpr,
    pub(super) reference: String,
    pub(super) copies: Vec<usize>,
    /// The nets on the pads of a number, by their short names.
    pub(super) pads: BTreeMap<String, BTreeSet<String>>,
    /// The same by their full names: `/A/D` and `/B/D` are two nets.
    full: BTreeMap<String, BTreeSet<String>>,
}

/// The net of each pin, by the part's reference and the pin's number.
pub(super) type Nets = BTreeMap<(String, String), String>;

/// A net's name without the sheets it is on.
pub(super) fn short(net: &str) -> &str {
    net.rsplit('/').next().unwrap_or(net)
}
/// A net that nobody has named: both editors make these up.
pub(super) fn made_up(net: &str) -> bool {
    net.starts_with("Net-(") || net.starts_with("unconnected-(")
}

fn some(names: &[String]) -> String {
    const SHOWN: usize = 8;
    let more = names.len().saturating_sub(SHOWN);
    let shown = names[..names.len() - more].join(", ");
    if more > 0 { format!("{shown} and {more} more") } else { shown }
}

/// A field of a symbol. A private one is between the symbol and its library.
fn fields(symbol: &Sexpr) -> impl Iterator<Item = (String, String)> + '_ {
    symbol.all("property").filter(|p| !matches!(p.items().get(1), Some(Sexpr::Atom(a)) if a == "private")).map(|p| (p.arg(0), p.arg(1)))
}
/// KiCad writes nothing as `~` here and as an empty text there.
fn same(a: &str, b: &str) -> bool {
    let bare = |s: &str| if s == "~" { String::new() } else { s.to_owned() };
    bare(a) == bare(b)
}
fn varies(text: &str) -> bool {
    text.contains("${")
}

/// A field that no one sees until they ask for it, where its symbol is.
fn field(symbol: &Sexpr, name: &str, value: &str) -> Sexpr {
    let [x, y] = symbol.xy("at").unwrap_or([0.; 2]);
    list(
        "property",
        [
            quote(name),
            quote(value),
            list("at", [num(x), num(y), num(0.)]),
            list("hide", [atom("yes")]),
            list("show_name", [atom("no")]),
            list("do_not_autoplace", [atom("no")]),
            list("effects", [list("font", [list("size", [num(1.27), num(1.27)])])]),
        ],
    )
}
fn say(symbol: &mut Sexpr, name: &str, value: &str) {
    if let Some(p) = symbol.items_mut().iter_mut().find(|p| p.key() == "property" && p.arg(0) == name) {
        p.items_mut()[2] = quote(value);
        return;
    }
    let new = field(symbol, name, value);
    let after = symbol.items().iter().rposition(|p| p.key() == "property").map_or(symbol.items().len(), |i| i + 1);
    symbol.items_mut().insert(after, new);
}

/// Every symbol in every copy of its sheet.
fn copies(files: &[(PathBuf, Sexpr)], tree: &HierarchyTree, project: &str) -> Vec<Copy> {
    let mut out = vec![];
    let libraries: Vec<_> = files.iter().map(|f| back_nets::library(&f.1)).collect();
    for (n, node) in tree.nodes.iter().enumerate().filter(|(_, n)| !n.missing && !n.looped) {
        let Some(file) = files.iter().position(|f| f.0 == node.file) else { continue };
        let here = tree.kicad_instance_path(node);
        for (i, symbol) in files[file].1.items().iter().enumerate().filter(|(_, s)| s.key() == "symbol") {
            let own = || symbol.get("unit").and_then(|u| u.arg(0).parse().ok());
            let (reference, unit) = super::instances::reference_unit(symbol, project, Some(&here)).unwrap_or_else(|| (said(symbol, "Reference"), None));
            let unit = unit.or_else(own).unwrap_or(1);
            let kept = Some(word(symbol, "lib_name")).filter(|n| !n.is_empty()).unwrap_or_else(|| word(symbol, "lib_id"));
            let drawn = libraries[file].get(&kept);
            out.push(Copy {
                at: (file, i),
                node: n,
                link: format!("{}/{}", node.board_path(), word(symbol, "uuid")),
                power: reference.starts_with('#') || drawn.is_some_and(|l| l.get("power").is_some()),
                on_board: word(symbol, "on_board") != "no",
                pins: drawn.map(|l| back_nets::pins(l, symbol, unit)).unwrap_or_default(),
                here: here.clone(),
                reference,
                unit,
            });
        }
    }
    out
}

/// Which symbols each footprint stands for.
fn matched<'a>(board: &'a Sexpr, copies: &[Copy], options: BackOptions, sheets: &mut Sheets) -> Vec<Part<'a>> {
    let mut by_name: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    let mut by_link: BTreeMap<&str, usize> = BTreeMap::new();
    for (i, c) in copies.iter().enumerate().filter(|(_, c)| !c.power) {
        by_name.entry(&c.reference).or_default().push(i);
        by_link.insert(&c.link, i);
    }
    let (mut out, mut loose, mut lost): (Vec<Part>, Vec<String>, Vec<String>) = Default::default();
    let mut taken: BTreeMap<usize, String> = BTreeMap::new();
    for fp in board.all("footprint").filter(|f| !has(f, "board_only")) {
        let reference = said(fp, "Reference");
        let path = word(fp, "path");
        if !options.relink && path.is_empty() {
            loose.push(reference);
            continue;
        }
        let found = if options.relink { by_name.get(reference.as_str()).map(|u| u[0]) } else { by_link.get(path.as_str()).copied() };
        let Some(one) = found else {
            lost.push(reference);
            continue;
        };
        // All units of a part; one without a number yet is by itself.
        let name = &copies[one].reference;
        let units = if name.ends_with(|c: char| c.is_ascii_digit()) { by_name[name.as_str()].clone() } else { vec![one] };
        if let Some(other) = units.iter().find_map(|u| taken.get(u)) {
            sheets.warn(format!("{other} and {reference} on the board stand for the same symbol, {name}. Only {other} counts"));
            continue;
        }
        taken.extend(units.iter().map(|u| (*u, reference.clone())));
        let (mut pads, mut full): (BTreeMap<String, BTreeSet<String>>, BTreeMap<String, BTreeSet<String>>) = Default::default();
        for pad in fp.all("pad") {
            let net = word(pad, "net");
            // Before KiCad 10 the net's number comes first.
            let net = pad.get("net").filter(|n| n.items().len() > 2).map_or(net, |n| n.arg(1));
            if !pad.arg(0).is_empty() && !net.is_empty() {
                pads.entry(pad.arg(0)).or_default().insert(short(&net).to_owned());
                full.entry(pad.arg(0)).or_default().insert(net);
            }
        }
        out.push(Part { fp, reference, copies: units, pads, full });
    }
    if !loose.is_empty() {
        sheets.warn(format!("Not linked to a symbol: {}", some(&loose)));
    }
    if !lost.is_empty() {
        sheets.warn(format!("Their symbols are not in the schematic: {}", some(&lost)));
    }
    let mut missing: Vec<String> = copies
        .iter()
        .enumerate()
        .filter(|(i, c)| !c.power && c.on_board && !taken.contains_key(i) && !said(sheets.item(c.at), "Footprint").is_empty())
        .map(|(_, c)| c.reference.clone())
        .collect();
    missing.sort_by_cached_key(|r| natural(r));
    missing.dedup();
    if !missing.is_empty() {
        sheets.warn(format!("Not on the board: {}. Delete their symbols by hand if they are to go", some(&missing)));
    }
    out
}

/// The references the board gives, as long as no two parts end up with one name.
fn references(sheets: &mut Sheets, copies: &[Copy], parts: &[Part], project: &str, suffixes: bool) {
    let mut wanted: BTreeMap<usize, &str> = BTreeMap::new();
    for (i, p) in parts.iter().enumerate() {
        let old = &copies[p.copies[0]].reference;
        let fixed = p.copies.iter().any(|&c| varies(&said(sheets.item(copies[c].at), "Reference")));
        if *old == p.reference || fixed {
            continue;
        }
        if p.reference.is_empty() {
            sheets.warn(format!("{old} has no reference on the board and keeps its own"));
        } else if suffixes {
            sheets.warn(format!("{old} stays: this project makes references from sheet suffixes, so {} cannot be given to it alone", p.reference));
        } else {
            wanted.insert(i, &p.reference);
        }
    }
    // One that is refused keeps its old name, which another may have wanted.
    loop {
        let mut names: BTreeMap<&str, BTreeSet<usize>> = BTreeMap::new();
        let mut of = vec![usize::MAX; copies.len()];
        for (i, p) in parts.iter().enumerate() {
            p.copies.iter().for_each(|&c| of[c] = i);
        }
        for (c, copy) in copies.iter().enumerate().filter(|(_, c)| !c.power) {
            let part = of[c];
            let name = wanted.get(&part).copied().unwrap_or(&copy.reference);
            names.entry(name).or_default().insert(if part == usize::MAX { usize::MAX } else { part });
        }
        let twice: Vec<usize> = wanted.iter().filter(|w| names[*w.1].len() > 1).map(|w| *w.0).collect();
        if twice.is_empty() {
            break;
        }
        for i in twice {
            let name = wanted.remove(&i).unwrap_or_default();
            sheets.warn(format!("{} stays: another part would be {name} too", copies[parts[i].copies[0]].reference));
        }
    }
    for (i, name) in wanted {
        for &c in &parts[i].copies {
            let copy = &copies[c];
            match super::instances::rename(sheets.change(copy.at), project, Some(&copy.here), name) {
                Ok(()) => sheets.tell(BackKind::Reference, &copy.reference, format!("becomes {name}")),
                Err(e) => sheets.warn(format!("{}: {e}", copy.reference)),
            }
        }
    }
}

/// What a symbol has once for all its copies: the footprints of all of them must agree on it.
struct Shared<'a> {
    at: (usize, usize),
    names: Vec<String>,
    footprints: Vec<&'a Sexpr>,
}

impl Shared<'_> {
    fn agreed(&self, sheets: &mut Sheets, what: &str, says: impl Fn(&Sexpr) -> Option<String>) -> Option<Option<String>> {
        let said: BTreeSet<Option<String>> = self.footprints.iter().map(|f| says(f)).collect();
        if said.len() == 1 {
            return said.into_iter().next();
        }
        let said: Vec<String> = said.into_iter().map(|s| s.unwrap_or_else(|| "none".into())).collect();
        sheets.warn(format!("{} share one symbol, but the board has different {what} for them: {}. It stays", some(&self.names), some(&said)));
        None
    }
    fn name(&self) -> String {
        some(&self.names)
    }

    fn footprint(&self, sheets: &mut Sheets) {
        let old = said(sheets.item(self.at), "Footprint");
        let Some(Some(new)) = self.agreed(sheets, "footprints", |f| Some(f.arg(0))) else { return };
        // A board may name the footprint without its library.
        let bare = !new.contains(':') && old.rsplit(':').next() == Some(new.as_str());
        if old != new && !bare && !new.is_empty() && !varies(&old) {
            say(sheets.change(self.at), "Footprint", &new);
            sheets.tell(BackKind::Footprint, &self.name(), format!("{} → {new}", if old.is_empty() { "none" } else { &old }));
        }
    }
    fn value(&self, sheets: &mut Sheets) {
        let old = said(sheets.item(self.at), "Value");
        let Some(Some(new)) = self.agreed(sheets, "values", |f| Some(said(f, "Value"))) else { return };
        if !same(&old, &new) && !varies(&old) {
            say(sheets.change(self.at), "Value", &new);
            sheets.tell(BackKind::Value, &self.name(), format!("{old} → {new}"));
        }
    }
    fn attributes(&self, sheets: &mut Sheets) {
        // The symbol's word for it, what it is when the symbol does not say, the footprint's, ours.
        for (key, usual, flag, what) in [
            ("dnp", false, "dnp", "do not populate"),
            ("in_bom", true, "exclude_from_bom", "exclude from bill of materials"),
            ("exclude_from_sim", false, "exclude_from_sim", "exclude from simulation"),
            ("in_pos_files", true, "exclude_from_pos_files", "exclude from position files"),
        ] {
            let says = sheets.item(self.at).get(key).map(|v| v.arg(0) == "yes");
            // Sheets from before KiCad 10 know nothing of position files.
            if key == "in_pos_files" && says.is_none() {
                continue;
            }
            let old = says.unwrap_or(usual) != usual;
            let on = |b: bool| if b { "on" } else { "off" };
            let Some(Some(new)) = self.agreed(sheets, &format!("“{what}”"), |f| Some(on(has(f, flag)).into())) else { continue };
            if new != on(old) {
                let yes = (new == "on") != usual;
                sheets.change(self.at).set(list(key, [atom(if yes { "yes" } else { "no" })]));
                sheets.tell(BackKind::Attribute, &self.name(), format!("{what} {new}"));
            }
        }
    }
    /// Gives the names of the fields that go.
    fn fields(&self, sheets: &mut Sheets) -> Vec<String> {
        // `KiLib_Generator` is how KiCad's libraries made the footprint, and nothing of the part.
        let ours = |n: &str| matches!(n, "Reference" | "Value" | "Footprint" | "Sheetname" | "Sheetfile" | "") || n.starts_with("ki_") || n.starts_with("KiLib_");
        let always = |n: &str| matches!(n, "Datasheet" | "Description");
        let old: BTreeMap<String, String> = fields(sheets.item(self.at)).filter(|f| !ours(&f.0)).collect();
        let secret: BTreeSet<String> = sheets
            .item(self.at)
            .all("property")
            .filter(|p| p.arg(0) == "private")
            .map(|p| p.arg(1))
            .collect();
        let mut names: BTreeSet<String> = old.keys().cloned().collect();
        for f in &self.footprints {
            names.extend(f.all("property").map(|p| p.arg(0)).filter(|n| !ours(n) && !secret.contains(n)));
        }
        let mut gone = vec![];
        for n in names {
            let before = old.get(&n);
            if before.is_some_and(|b| varies(b)) {
                continue;
            }
            let Some(after) = self.agreed(sheets, &format!("{n} fields"), |f| property(f, &n).map(|p| p.arg(1))) else { continue };
            match (before, after) {
                (Some(b), Some(a)) if same(b, &a) => {}
                (None, Some(a)) if always(&n) && same(&a, "") => {}
                (Some(b), Some(a)) => {
                    say(sheets.change(self.at), &n, &a);
                    sheets.tell(BackKind::Field, &self.name(), format!("{n} {} → {}", or_empty(b), or_empty(&a)));
                }
                (None, Some(a)) => {
                    say(sheets.change(self.at), &n, &a);
                    sheets.tell(BackKind::Field, &self.name(), format!("new field {n} {}", or_empty(&a)));
                }
                (Some(_), None) if !always(&n) => {
                    sheets.change(self.at).items_mut().retain(|p| p.key() != "property" || p.arg(0) != n);
                    sheets.tell(BackKind::Field, &self.name(), format!("without the field {n}"));
                    gone.push(n);
                }
                _ => {}
            }
        }
        gone
    }
}
fn or_empty(s: &str) -> &str {
    if s.is_empty() { "(empty)" } else { s }
}

/// Units that stand where the board has another's nets change places. Gives the symbols that did.
fn units(sheets: &mut Sheets, copies: &[Copy], parts: &[Part], nodes: &Nets, project: &str) -> BTreeSet<usize> {
    // What no wire is on has a name of its own on each unit.
    let bare = |n: &str| if n.starts_with("unconnected-(") { String::new() } else { n.to_owned() };
    let mut wanted: BTreeMap<usize, u32> = BTreeMap::new();
    for p in parts.iter().filter(|p| p.copies.len() > 1) {
        let seen: Vec<(Vec<String>, Vec<String>)> = p
            .copies
            .iter()
            .map(|&c| {
                let numbers = || copies[c].pins.iter().filter(|p| !p.common).flat_map(|p| &p.numbers);
                let there = numbers().map(|n| p.full.get(n).and_then(|s| s.first()).map(|s| bare(s)).unwrap_or_default());
                let drawn = numbers().map(|n| nodes.get(&(copies[c].reference.clone(), n.clone())).map(|n| bare(n)).unwrap_or_default());
                (there.collect(), drawn.collect())
            })
            .collect();
        if seen.iter().all(|(there, drawn)| there == drawn) {
            continue;
        }
        // Those that are right stay; the others look for each other.
        let mut to: Vec<Option<usize>> = seen.iter().enumerate().map(|(i, s)| (s.0 == s.1).then_some(i)).collect();
        for i in 0..seen.len() {
            if to[i].is_none() {
                to[i] = (0..seen.len()).find(|j| !to.contains(&Some(*j)) && seen[*j].1 == seen[i].0);
            }
        }
        if to.contains(&None) || p.copies.iter().any(|&c| copies[c].fixed_units(sheets)) {
            continue;
        }
        for (i, j) in to.into_iter().enumerate() {
            let (unit, place) = (copies[p.copies[i]].unit, p.copies[j.unwrap_or(i)]);
            if copies[place].unit != unit {
                wanted.insert(place, unit);
            }
        }
    }
    // A sheet that is used more than once shows the same unit in every copy.
    let mut kept: BTreeSet<&str> = BTreeSet::new();
    for (&c, unit) in &wanted {
        let others = copies.iter().enumerate().filter(|(_, o)| o.at == copies[c].at);
        if others.into_iter().any(|(o, copy)| wanted.get(&o).unwrap_or(&copy.unit) != unit) {
            kept.insert(&copies[c].reference);
        }
    }
    for r in &kept {
        sheets.warn(format!("The units of {r} stay: its sheet is used more than once, and the other copies have them as they are"));
    }
    wanted.retain(|c, _| !kept.contains(copies[*c].reference.as_str()));
    for (&c, unit) in &wanted {
        let copy = &copies[c];
        let symbol = sheets.change(copy.at);
        let number = || list("unit", [atom(&unit.to_string())]);
        symbol.set(number());
        for owner in symbol.items_mut().iter_mut().filter(|n| n.key() == "instances").flat_map(|i| i.items_mut()).filter(|p| p.key() == "project" && p.arg(0) == project) {
            for path in owner.items_mut().iter_mut().filter(|p| p.key() == "path" && p.arg(0).trim_end_matches('/') == copy.here.trim_end_matches('/')) {
                path.set(number());
            }
        }
        sheets.tell(BackKind::Unit, &copy.reference, format!("unit {} becomes unit {}", letter(copy.unit), letter(*unit)));
    }
    wanted.into_keys().collect()
}

/// Two pins of a symbol that have each other's nets on the board change places in its drawing. Gives
/// the symbols with the numbers of those pins.
fn pins(sheets: &mut Sheets, copies: &[Copy], parts: &[Part], nodes: &Nets, units: &BTreeSet<usize>) -> BTreeSet<(usize, String)> {
    let mut done = BTreeSet::new();
    for p in parts {
        for &c in p.copies.iter().filter(|c| !units.contains(c)) {
            let copy = &copies[c];
            // Pins on one another, or with several numbers, would take others along.
            let alone = |pin: &&Pin| pin.numbers.len() == 1 && !pin.power() && copy.pins.iter().filter(|o| (o.at[0] - pin.at[0]).hypot(o.at[1] - pin.at[1]) < 1e-6).count() == 1;
            let wrong: Vec<(&str, &str, &str)> = copy.pins.iter().filter(alone).filter_map(|pin| {
                let number = &pin.numbers[0];
                let new = p.full.get(number).filter(|n| n.len() == 1)?.first()?;
                let old = nodes.get(&(copy.reference.clone(), number.clone()))?.as_str();
                (!new.is_empty() && !old.is_empty() && new != old).then_some((number.as_str(), old, new.as_str()))
            }).collect();
            let mut pairs: Vec<[&str; 2]> = vec![];
            for (i, a) in wrong.iter().enumerate() {
                let free = |n: &str| pairs.iter().flatten().all(|m| *m != n);
                if let Some(b) = wrong[i + 1..].iter().find(|b| b.1 == a.2 && b.2 == a.1 && free(b.0) && free(a.0)) {
                    pairs.push([a.0, b.0]);
                }
            }
            if pairs.is_empty() {
                continue;
            }
            if copies.iter().filter(|o| o.at == copy.at).count() > 1 {
                sheets.warn(format!("The pins of {} stay: its sheet is used more than once", copy.reference));
                continue;
            }
            if exchange_pins(sheets, copy.at, copy.unit, &pairs).is_none() {
                sheets.warn(format!("The pins of {} stay: its drawing is not on the sheet as expected", copy.reference));
                continue;
            }
            for [a, b] in pairs {
                sheets.tell(BackKind::Pin, &copy.reference, format!("pins {a} and {b} change places"));
                done.extend([a, b].map(|n| (c, n.to_owned())));
            }
        }
    }
    done
}
/// Give the symbol a drawing with these pins in each other's place.
pub(super) fn exchange_pins(sheets: &mut Sheets, at: (usize, usize), unit: u32, pairs: &[[&str; 2]]) -> Option<()> {
    let def = with_pins_exchanged(sheets, at, unit, pairs)?;
    let symbol = sheets.change(at);
    let own = word(symbol, "lib_id") == def;
    symbol.items_mut().retain(|n| n.key() != "lib_name");
    if !own {
        symbol.items_mut().insert(1, list("lib_name", [quote(&def)]));
    }
    Some(())
}
/// The name of a definition like that of this symbol, but with these pins in each other's place.
fn with_pins_exchanged(sheets: &mut Sheets, at: (usize, usize), unit: u32, pairs: &[[&str; 2]]) -> Option<String> {
    let (file, symbol) = (at.0, sheets.item(at));
    let id = word(symbol, "lib_id");
    let kept = Some(word(symbol, "lib_name")).filter(|n| !n.is_empty()).unwrap_or_else(|| id.clone());
    let style = ["body_style", "convert"].iter().find_map(|k| word(symbol, k).parse().ok()).unwrap_or(1);
    let have = back_nets::library(&sheets.files[file].1);
    let mut def = (*have.get(&kept)?).clone();
    for [a, b] in pairs {
        let find = |number: &str| {
            let mut all = def.items().iter().enumerate().filter(|(_, body)| body.key() == "symbol").flat_map(|(i, body)| {
                let name = body.arg(0);
                let mut last = name.rsplit('_').map(|n| n.parse::<u32>().unwrap_or(0));
                let (its_style, its_unit) = (last.next().unwrap_or(0), last.next().unwrap_or(0));
                let drawn = (its_unit == 0 || its_unit == unit) && (its_style == 0 || its_style == style);
                body.items().iter().enumerate().filter(move |(_, n)| drawn && n.key() == "pin" && word(n, "number") == number).map(move |(j, _)| (i, j))
            });
            let one = all.next()?;
            all.next().is_none().then_some(one)
        };
        let (at, other) = (find(a)?, find(b)?);
        for key in ["at", "length"] {
            let [one, two] = [at, other].map(|(i, j)| def.items()[i].items()[j].get(key).cloned());
            for ((i, j), value) in [(at, two), (other, one)] {
                if let Some(v) = value {
                    def.items_mut()[i].items_mut()[j].set(v);
                }
            }
        }
    }
    // One with the same drawing may be there already.
    let base = id.rsplit(':').next().unwrap_or(&id).to_owned();
    let new = |name: &str| sheets.added.iter().filter(|a| a.0 == file).map(|a| &a.1).find(|d| d.get("lib_id").is_none() && d.key() == "symbol" && d.arg(0) == name);
    let same = |d: &Sexpr| super::change_symbol::drawing(d) == super::change_symbol::drawing(&def);
    // Exchanged back it is as in the library.
    if have.get(&id).is_some_and(|d| same(d)) {
        return Some(id);
    }
    for name in (1..).map(|n| format!("{base}_{n}")) {
        match have.get(&name).copied().or_else(|| new(&name)) {
            Some(d) if same(d) => return Some(name),
            Some(_) => {}
            None => {
                let def = super::clipboard::renamed(&def, &name);
                sheets.add(file, def);
                return Some(name);
            }
        }
    }
    None
}
pub(crate) fn letter(unit: u32) -> String {
    char::from_u32(64 + unit).filter(char::is_ascii_uppercase).map_or(unit.to_string(), |c| c.to_string())
}

impl Copy {
    /// Its library says that its units are not alike.
    fn fixed_units(&self, sheets: &Sheets) -> bool {
        let symbol = sheets.item(self.at);
        let kept = Some(word(symbol, "lib_name")).filter(|n| !n.is_empty()).unwrap_or_else(|| word(symbol, "lib_id"));
        back_nets::library(&sheets.files[self.at.0].1).get(&kept).is_some_and(|l| property(l, "ki_locked").is_some())
    }
}

/// The footprints take the links of the symbols that have their references.
fn links(sheets: &mut Sheets, copies: &[Copy], parts: &[Part], tree: &HierarchyTree, project: &Project) {
    let folder = tree.root_file.parent().unwrap_or(Path::new(""));
    for p in parts {
        let own = word(p.fp, "path");
        let first = p.copies.iter().min_by_key(|&&c| copies[c].unit).copied().unwrap_or(p.copies[0]);
        // A link to another unit of the same symbol is as good.
        if p.copies.iter().any(|&c| copies[c].link == own) {
            continue;
        }
        let node = &tree.nodes[copies[first].node];
        let file = node.file.strip_prefix(folder).unwrap_or(&node.file).to_string_lossy().into_owned();
        let mut fp = p.fp.clone();
        link(&mut fp, "path", &copies[first].link);
        let path = text_vars::expand(&tree.name_path(&node.instance_path), &|key| project.variables.get(key).cloned());
        link(&mut fp, "sheetname", &path);
        link(&mut fp, "sheetfile", &file);
        sheets.out.board.push(fp);
        sheets.tell(BackKind::Link, &p.reference, format!("the footprint is linked to the symbol on {path}"));
    }
}

/// The parts of a project's settings that count here.
struct Project {
    variables: BTreeMap<String, String>,
    suffixes: bool,
    /// The height of new labels, in mm.
    text: f64,
}
fn settings(root: &Path) -> Project {
    let read = fs::read_to_string(root.with_extension("kicad_pro")).ok();
    let all: serde_json::Value = read.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let schematic = &all["schematic"];
    Project {
        variables: text_vars::of_project(&all).into_iter().collect(),
        suffixes: schematic["annotation"]["reused_sheet_suffixes"].as_bool().unwrap_or(false),
        text: schematic["drawing"]["default_text_size"].as_f64().filter(|v| *v > 0.).unwrap_or(50.) * 0.0254,
    }
}

/// What the saved schematic of `tree` would take over from `board`, the text of a board.
pub fn plan_back_annotation(tree: &HierarchyTree, board: &str, options: BackOptions) -> R<SchematicUpdate> {
    let board = sexpr::parse(board).map_err(|e| e.to_string())?;
    let folder = tree.root_file.parent().unwrap_or(Path::new(""));
    let (_, nodes) = read_netlist(&schematic(&tree.root_file)?.0, folder)?;
    let mut files = vec![];
    for file in tree.unique_files() {
        let text = fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        files.push((file, sexpr::parse(&text).map_err(|e| e.to_string())?));
    }
    let nodes = nodes.into_iter().map(|(pin, n)| (pin, n.net)).collect();
    Ok(plan(files, tree, &board, &nodes, &settings(&tree.root_file), options))
}

fn plan(files: Vec<(PathBuf, Sexpr)>, tree: &HierarchyTree, board: &Sexpr, nodes: &Nets, project: &Project, options: BackOptions) -> SchematicUpdate {
    let name = tree.root_file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let copies = copies(&files, tree, &name);
    let mut sheets = Sheets { files, touched: BTreeSet::new(), added: vec![], out: SchematicUpdate::default() };
    let parts = matched(board, &copies, options, &mut sheets);
    if options.relink {
        links(&mut sheets, &copies, &parts, tree, project);
    }
    let swapped = if options.units { units(&mut sheets, &copies, &parts, nodes, &name) } else { BTreeSet::new() };
    if options.nets {
        let pins = if options.pins { pins(&mut sheets, &copies, &parts, nodes, &swapped) } else { BTreeSet::new() };
        back_nets::change(&mut sheets, tree, &copies, &parts, nodes, &swapped, &pins, project.text);
    }
    if options.references && !options.relink {
        references(&mut sheets, &copies, &parts, &name, project.suffixes);
    }
    let mut shared: BTreeMap<(usize, usize), Shared> = BTreeMap::new();
    for p in &parts {
        for &c in &p.copies {
            let at = copies[c].at;
            let s = shared.entry(at).or_insert_with(|| Shared { at, names: vec![], footprints: vec![] });
            if !s.names.contains(&copies[c].reference) {
                s.names.push(copies[c].reference.clone());
            }
            s.footprints.push(p.fp);
        }
    }
    let mut gone: BTreeMap<String, usize> = BTreeMap::new();
    for s in shared.values_mut() {
        s.names.sort_by_cached_key(|r| natural(r));
        if options.footprints {
            s.footprint(&mut sheets);
        }
        if options.values {
            s.value(&mut sheets);
        }
        if options.attributes {
            s.attributes(&mut sheets);
        }
        if options.fields {
            s.fields(&mut sheets).into_iter().for_each(|n| *gone.entry(n).or_default() += 1);
        }
    }
    if !gone.is_empty() {
        let names: Vec<String> = gone.into_iter().map(|(n, count)| format!("{n} ({count})")).collect();
        sheets.warn(format!("The board lacks these fields, so the symbols lose them: {}. If it is only behind, update the PCB first", some(&names)));
    }
    sheets.done()
}

/// A local label that names the net of a pin.
pub(super) fn label(text: &str, at: XY, away: XY, size: f64) -> Sexpr {
    // To the right, up, to the left, down, as KiCad turns its labels.
    let (angle, side) = if away[0].abs() >= away[1].abs() {
        if away[0] >= 0. { (0., "left") } else { (180., "right") }
    } else if away[1] < 0. {
        (90., "left")
    } else {
        (270., "right")
    };
    list(
        "label",
        [
            quote(text),
            list("at", [num(at[0]), num(at[1]), num(angle)]),
            list("effects", [list("font", [list("size", [num(size), num(size)])]), list("justify", [atom(side), atom("bottom")])]),
            fresh(),
        ],
    )
}

#[cfg(test)]
#[path = "back_annotate_tests.rs"]
mod tests;
