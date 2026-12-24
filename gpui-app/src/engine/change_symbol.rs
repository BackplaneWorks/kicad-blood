//! Give placed parts another library symbol. What the person gave them stays.
use super::*;
use crate::editors::sexpr::{Sexpr, list, num, quote};
use std::collections::{BTreeSet, HashSet};

/// The unit and body style of a definition's drawing, from its name `NAME_unit_style`.
fn part_of(drawing: &Sexpr) -> Option<(u32, u32)> {
    let name = drawing.arg(0);
    let mut ends = name.rsplitn(3, '_');
    let (style, unit) = (ends.next()?.parse().ok()?, ends.next()?.parse().ok()?);
    Some((unit, style))
}
fn number(node: &Sexpr, key: &str) -> u32 {
    node.get(key).and_then(|u| u.num(0)).unwrap_or(1.) as u32
}
fn field(node: &Sexpr, key: &str) -> String {
    node.all("property").find(|p| p.arg(0) == key).map(|p| p.arg(1)).unwrap_or_default()
}

/// `placed` as the symbol `lib`. Its place, UUID, number and value stay, and so does each field
/// that the library leaves empty or does not have. A power symbol's value is its net, so that is new.
fn changed(placed: &Sexpr, def: &Sexpr, lib: &str) -> R<Sexpr> {
    let reference = field(placed, "Reference");
    let power = def.get("power").is_some();
    if reference.starts_with('#') != power {
        return Err(match power {
            true => format!("{lib} is a power symbol, and {reference} is a part"),
            false => format!("{lib} is a part, and {} is a power symbol", field(placed, "Value")),
        });
    }
    let parts: BTreeSet<_> = def.all("symbol").filter_map(part_of).collect();
    let (unit, last) = (number(placed, "unit"), parts.iter().map(|p| p.0).max().unwrap_or(1).max(1));
    if unit > last {
        return Err(format!("{reference} is unit {unit}, and {lib} has only {last}"));
    }
    let mut out = placed.clone();
    out.set(list("lib_id", [quote(lib)]));
    out.items_mut().retain(|n| !matches!(n.key(), "pin" | "lib_name"));
    if number(placed, "body_style") > 1 && !parts.iter().any(|p| p.1 == number(placed, "body_style")) {
        out.set(list("body_style", [num(1.)]));
    }
    for theirs in def.all("property") {
        let (key, text) = (theirs.arg(0), theirs.arg(1));
        let kept = key == "Reference" || (key == "Value" && !power) || key.starts_with("ki_");
        if kept || text.is_empty() || text == "~" {
            continue;
        }
        if let Some(own) = out.items_mut().iter_mut().find(|n| n.key() == "property" && n.arg(0) == key) {
            own.items_mut()[2] = quote(&text);
        } else {
            let mut own = theirs.clone();
            if let Some(at) = placed.get("at") {
                own.set(at.clone());
            }
            let end = out.items().iter().rposition(|n| n.key() == "property").map_or(out.items().len(), |i| i + 1);
            out.items_mut().insert(end, own);
        }
    }
    let mut seen = HashSet::new();
    let numbers = def.all("symbol").flat_map(|s| s.all("pin")).filter_map(|p| p.get("number")).map(|n| n.arg(0));
    let pins = numbers.filter(|n| seen.insert(n.clone())).map(|n| {
        let old = placed.all("pin").find(|p| p.arg(0) == n).cloned();
        old.unwrap_or_else(|| list("pin", [quote(&n), placement::fresh()]))
    });
    let at = out.items().iter().position(|n| n.key() == "instances").unwrap_or(out.items().len());
    let pins: Vec<_> = pins.collect();
    out.items_mut().splice(at..at, pins);
    Ok(out)
}

/// A definition as KiCad lays it out among a sheet's own.
fn definition_filed(def: &Sexpr) -> String {
    let file = list("kicad_sch", [list("lib_symbols", [def.clone()])]).to_file();
    file.trim_start_matches("(kicad_sch\n\t(lib_symbols\n\t\t").trim_end_matches("\n\t)\n)\n").to_owned()
}
fn filed(node: &Sexpr) -> String {
    if node.get("lib_id").is_some() { sections::as_filed(node) } else { definition_filed(node) }
}

impl Doc {
    /// One undo step. All units of a part on this sheet change together.
    pub(super) fn change_symbols(&mut self, actor: &str, ids: &[u64], lib: &str) -> R<Vec<u64>> {
        if self.kind != KB_DOC_SCHEMATIC {
            return Err("Only a schematic has symbols".into());
        }
        let mut chosen = HashSet::new();
        for t in ids.iter().map(|&id| self.get(id)).collect::<R<Vec<_>>>()? {
            if t.kind == KB_ITEM_SYMBOL {
                chosen.insert((t.uuid_hi, t.uuid_lo));
            }
        }
        if chosen.is_empty() {
            return Err("Select a symbol first".into());
        }
        let tree = sexpr::parse(&decode_snapshot(self.render()?)?).map_err(|e| e.to_string())?;
        let key = |s: &Sexpr| s.get("uuid").and_then(|u| uuid_words(&u.arg(0)));
        // As it is numbered in the copy of the sheet on screen, which the field need not say.
        let called = |s: &Sexpr| self.reference(s).unwrap_or_else(|| field(s, "Reference"));
        let name = |s: &Sexpr| (called(s), s.get("lib_id").map(|l| l.arg(0)));
        let whole: HashSet<_> = tree.all("symbol").filter(|s| key(s).is_some_and(|k| chosen.contains(&k))).map(name).collect();
        let numbered = |s: &Sexpr| !called(s).ends_with('?') && whole.contains(&name(s));
        let parts = tree.all("symbol").filter(|s| key(s).is_some_and(|k| chosen.contains(&k)) || numbered(s));
        let parts: Vec<_> = parts.filter(|s| s.get("lib_id").is_none_or(|l| l.arg(0) != lib)).collect();
        if parts.is_empty() {
            return Err(format!("Already {lib}"));
        }
        let own = tree.get("lib_symbols").and_then(|n| n.all("symbol").find(|n| n.arg(0) == lib));
        let import = if own.is_none() { Some(self.definition(lib)?) } else { None };
        let def = own.or(import.as_ref()).ok_or("Missing symbol")?;
        let mut batch = Batch::default();
        let mut keys = vec![];
        for part in parts {
            batch.made.push(batch.put.len());
            batch.put.push(changed(part, def, lib)?);
            keys.push(key(part).ok_or("Invalid item UUID")?);
        }
        if let Some(def) = import {
            let (mut hi, mut lo) = (0, 0);
            status("symbol definition ID", unsafe { api().kb_definition_id(lib.as_ptr(), lib.len(), &mut hi, &mut lo) })?;
            batch.put.insert(0, def);
            keys.insert(0, (hi, lo));
            batch.made.iter_mut().for_each(|i| *i += 1);
        }
        self.commit_keyed(actor, "Change symbol", batch, keys, filed)
    }
}

#[cfg(test)]
#[path = "change_symbol_tests.rs"]
mod tests;
