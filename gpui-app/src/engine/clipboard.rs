//! Copy and paste, in the text KiCad's own editors put on the clipboard: a small board whose
//! origin is the place it was copied from, or a sheet's symbol definitions and items where they were.
use super::*;
use crate::canvas::Item;
use crate::editors::sexpr::{Sexpr, atom, list, num, quote};
use std::collections::{HashMap, HashSet};

/// What a clipboard holds.
#[derive(Debug, Default)]
pub(super) struct Clip {
    board: bool,
    version: Option<Sexpr>,
    layers: Option<Sexpr>,
    definitions: Vec<Sexpr>,
    items: Vec<Sexpr>,
    /// Sheets, which would need pages and files of their own.
    pub left_out: usize,
}

/// What a clipboard holds, as it looks.
pub struct Glimpse {
    pub board: bool,
    pub shapes: Vec<Item>,
    pub left_out: usize,
}

impl Clip {
    pub fn parse(text: &str) -> R<Self> {
        const NOTHING: &str = "There is nothing on the clipboard that can be pasted here";
        if !text.trim_start().starts_with('(') {
            return Err(NOTHING.into());
        }
        // A sheet's clipboard is several expressions, not one.
        let all = sexpr::parse(&format!("(clip {text}\n)")).map_err(|_| NOTHING)?;
        let mut clip = Self::default();
        let (mut nets, mut items) = (HashMap::new(), vec![]);
        let mut take = |n: &Sexpr| match n.key() {
            "version" => clip.version = Some(n.clone()),
            "layers" => clip.layers = Some(n.clone()),
            "lib_symbols" => clip.definitions.extend(n.all("symbol").cloned()),
            "sheet" => clip.left_out += 1,
            "net" => {
                nets.insert(n.arg(0), n.arg(1));
            }
            _ if n.get("uuid").is_some() => items.push(n.clone()),
            _ => {}
        };
        for root in all.items().iter().skip(1) {
            match root.key() {
                "kicad_pcb" | "kicad_sch" => root.items().iter().for_each(&mut take),
                _ => take(root),
            }
        }
        clip.items = items;
        clip.board = all.items().iter().any(|n| matches!(n.key(), "kicad_pcb" | "footprint"));
        if clip.items.is_empty() {
            return Err(if clip.left_out > 0 { "Sheets cannot be pasted yet".into() } else { NOTHING.into() });
        }
        if clip.board {
            clip.items.iter_mut().for_each(|n| name_nets(n, &nets));
        }
        Ok(clip)
    }
    /// A document of its own, for the engine to draw.
    fn document(&self) -> String {
        let version = self.version.clone().unwrap_or_else(|| list("version", [atom("20260306")]));
        let mut n = vec![version, list("generator", [quote("kicad-blood")])];
        if self.board {
            n.extend(self.layers.clone());
        } else {
            n.extend([placement::fresh(), list("paper", [quote("A4")]), list("lib_symbols", self.definitions.iter().cloned())]);
        }
        n.extend(self.items.iter().cloned());
        list(if self.board { "kicad_pcb" } else { "kicad_sch" }, n).to_file()
    }
}

/// Older boards number their nets, and list the names. Newer ones have only the names.
fn name_nets(n: &mut Sexpr, nets: &HashMap<String, String>) {
    let Sexpr::List(children) = n else { return };
    for child in children.iter_mut() {
        if child.key() != "net" {
            name_nets(child, nets);
            continue;
        }
        let numbered = matches!(child.items().get(1), Some(Sexpr::Atom(a)) if !a.starts_with('"'));
        if numbered {
            let name = child.items().get(2).map(|_| child.arg(1)).or_else(|| nets.get(&child.arg(0)).cloned());
            *child = list("net", [quote(&name.unwrap_or_default())]);
        }
    }
    children.retain(|c| c.key() != "net" || !c.arg(0).is_empty());
}

/// A footprint's place as KiCad 10.99 writes it, or as KiCad 10 does. Nothing else differs.
fn placed_as(n: &mut Sexpr, newer: bool) -> R<()> {
    let Some(i) = n.items().iter().position(|c| matches!(c.key(), "at" | "transform")) else {
        return Err("A footprint without a place".into());
    };
    let old = &n.items()[i];
    n.items_mut()[i] = match (old.key(), newer) {
        ("at", true) => {
            let at = |i| num(old.num(i).unwrap_or(0.));
            list("transform", [list("translate", [at(0), at(1)]), list("rotate", [at(2)]), list("scale", [num(1.), num(1.)])])
        }
        ("transform", false) => {
            let [x, y] = old.xy("translate").ok_or("A footprint without a place")?;
            if old.xy("scale").is_some_and(|s| s != [1.; 2]) {
                return Err("This footprint is scaled, which the board's older format cannot hold".into());
            }
            let angle = old.get("rotate").and_then(|r| r.num(0)).filter(|a| *a != 0.);
            list("at", [x, y].into_iter().chain(angle).map(num))
        }
        _ => return Ok(()),
    };
    Ok(())
}

/// New UUIDs throughout. What names another item of the same clipboard, as a group its members,
/// names the new one.
fn renew(items: &mut [Sexpr]) {
    fn each(n: &mut Sexpr, new: &mut HashMap<String, Sexpr>) {
        if matches!(n.key(), "uuid" | "tstamp") {
            let old = n.arg(0);
            *n = new.entry(old).or_insert_with(placement::fresh).clone();
        } else if let Sexpr::List(children) = n {
            children.iter_mut().for_each(|c| each(c, new));
        }
    }
    let mut new = HashMap::new();
    items.iter_mut().for_each(|n| each(n, &mut new));
    for members in items.iter_mut().filter_map(|n| n.get_mut("members")) {
        let kept: Vec<_> = (0..members.items().len() - 1).filter_map(|i| Some(quote(&new.get(&members.arg(i))?.arg(0)))).collect();
        *members = list("members", kept);
    }
}

/// `R12` where that is free, else the first number that is. `R?` stays.
fn numbered(name: &str, used: &HashSet<String>) -> String {
    let prefix = name.trim_end_matches(|c: char| c.is_ascii_digit());
    if prefix == name || !used.contains(name) {
        return name.to_owned();
    }
    // Power symbols count with leading zeros.
    let wide = name.len() - prefix.len();
    let wide = if name[prefix.len()..].starts_with('0') { wide } else { 0 };
    (1u64..).map(|n| format!("{prefix}{n:0wide$}")).find(|n| !used.contains(n)).expect("endless numbers")
}

fn reference_of(symbol: &Sexpr) -> Option<String> {
    symbol.all("property").find(|p| p.arg(0) == "Reference").map(|p| p.arg(1))
}
/// All references a sheet's symbols have, in every copy of it.
pub(crate) fn references(sheet: &Sexpr) -> Vec<String> {
    let mut out = vec![];
    for symbol in sheet.all("symbol") {
        out.extend(reference_of(symbol));
        let paths = symbol.get("instances").into_iter().flat_map(|i| i.all("project")).flat_map(|p| p.all("path"));
        out.extend(paths.filter_map(|p| p.get("reference")).map(|r| r.arg(0)));
    }
    out
}

/// The definition under another name, with the drawings inside that repeat it.
fn renamed(def: &Sexpr, name: &str) -> Sexpr {
    let mut out = def.clone();
    let old = def.arg(0);
    let old = old.rsplit(':').next().unwrap_or_default();
    out.items_mut()[1] = quote(name);
    for unit in out.items_mut().iter_mut().filter(|n| n.key() == "symbol") {
        if let Some(rest) = unit.arg(0).strip_prefix(old) {
            unit.items_mut()[1] = quote(&format!("{name}{rest}"));
        }
    }
    out
}

impl Doc {
    fn drawn_from(bytes: &[u8]) -> R<Self> {
        library()?;
        let mut doc = Doc::default();
        status("read the clipboard", unsafe { api().kb_doc_open_bytes(bytes.as_ptr(), bytes.len(), &mut doc.h) })?;
        doc.refresh()?;
        Ok(doc)
    }

    /// The items as KiCad copies them. `from` is the place on a board they will be held by.
    pub(super) fn copy_out(&mut self, ids: &[u64], from: XY) -> R<String> {
        if ids.is_empty() {
            return Err("No items selected".into());
        }
        let mut items = vec![];
        for &id in ids {
            let mut n = self.expression(self.get(id)?)?;
            match n.key() {
                "group" => return Err("Copy the group's items, not the group".into()),
                "sheet" => return Err("Sheets cannot be copied yet".into()),
                _ => {}
            }
            if let Some(name) = self.reference(&n) {
                if let Some(p) = n.items_mut().iter_mut().find(|p| p.key() == "property" && p.arg(0) == "Reference") {
                    p.items_mut()[2] = quote(&name);
                }
            }
            items.push(n);
        }
        let whole = sexpr::parse(&decode_snapshot(self.render()?)?).map_err(|e| e.to_string())?;
        if self.kind == KB_DOC_BOARD {
            for n in &mut items {
                board_edits::shift(n, [-from[0], -from[1]]);
            }
            let nets = whole.all("net").map(|n| (n.arg(0), n.arg(1))).collect();
            items.iter_mut().for_each(|n| name_nets(n, &nets));
            let head = ["version", "layers"].map(|k| whole.get(k).cloned().ok_or(format!("The board has no {k}")));
            let [version, layers] = head;
            let mut n = vec![version?, list("generator", [quote("kicad-blood")]), layers?];
            n.extend(items);
            return Ok(list("kicad_pcb", n).to_file());
        }
        let used: HashSet<String> = items.iter().filter_map(name_of).collect();
        let own = whole.get("lib_symbols").into_iter().flat_map(|l| l.all("symbol")).filter(|d| used.contains(&d.arg(0)));
        let mut out = list("lib_symbols", own.cloned()).to_file();
        items.iter().for_each(|n| out.push_str(&n.to_file()));
        Ok(out)
    }

    /// Bring in what `copy_out` or KiCad copied, moved by `delta`. `taken` are the references other
    /// sheets of the project have; without them symbols lose their numbers. The numbers of symbols
    /// whose own are free stay, so that cut and paste moves a part.
    pub(super) fn paste(&mut self, actor: &str, text: &str, delta: XY, taken: Option<&[String]>) -> R<Vec<u64>> {
        let mut clip = Clip::parse(text)?;
        let board = self.kind == KB_DOC_BOARD;
        if clip.board != board {
            return Err(wrong_kind(clip.board));
        }
        renew(&mut clip.items);
        clip.items.iter_mut().for_each(|n| board_edits::shift(n, delta));
        let mut batch = Batch::default();
        let mut keys = vec![];
        if board {
            self.fit_board(&mut clip.items)?;
        } else {
            for (name, def) in self.fit_sheet(&mut clip, taken)? {
                let (mut hi, mut lo) = (0, 0);
                status("symbol definition ID", unsafe { api().kb_definition_id(name.as_ptr(), name.len(), &mut hi, &mut lo) })?;
                keys.push((hi, lo));
                batch.put.push(def);
            }
        }
        for n in clip.items {
            keys.push(uuid_words(&n.get("uuid").ok_or("The item has no UUID")?.arg(0)).ok_or("Invalid item UUID")?);
            batch.made.push(batch.put.len());
            batch.put.push(n);
        }
        let filed = |n: &Sexpr| match n.key() {
            "symbol" => change_symbol::filed(n),
            _ => sections::as_filed(n),
        };
        self.commit_keyed(actor, "Paste", batch, keys, if board { Sexpr::compact } else { filed })
    }

    fn fit_board(&mut self, items: &mut [Sexpr]) -> R<()> {
        for n in items.iter().filter(|n| n.key() != "footprint") {
            for layer in n.all("layer").chain(n.all("layers")).flat_map(|l| (0..l.items().len() - 1).map(|i| l.arg(i))) {
                if !layer.contains(['*', '&']) {
                    self.known_layer(&layer)?;
                }
            }
        }
        if items.iter().any(|n| n.get("net").is_some() || n.all("pad").any(|p| p.get("net").is_some())) {
            self.named_nets()?;
        }
        // One part of the schematic is one footprint: the link goes along only where it is free.
        let place = |n: &Sexpr| n.get("transform").is_some();
        let (mut linked, mut moved) = (HashSet::new(), None);
        if items.iter().any(|n| n.key() == "footprint") {
            for t in self.items.clone().into_iter().filter(|t| t.kind == KB_ITEM_FOOTPRINT) {
                let n = self.expression(t)?;
                moved = moved.or(Some(place(&n)));
                linked.extend(n.get("path").map(|p| p.arg(0)));
            }
        }
        for n in items.iter_mut().filter(|n| n.key() == "footprint") {
            if let Some(newer) = moved {
                placed_as(n, newer)?;
            }
            n.items_mut().retain(|c| !matches!(c.key(), "version" | "generator" | "generator_version"));
            if n.get("path").is_some_and(|p| !linked.insert(p.arg(0))) {
                n.items_mut().retain(|c| !matches!(c.key(), "path" | "sheetname" | "sheetfile"));
            }
        }
        Ok(())
    }

    /// Fit symbols to this sheet. Gives the definitions it lacks, with the names they go by here.
    fn fit_sheet(&mut self, clip: &mut Clip, taken: Option<&[String]>) -> R<Vec<(String, Sexpr)>> {
        let sheet = sexpr::parse(&decode_snapshot(self.render()?)?).map_err(|e| e.to_string())?;
        let mut used: HashSet<String> = references(&sheet).into_iter().chain(taken.into_iter().flatten().cloned()).collect();
        let paths = self.copies(&sheet)?;
        // One number cannot be right for every copy of a sheet.
        let several = paths.all("project").flat_map(|p| p.all("path")).count() > 1;
        let mut numbers: HashMap<String, String> = HashMap::new();
        let mut names: HashMap<String, String> = HashMap::new();
        let mut added: Vec<(String, Sexpr)> = vec![];
        for n in clip.items.iter_mut().filter(|n| n.key() == "symbol") {
            let name = name_of(n).ok_or("A symbol without a library name")?;
            let here = match names.get(&name) {
                Some(here) => here.clone(),
                None => {
                    let id = n.get("lib_id").map(|l| l.arg(0)).unwrap_or_default();
                    let here = self.fit_definition(&name, &id, clip.definitions.iter().find(|d| d.arg(0) == name), &sheet, &mut added)?;
                    names.insert(name.clone(), here.clone());
                    here
                }
            };
            if here != name {
                n.items_mut().retain(|c| c.key() != "lib_name");
                n.items_mut().insert(1, list("lib_name", [quote(&here)]));
            }
            let old = reference_of(n).unwrap_or_default();
            if taken.is_none() || several {
                placement::unnumber(n);
            } else {
                // The units of a part stay together.
                let new = numbers.entry(old.clone()).or_insert_with(|| numbered(&old, &used)).clone();
                used.insert(new.clone());
                if let Some(p) = n.items_mut().iter_mut().find(|p| p.key() == "property" && p.arg(0) == "Reference") {
                    p.items_mut()[2] = quote(&new);
                }
            }
            let reference = reference_of(n).unwrap_or_default();
            let unit = n.get("unit").and_then(|u| u.num(0)).unwrap_or(1.);
            let mut own = paths.clone();
            for path in own.items_mut().iter_mut().filter(|p| p.key() == "project").flat_map(|p| p.items_mut()).filter(|p| p.key() == "path") {
                *path = list("path", [quote(&path.arg(0)), list("reference", [quote(&reference)]), list("unit", [num(unit)])]);
            }
            n.items_mut().retain(|c| c.key() != "instances");
            n.items_mut().push(own);
        }
        Ok(added)
    }
    /// The copies of this sheet, as its symbols list them.
    fn copies(&self, sheet: &Sexpr) -> R<Sexpr> {
        if let Some(own) = sheet.all("symbol").find_map(|s| s.get("instances")) {
            return Ok(own.clone());
        }
        let (project, here) = self.copy();
        let path = match here {
            Some(here) => here.to_owned(),
            None => format!("/{}", sheet.get("uuid").ok_or("Missing root sheet UUID")?.arg(0)),
        };
        Ok(list("instances", [list("project", [quote(project), list("path", [quote(&path)])])]))
    }
    /// The name `def` goes by on this sheet: its own, or another where the sheet has a different
    /// drawing under that one.
    fn fit_definition(&self, name: &str, id: &str, def: Option<&Sexpr>, sheet: &Sexpr, added: &mut Vec<(String, Sexpr)>) -> R<String> {
        let own = |name: &str| sheet.get("lib_symbols").and_then(|l| l.all("symbol").find(|d| d.arg(0) == name));
        let found;
        let def = match def {
            Some(def) => def,
            None if own(name).is_some() => return Ok(name.to_owned()),
            None => {
                found = self.definition(id)?;
                &found
            }
        };
        let base = name.rsplit(':').next().unwrap_or(name);
        let others = (1..).map(|n| format!("{base}_{n}"));
        for name in std::iter::once(name.to_owned()).chain(others) {
            let there = own(&name).or_else(|| added.iter().find(|a| a.0 == name).map(|a| &a.1));
            match there {
                Some(there) if change_symbol::drawing(there) == change_symbol::drawing(def) => return Ok(name),
                Some(_) => {}
                None => {
                    let def = if name == def.arg(0) { def.clone() } else { renamed(def, &name) };
                    added.push((name.clone(), def));
                    return Ok(name);
                }
            }
        }
        unreachable!("endless names")
    }
}
/// The definition a placed symbol is drawn from.
fn name_of(n: &Sexpr) -> Option<String> {
    n.get("lib_name").or(n.get("lib_id")).map(|l| l.arg(0))
}
fn wrong_kind(board: bool) -> String {
    format!("The clipboard has parts of a {}", if board { "board. Paste them on a board" } else { "schematic. Paste them on a sheet" })
}

/// Read the text on a clipboard and draw it, for a `board` or a sheet.
pub fn glimpse(text: &str, board: bool) -> R<Glimpse> {
    let clip = Clip::parse(text)?;
    if clip.board != board {
        return Err(wrong_kind(clip.board));
    }
    let shapes = Doc::drawn_from(clip.document().as_bytes())?.scene.take().ok_or("The clipboard cannot be drawn")?.items().to_vec();
    Ok(Glimpse { board, shapes, left_out: clip.left_out })
}

#[cfg(test)]
#[path = "clipboard_tests.rs"]
mod tests;
