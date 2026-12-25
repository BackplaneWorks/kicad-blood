//! The nets of Update Schematic from PCB. KiCad renames the strongest label on each pin's wire by
//! itself, which can cut a net in two; here a net that got one new name on the board gets it on
//! all of its labels, and one that was split is only changed where a wire's pins agree.
use super::back_annotate::{BackKind, Copy, Nets, Part, Sheets, label, made_up, short};
use super::update_pcb::word;
use super::*;
use crate::editors::schematic_hierarchy::HierarchyTree;
use crate::editors::schematic_review::transform_pin;
use crate::editors::sexpr::{Sexpr, quote};
use std::collections::{BTreeMap, BTreeSet};

/// A place in whole nanometres, so that ends which meet are equal.
type At = (i64, i64);

fn nm([x, y]: XY) -> At {
    ((x * 1e6).round() as i64, (y * 1e6).round() as i64)
}
fn on(p: At, [a, b]: [At; 2]) -> bool {
    let [d, e] = [(b.0 - a.0, b.1 - a.1), (p.0 - a.0, p.1 - a.1)].map(|v| (v.0 as i128, v.1 as i128));
    d.0 * e.1 == d.1 * e.0 && (0..=d.0 * d.0 + d.1 * d.1).contains(&(d.0 * e.0 + d.1 * e.1))
}

/// A pin where a symbol has it on its sheet.
pub(super) struct Pin {
    /// Several when pins are drawn on one another: `[1,3-5]`.
    pub(super) numbers: Vec<String>,
    /// The number as its symbol has it, and its name.
    pub(super) number: String,
    pub(super) name: String,
    /// What it is electrically, `input`, `passive`, ..., by the function chosen for it.
    pub(super) kind: String,
    /// Its name by that function, empty when it has none.
    pub(super) shown: String,
    pub(super) length: f64,
    pub(super) hidden: bool,
    pub(super) at: XY,
    /// Which way a wire leaves it.
    pub(super) away: XY,
    /// Part of every unit.
    pub(super) common: bool,
    /// The net it names by itself, and whether on all sheets.
    names: Option<(String, bool)>,
}
impl Pin {
    pub(super) fn power(&self) -> bool {
        self.names.is_some()
    }
}

/// The symbols that a sheet carries with it.
pub(super) fn library(sheet: &Sexpr) -> BTreeMap<String, &Sexpr> {
    sheet.get("lib_symbols").into_iter().flat_map(|l| l.all("symbol")).map(|s| (s.arg(0), s)).collect()
}

/// `[1,3-5]` is 1, 3, 4 and 5.
pub(crate) fn stacked(number: &str) -> Vec<String> {
    let Some(inner) = number.strip_prefix('[').and_then(|n| n.strip_suffix(']')) else { return vec![number.into()] };
    let mut out = vec![];
    for part in inner.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let head = part.split('-').next().unwrap_or_default();
        let prefix = head.trim_end_matches(|c: char| c.is_ascii_digit());
        let range = part.split_once('-').and_then(|(a, b)| {
            let to = b.strip_prefix(prefix).unwrap_or(b);
            Some((a[prefix.len()..].parse::<u32>().ok()?, to.parse::<u32>().ok()?))
        });
        match range.filter(|(a, b)| a <= b && b - a < 10_000) {
            Some((a, b)) => out.extend((a..=b).map(|n| format!("{prefix}{n}"))),
            None => out.push(part.into()),
        }
    }
    out
}

pub(super) fn pins(library: &Sexpr, symbol: &Sexpr, unit: u32) -> Vec<Pin> {
    let Some(at) = symbol.xy("at") else { return vec![] };
    let angle = symbol.get("at").and_then(|a| a.num(2)).unwrap_or(0.);
    let mirror = word(symbol, "mirror");
    let [mx, my] = ["x", "y"].map(|m| mirror == m);
    let style: u32 = ["body_style", "convert"].iter().find_map(|k| word(symbol, k).parse().ok()).unwrap_or(1);
    let power = library.get("power");
    let mut out = vec![];
    for body in library.all("symbol") {
        let name = body.arg(0);
        let mut last = name.rsplit('_').map(|n| n.parse::<u32>().unwrap_or(0));
        let (its_style, its_unit) = (last.next().unwrap_or(0), last.next().unwrap_or(0));
        if (its_unit != 0 && its_unit != unit) || (its_style != 0 && its_style != style) {
            continue;
        }
        for pin in body.all("pin") {
            let Some(p) = pin.xy("at") else { continue };
            let turn = pin.get("at").and_then(|a| a.num(2)).unwrap_or(0.).to_radians();
            // From its end the pin runs to the body; the wire goes the other way.
            let away = transform_pin([0.; 2], angle, mx, my, [-turn.cos(), -turn.sin()]);
            let names = (pin.arg(0) == "power_in" && (power.is_some() || pin.flag("hide"))).then(|| match power {
                Some(p) => (super::update_pcb::said(symbol, "Value"), p.arg(0) != "local"),
                None => (word(pin, "name"), true),
            });
            let number = word(pin, "number");
            let chosen = symbol.all("pin").find(|p| p.arg(0) == number).map(|p| word(p, "alternate")).filter(|a| !a.is_empty());
            let other = chosen.and_then(|c| pin.all("alternate").find(|a| a.arg(0) == c));
            let shown = other.map_or_else(|| word(pin, "name"), |a| a.arg(0));
            out.push(Pin { numbers: stacked(&word(pin, "number")), number: word(pin, "number"), name: word(pin, "name"), kind: other.map_or(pin.arg(0), |a| a.arg(1)), shown: if shown == "~" { String::new() } else { shown }, length: word(pin, "length").parse().unwrap_or(0.), hidden: pin.flag("hide"), at: transform_pin(at, angle, mx, my, p), away, common: its_unit == 0, names });
        }
    }
    out
}

/// Groups that grow together.
#[derive(Clone, Default)]
struct Joined(Vec<usize>);
impl Joined {
    fn new_one(&mut self) -> usize {
        self.0.push(self.0.len());
        self.0.len() - 1
    }
    fn of(&mut self, mut i: usize) -> usize {
        while self.0[i] != i {
            self.0[i] = self.0[self.0[i]];
            i = self.0[i];
        }
        i
    }
    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.of(a), self.of(b));
        self.0[a.max(b)] = a.min(b);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Local,
    Global,
    /// A hierarchical label, or the pin of a sheet that leads to it.
    Way,
    Power,
}

/// What can be written: a label, the pin of a sheet block, or a label to be added at a pin.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    Label((usize, usize)),
    SheetPin((usize, usize), usize),
    New((usize, usize), String),
}

struct Name {
    text: String,
    kind: Kind,
    /// Nothing can be written over a power symbol here.
    place: Option<Place>,
}

/// One wire with all that touches it, in one copy of a sheet.
#[derive(Default)]
struct Wire {
    names: Vec<Name>,
    bus: bool,
    /// The symbol copy, its pin and the pin's number.
    pins: Vec<(usize, usize, String)>,
}

struct Drawing {
    /// By the number of their group.
    wires: BTreeMap<usize, Wire>,
    /// The groups that are one net, by the lowest of them.
    nets: BTreeMap<usize, Vec<usize>>,
}

fn read(sheets: &Sheets, tree: &HierarchyTree, copies: &[Copy], nodes: &Nets) -> Drawing {
    let mut wires = Joined::default();
    let mut found: Vec<(usize, Wire)> = vec![];
    // What has a name in common is one net, on this sheet or on all.
    let mut by_name: BTreeMap<(Option<usize>, String), usize> = BTreeMap::new();
    let mut same: Vec<(usize, usize)> = vec![];
    // The pins of sheet blocks and the labels inside, by the copy of the sheet inside.
    let mut ways: BTreeMap<(usize, String), usize> = BTreeMap::new();
    for (n, node) in tree.nodes.iter().enumerate().filter(|(_, n)| !n.missing && !n.looped) {
        let Some(file) = sheets.files.iter().position(|f| f.0 == node.file) else { continue };
        let sheet = &sheets.files[file].1;
        let mut points: BTreeMap<At, usize> = BTreeMap::new();
        let mut lines: Vec<([At; 2], usize)> = vec![];
        for w in sheet.all("wire") {
            let ends: Vec<At> = w.get("pts").into_iter().flat_map(|p| p.all("xy")).filter_map(|p| Some(nm([p.num(0)?, p.num(1)?]))).collect();
            for pair in ends.windows(2) {
                let [a, b] = [pair[0], pair[1]].map(|p| *points.entry(p).or_insert_with(|| wires.new_one()));
                wires.join(a, b);
                lines.push(([pair[0], pair[1]], a));
            }
        }
        // Labels, junctions and bus entries hold on to the middle of a wire, pins only to its end.
        let mut place = |p: XY, middle: bool| {
            let p = nm(p);
            let i = *points.entry(p).or_insert_with(|| wires.new_one());
            if middle {
                lines.iter().filter(|l| on(p, l.0)).for_each(|l| wires.join(i, l.1));
            }
            i
        };
        let mut join = |key: (Option<usize>, String), i: usize| match by_name.get(&key) {
            Some(&other) => same.push((other, i)),
            None => {
                by_name.insert(key, i);
            }
        };
        let mut way = |key: (usize, String), i: usize| match ways.get(&key) {
            Some(&other) => vec![(other, i)],
            None => {
                ways.insert(key, i);
                vec![]
            }
        };
        let mut through = vec![];
        for (k, item) in sheet.items().iter().enumerate() {
            let Some(at) = item.xy("at") else { continue };
            let text = item.arg(0);
            let kind = match item.key() {
                "junction" => {
                    place(at, true);
                    continue;
                }
                "bus_entry" => {
                    let size = item.xy("size").unwrap_or([0.; 2]);
                    for end in [at, [at[0] + size[0], at[1] + size[1]]] {
                        found.push((place(end, true), Wire { bus: true, ..Default::default() }));
                    }
                    continue;
                }
                "sheet" => {
                    let inside = format!("{}/{}", node.instance_path.trim_end_matches('/'), word(item, "uuid"));
                    let child = tree.nodes.iter().position(|c| c.instance_path == inside);
                    for (j, pin) in item.items().iter().enumerate().filter(|(_, p)| p.key() == "pin") {
                        let Some(at) = pin.xy("at") else { continue };
                        let i = place(at, true);
                        if let Some(child) = child {
                            through.extend(way((child, pin.arg(0)), i));
                        }
                        let name = Name { text: pin.arg(0), kind: Kind::Way, place: Some(Place::SheetPin((file, k), j)) };
                        found.push((i, Wire { names: vec![name], ..Default::default() }));
                    }
                    continue;
                }
                "label" => Kind::Local,
                "global_label" => Kind::Global,
                "hierarchical_label" => Kind::Way,
                _ => continue,
            };
            let i = place(at, true);
            join((if kind == Kind::Global { None } else { Some(n) }, text.clone()), i);
            if kind == Kind::Way {
                through.extend(way((n, text.clone()), i));
            }
            found.push((i, Wire { names: vec![Name { text, kind, place: Some(Place::Label((file, k))) }], ..Default::default() }));
        }
        for (c, copy) in copies.iter().enumerate().filter(|(_, c)| c.node == n) {
            for (j, pin) in copy.pins.iter().enumerate() {
                let i = place(pin.at, false);
                let mut wire = Wire::default();
                if let Some((text, everywhere)) = pin.names.clone().filter(|n| !n.0.is_empty()) {
                    join((if everywhere { None } else { Some(n) }, text.clone()), i);
                    wire.names.push(Name { text, kind: Kind::Power, place: None });
                }
                if !copy.power {
                    wire.pins = pin.numbers.iter().map(|n| (c, j, n.clone())).collect();
                }
                found.push((i, wire));
            }
        }
        same.extend(through);
    }
    let mut out = Drawing { wires: BTreeMap::new(), nets: BTreeMap::new() };
    for (i, w) in found {
        let wire = out.wires.entry(wires.of(i)).or_default();
        wire.names.extend(w.names);
        wire.pins.extend(w.pins);
        wire.bus |= w.bus;
    }
    let mut nets = wires.clone();
    for (a, b) in same {
        nets.join(a, b);
    }
    // The netlist knows of buses and whatever else joins them.
    let mut listed: BTreeMap<&str, usize> = BTreeMap::new();
    for (&i, wire) in &out.wires {
        for (c, _, number) in &wire.pins {
            if let Some(node) = nodes.get(&(copies[*c].reference.clone(), number.clone())) {
                let first = *listed.entry(node).or_insert(i);
                nets.join(first, i);
            }
        }
    }
    for &i in out.wires.keys() {
        out.nets.entry(nets.of(i)).or_default().push(i);
    }
    out
}

/// A net, or a wire of one, that gets another name.
struct Rename {
    old: String,
    new: String,
    places: Vec<Place>,
    /// Where a label is added, and which way it faces.
    fresh: Option<(XY, XY, String)>,
}

impl Wire {
    /// Its first pin: where a label goes, the same in every copy of the sheet.
    fn first(&self, copies: &[Copy]) -> Option<(Place, XY, XY, String)> {
        let (c, j, n) = self.pins.iter().min_by_key(|(c, _, n)| (copies[*c].at, crate::editors::library::natural(n)))?;
        let pin = &copies[*c].pins[*j];
        Some((Place::New(copies[*c].at, n.clone()), pin.at, pin.away, format!("{} pin {n}", copies[*c].reference)))
    }
    fn first_new(&self, copies: &[Copy]) -> Option<Place> {
        self.first(copies).map(|f| f.0)
    }
}

/// How these wires of one net come to be called `new`, or why they do not.
fn rename(wires: &[&Wire], whole: bool, old: &str, new: &str, copies: &[Copy]) -> Result<Rename, String> {
    let names = || wires.iter().flat_map(|w| &w.names);
    if wires.iter().any(|w| w.bus) {
        return Err("it is part of a bus. Change the bus by hand".into());
    }
    if names().any(|n| n.kind == Kind::Power && (n.text == old || !whole)) {
        return Err("a power symbol names it. Change the symbol by hand".into());
    }
    if !whole && names().any(|n| n.kind == Kind::Way) {
        return Err("only a part of it changes, and that part runs through sheets. Change it by hand".into());
    }
    let mut out = Rename { old: old.into(), new: new.into(), places: vec![], fresh: None };
    for n in names().filter(|n| n.text == old) {
        out.places.extend(n.place.clone());
    }
    if !out.places.is_empty() {
        return Ok(out);
    }
    if names().any(|n| n.text.contains("${")) {
        return Err("a text variable names it".into());
    }
    if names().next().is_some() && !made_up(old) {
        return Err("no label of that name was found on it".into());
    }
    let (place, at, away, pin) = wires.iter().filter_map(|w| w.first(copies)).next().ok_or("it has no pin for a label")?;
    out.places.push(place);
    out.fresh = Some((at, away, pin));
    Ok(out)
}

pub(super) fn change(
    sheets: &mut Sheets, tree: &HierarchyTree, copies: &[Copy], parts: &[Part], nodes: &Nets,
    swapped: &BTreeSet<usize>, pins: &BTreeSet<(usize, String)>, size: f64,
) {
    let drawing = read(sheets, tree, copies, nodes);
    // What the board calls the net of each pin.
    let mut wanted: BTreeMap<(usize, &str), &str> = BTreeMap::new();
    let (mut behind, mut without) = (BTreeSet::new(), vec![]);
    for p in parts {
        let known: BTreeSet<&str> = p.copies.iter().flat_map(|&c| &copies[c].pins).flat_map(|p| &p.numbers).map(String::as_str).collect();
        for (number, nets) in &p.pads {
            let Some(c) = p.copies.iter().find(|&&c| copies[c].pins.iter().any(|p| p.numbers.contains(number))) else {
                // Its unit may not have been placed.
                if !known.contains(number.as_str()) && !nets.iter().all(|n| made_up(n)) {
                    without.push(format!("{} pad {number}", p.reference));
                }
                continue;
            };
            let Some(old) = nodes.get(&(copies[*c].reference.clone(), number.clone())).map(|n| short(n)) else { continue };
            if nets.len() > 1 {
                let nets: Vec<&str> = nets.iter().map(String::as_str).collect();
                sheets.warn(format!("The pads {number} of {} are on several nets of the board: {}", p.reference, nets.join(", ")));
                continue;
            }
            let new = nets.first().map(String::as_str).unwrap_or(old);
            if new != old && made_up(new) {
                behind.insert(new);
                continue;
            }
            for &c in &p.copies {
                wanted.insert((c, number), if swapped.contains(&c) || pins.contains(&(c, number.clone())) { old } else { new });
            }
        }
    }
    if !without.is_empty() {
        sheets.warn(format!("No pin in the schematic for {}", without.join(", ")));
    }
    if !behind.is_empty() {
        let one = behind.first().copied().unwrap_or_default();
        sheets.warn(format!("{} of the board's nets have made-up names that are not the schematic's, such as {one}. Update the PCB to renew them", behind.len()));
    }

    let mut plans: Vec<Rename> = vec![];
    // What each label is to say, for all copies of its sheet.
    let mut says: BTreeMap<Place, BTreeSet<String>> = BTreeMap::new();
    let mut keep = |wires: &[&Wire], says: &mut BTreeMap<Place, BTreeSet<String>>| {
        for w in wires {
            for (place, text) in w.names.iter().filter_map(|n| Some((n.place.clone()?, n.text.clone()))) {
                says.entry(place).or_default().insert(text);
            }
            if let Some(place) = w.first_new(copies) {
                says.entry(place).or_default().insert(String::new());
            }
        }
    };
    for groups in drawing.nets.values() {
        let wires: Vec<&Wire> = groups.iter().map(|g| &drawing.wires[g]).collect();
        let asked = |w: &Wire| -> BTreeSet<&str> { w.pins.iter().filter_map(|(c, _, n)| wanted.get(&(*c, n.as_str())).copied()).collect() };
        let all: BTreeSet<&str> = wires.iter().flat_map(|w| asked(w)).collect();
        let named: BTreeSet<&str> =
            wires.iter().flat_map(|w| &w.pins).filter_map(|(c, _, n)| Some(short(nodes.get(&(copies[*c].reference.clone(), n.clone()))?))).collect();
        let (Some(&old), 1) = (named.first(), named.len()) else {
            if all.iter().any(|a| !named.contains(a)) {
                sheets.warn(format!("The wires of {} could not be followed; their names stay", named.into_iter().collect::<Vec<_>>().join(", ")));
            }
            keep(&wires, &mut says);
            continue;
        };
        if all.is_empty() {
            continue;
        }
        let mut planned: Vec<(Vec<&Wire>, bool, &str)> = vec![];
        if all.len() == 1 {
            planned.push((wires, true, all.first().copied().unwrap_or(old)));
        } else {
            for w in wires {
                let own = asked(w);
                if own.len() > 1 {
                    let own: Vec<&str> = own.into_iter().collect();
                    sheets.warn(format!("{old} is {} on the board, but one wire here. Change the wires by hand", own.join(" and ")));
                    keep(&[w], &mut says);
                } else {
                    planned.push((vec![w], false, own.first().copied().unwrap_or(old)));
                }
            }
        }
        for (wires, whole, new) in planned {
            if new == old {
                keep(&wires, &mut says);
                continue;
            }
            match rename(&wires, whole, old, new, copies) {
                Ok(plan) => {
                    for p in &plan.places {
                        says.entry(p.clone()).or_default().insert(new.to_owned());
                    }
                    // Its other labels stay, also where another copy of the sheet would have them changed.
                    for (place, text) in wires.iter().flat_map(|w| &w.names).filter_map(|n| Some((n.place.as_ref()?, &n.text))) {
                        if !plan.places.contains(place) {
                            says.entry(place.clone()).or_default().insert(text.clone());
                        }
                    }
                    plans.push(plan);
                }
                Err(why) => {
                    sheets.warn(format!("{old} is {new} on the board, but {why}"));
                    keep(&wires, &mut says);
                }
            }
        }
    }

    let mut done: BTreeSet<Place> = BTreeSet::new();
    let mut counts: BTreeMap<(String, String), usize> = BTreeMap::new();
    for plan in plans {
        let Rename { old, new, places, fresh } = plan;
        if places.iter().any(|p| says[p].len() > 1) {
            sheets.warn(format!("{old} is {new} on the board, but its sheet is used more than once and other copies differ. It stays"));
            continue;
        }
        let places: Vec<Place> = places.into_iter().filter(|p| done.insert(p.clone())).collect();
        let count = places.len();
        for p in places {
            match p {
                Place::Label(at) => sheets.change(at).items_mut()[1] = quote(&new),
                Place::SheetPin(at, j) => sheets.change(at).items_mut()[j].items_mut()[1] = quote(&new),
                Place::New(at, _) => {
                    if let Some((spot, away, _)) = &fresh {
                        sheets.add(at.0, label(&new, *spot, *away, size));
                    }
                }
            }
        }
        match (count, fresh) {
            (0, _) => {}
            (_, Some((_, _, pin))) => sheets.tell(BackKind::Net, &old, format!("→ {new}, a label at {pin}")),
            (n, _) => *counts.entry((old, new)).or_default() += n,
        }
    }
    for ((old, new), n) in counts {
        sheets.tell(BackKind::Net, &old, format!("→ {new}, on {n} label{}", if n == 1 { "" } else { "s" }));
    }
}

#[cfg(test)]
#[path = "back_nets_tests.rs"]
mod tests;
