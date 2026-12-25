//! The junction dots an edit of a sheet needs, and those it leaves without a purpose, by the rule
//! of KiCad's `JUNCTION_HELPERS::AnalyzePoint`. They go into the same undo step as the edit.
use super::back_nets::{library, pins};
use super::sheet_drag::Swing;
use super::*;
use crate::editors::sexpr::{Sexpr, list, num};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

pub(super) type At = (i64, i64);

pub(super) fn nm([x, y]: XY) -> At {
    ((x * 1e6).round() as i64, (y * 1e6).round() as i64)
}
/// On the line, its ends too.
fn on(p: At, [a, b]: [At; 2]) -> bool {
    if p.0 < a.0.min(b.0) || p.0 > a.0.max(b.0) || p.1 < a.1.min(b.1) || p.1 > a.1.max(b.1) {
        return false;
    }
    let [d, e] = [(b.0 - a.0, b.1 - a.1), (p.0 - a.0, p.1 - a.1)].map(|v| (v.0 as i128, v.1 as i128));
    d.0 * e.1 == d.1 * e.0
}
/// Whole degrees, as KiCad compares them.
fn way(from: At, to: At) -> i32 {
    (((to.1 - from.1) as f64).atan2((to.0 - from.0) as f64).to_degrees().round() as i32).rem_euclid(360)
}

/// Where one thing on a sheet can be joined to others.
#[derive(Clone, Default, Debug)]
struct Contact {
    /// The last one tells a bus from a wire.
    lines: Vec<([At; 2], bool)>,
    /// Pins of symbols and sheets.
    pins: Vec<At>,
    entries: Vec<At>,
    labels: Vec<At>,
    dot: Option<At>,
}

impl Contact {
    fn of(n: &Sexpr, symbols: &BTreeMap<String, &Sexpr>) -> Self {
        let mut c = Self::default();
        let at = n.xy("at");
        match n.key() {
            "wire" | "bus" => {
                let points: Vec<At> = n.get("pts").into_iter().flat_map(|p| p.all("xy")).filter_map(|p| Some(nm([p.num(0)?, p.num(1)?]))).collect();
                c.lines = points.windows(2).filter(|w| w[0] != w[1]).map(|w| ([w[0], w[1]], n.key() == "bus")).collect();
            }
            "bus_entry" => {
                if let Some((at, size)) = at.zip(n.xy("size")) {
                    c.entries = vec![nm(at), nm([at[0] + size[0], at[1] + size[1]])];
                }
            }
            "junction" => c.dot = at.map(nm),
            "label" | "global_label" | "hierarchical_label" => c.labels.extend(at.map(nm)),
            "sheet" => c.pins = n.all("pin").filter_map(|p| p.xy("at")).map(nm).collect(),
            "symbol" => {
                let word = |k: &str| n.get(k).map(|v| v.arg(0));
                let unit = word("unit").and_then(|u| u.parse().ok()).unwrap_or(1);
                if let Some(def) = word("lib_name").or_else(|| word("lib_id")).and_then(|name| symbols.get(&name)) {
                    c.pins = pins(def, n, unit).iter().map(|p| nm(p.at)).collect();
                }
            }
            _ => {}
        }
        c
    }
    fn points(&self) -> impl Iterator<Item = At> + '_ {
        let ends = self.lines.iter().flat_map(|l| l.0);
        ends.chain(self.pins.iter().chain(&self.entries).chain(&self.labels).chain(&self.dot).copied())
    }
    fn moved(&self, f: &impl Fn(At) -> At) -> Self {
        let all = |v: &[At]| v.iter().map(|p| f(*p)).collect::<Vec<_>>();
        Self {
            lines: self.lines.iter().map(|(l, bus)| (l.map(f), *bus)).collect(),
            pins: all(&self.pins),
            entries: all(&self.entries),
            labels: all(&self.labels),
            dot: self.dot.map(f),
        }
    }
}

type Sheet = HashMap<(u64, u64), Contact>;

/// Whether three ways or more meet at a place. With `split`, lines that only pass through count as
/// ending there.
fn meet(sheet: &Sheet, p: At, split: bool) -> bool {
    let entries = sheet.values().flat_map(|c| &c.entries).filter(|e| **e == p).count();
    // Pins of one symbol on one another count once.
    let pins = sheet.values().filter(|c| c.pins.contains(&p)).count();
    let label = sheet.values().any(|c| c.labels.contains(&p));
    let count = |bus: bool| {
        let (mut ends, mut through) = (BTreeSet::new(), BTreeSet::new());
        let other = entries + if bus { 0 } else { pins };
        for &([a, b], _) in sheet.values().flat_map(|c| &c.lines).filter(|l| l.1 == bus && on(p, l.0)) {
            if p == a || p == b {
                ends.insert(way(p, if p == a { b } else { a }));
            } else {
                through.extend([way(p, a), way(p, b)]);
            }
        }
        // Two pieces of one straight line pass through like a whole one.
        if ends.len() == 2 && ends.iter().any(|a| ends.contains(&((a + 180) % 360))) && !split {
            through.append(&mut ends);
        }
        let ending = !ends.is_empty();
        if split || label || other > 0 || ending {
            ends.append(&mut through);
        }
        (ends.len() + other, ending || split)
    };
    let ((wires, _), (buses, ending)) = (count(false), count(true));
    if entries > 0 {
        // An entry joins one wire to one bus by itself.
        return (wires > 2 && buses == 1) || (buses - entries >= 3 && ending);
    }
    wires >= 3 || buses >= 3
}

/// Where dots are to be added, and the ones to be removed.
fn dots(before: &Sheet, after: &Sheet, touched: &HashSet<(u64, u64)>) -> (Vec<At>, Vec<(u64, u64)>) {
    let mut near: BTreeSet<At> = BTreeSet::new();
    for sheet in [before, after] {
        for c in touched.iter().filter_map(|k| sheet.get(k)) {
            near.extend(c.points());
            // Others may end on a line that came or went.
            for (line, _) in &c.lines {
                near.extend(sheet.values().flat_map(Contact::points).filter(|p| on(*p, *line)));
            }
        }
    }
    let there: HashMap<At, (u64, u64)> = after.iter().filter_map(|(k, c)| Some((c.dot?, *k))).collect();
    let (mut add, mut gone) = (vec![], vec![]);
    for p in near {
        match there.get(&p) {
            None if meet(after, p, false) => add.push(p),
            // One that the person put there, or that had no purpose before, is theirs.
            Some(k) if !touched.contains(k) && meet(before, p, true) && !meet(after, p, true) => gone.push(*k),
            _ => {}
        }
    }
    (add, gone)
}

pub(super) fn dot(p: At) -> Sexpr {
    list(
        "junction",
        [
            list("at", [num(mm(p.0)), num(mm(p.1))]),
            list("diameter", [num(0.)]),
            list("color", [0.; 4].map(num)),
            super::board_edits::fresh(),
        ],
    )
}

/// What an edit does to the things it names.
pub(super) enum Doing<'a> {
    /// These items with these uuids are written, and those are deleted. Some may be turned right after.
    Write(&'a [Sexpr], &'a [(u64, u64)], Vec<(u64, u64)>, Option<&'a (Swing, Vec<usize>)>),
    Move(Vec<(u64, u64)>, XY),
    /// About a point, by quarter turns.
    Rotate(Vec<(u64, u64)>, XY, f64),
}

impl Doc {
    /// The dots to write and the ones to delete along with an edit. None on a board.
    pub(super) fn joints(&self, doing: Doing) -> R<(Vec<Sexpr>, Vec<(u64, u64)>)> {
        if self.kind != KB_DOC_SCHEMATIC {
            return Ok(Default::default());
        }
        let none = BTreeMap::new();
        let mut before = Sheet::new();
        for (i, t) in self.items.iter().enumerate() {
            let mut own = t;
            while own.parent != KB_NONE {
                own = self.items.get(own.parent as usize).ok_or("Invalid parent")?;
            }
            let key = (own.uuid_hi, own.uuid_lo);
            let at = (t.at_x, t.at_y);
            match t.kind {
                KB_ITEM_PIN | KB_ITEM_SHEET_PIN => before.entry(key).or_default().pins.push(at),
                KB_ITEM_JUNCTION => before.entry(key).or_default().dot = Some(at),
                KB_ITEM_LABEL => before.entry(key).or_default().labels.push(at),
                KB_ITEM_WIRE | KB_ITEM_BUS if t.parent == KB_NONE => {
                    before.insert(key, Contact::of(&self.expression(self.items[i])?, &none));
                }
                _ => {}
            }
        }
        let mut after = before.clone();
        let mut touched = HashSet::new();
        let mut shift = |keys: Vec<(u64, u64)>, f: &dyn Fn(At) -> At| {
            for k in keys {
                if let Some(c) = after.get_mut(&k) {
                    *c = c.moved(&f);
                    touched.insert(k);
                }
            }
        };
        match doing {
            Doing::Move(keys, [x, y]) => {
                let d = nm([x, y]);
                shift(keys, &|p| (p.0 + d.0, p.1 + d.1));
            }
            Doing::Rotate(keys, about, degrees) => {
                let c = nm(about);
                let turns = (degrees / 90.).round().rem_euclid(4.) as i32;
                shift(keys, &|p| {
                    // To the left on a sheet, whose y runs down.
                    let (x, y) = (0..turns).fold((p.0 - c.0, p.1 - c.1), |(x, y), _| (y, -x));
                    (c.0 + x, c.1 + y)
                });
            }
            Doing::Write(put, keys, gone, swing) => {
                // One that only goes elsewhere takes its pins along.
                let mut slid = HashMap::new();
                if let Some((by, which)) = swing {
                    let to = |p: At| nm(by.to([p.0 as f64 / 1e6, p.1 as f64 / 1e6]));
                    slid.extend(which.iter().filter_map(|&i| Some((keys[i], before.get(&keys[i])?.moved(&to)))));
                }
                for (n, k) in put.iter().zip(keys).filter(|(n, _)| n.key() == "symbol" && n.get("lib_id").is_some()) {
                    let Some(&id) = self.stable.get(k).filter(|_| !slid.contains_key(k)) else { continue };
                    let was = self.expression(self.get(id)?)?;
                    let same = ["lib_id", "lib_name", "unit", "body_style", "convert", "mirror"].iter().all(|w| was.get(w) == n.get(w));
                    let turn = |n: &Sexpr| n.get("at").and_then(|a| a.num(2)).unwrap_or(0.);
                    if let (true, Some(a), Some(b), Some(c)) = (same && turn(&was) == turn(n), was.xy("at"), n.xy("at"), before.get(k)) {
                        let d = nm([b[0] - a[0], b[1] - a[1]]);
                        slid.insert(*k, c.moved(&|p| (p.0 + d.0, p.1 + d.1)));
                    }
                }
                let asks = |(n, k): (&Sexpr, &(u64, u64))| n.key() == "symbol" && n.get("lib_id").is_some() && !slid.contains_key(k);
                let whole = if put.iter().zip(keys).any(asks) {
                    let text = self.written_out()?;
                    Some(sexpr::parse(&decode_snapshot(text)?).map_err(|e| format!("The sheet's symbols: {e}"))?)
                } else {
                    None
                };
                // Those that a placed or pasted symbol brings with it go before the sheet's own.
                let mut symbols = whole.as_ref().map(library).unwrap_or_default();
                symbols.extend(put.iter().filter(|n| n.key() == "symbol" && n.get("lib_id").is_none()).map(|n| (n.arg(0), n)));
                for k in gone {
                    after.remove(&k);
                    touched.insert(k);
                }
                for (n, k) in put.iter().zip(keys) {
                    after.insert(*k, slid.remove(k).unwrap_or_else(|| Contact::of(n, &symbols)));
                    touched.insert(*k);
                }
            }
        }
        let (add, gone) = dots(&before, &after, &touched);
        Ok((add.into_iter().map(dot).collect(), gone))
    }
    pub(super) fn stage_joints(&self, tx: u64, dots: &[Sexpr], spare: &[(u64, u64)]) -> R<()> {
        for &(hi, lo) in spare {
            status("delete", unsafe { api().kb_tx_delete(self.h, tx, hi, lo) })?;
        }
        for n in dots {
            let (hi, lo) = n.get("uuid").and_then(|u| uuid_words(&u.arg(0))).ok_or("The junction has no UUID")?;
            let text = sections::as_filed(n);
            status("write", unsafe { api().kb_tx_put(self.h, tx, hi, lo, text.as_ptr(), text.len()) })?;
        }
        Ok(())
    }
    pub(super) fn keys_of(&self, ids: &[u64]) -> R<Vec<(u64, u64)>> {
        ids.iter().map(|&id| self.get(id).map(|t| (t.uuid_hi, t.uuid_lo))).collect()
    }
}

#[cfg(test)]
#[path = "joints_tests.rs"]
mod tests;
