//! A sheet's own definitions of symbols: what they draw, and how they are filed.
use super::*;
use crate::editors::sexpr::{Sexpr, list, num, quote};
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// The unit and body style of a definition's drawing, from its name `NAME_unit_style`.
pub(super) fn part_of(drawing: &Sexpr) -> Option<(u32, u32)> {
    let name = drawing.arg(0);
    let mut ends = name.rsplitn(3, '_');
    let (style, unit) = (ends.next()?.parse().ok()?, ends.next()?.parse().ok()?);
    Some((unit, style))
}
pub(super) fn number(node: &Sexpr, key: &str) -> u32 {
    node.get(key).and_then(|u| u.num(0)).unwrap_or(1.) as u32
}
/// Evened out over file versions, as far as it shows.
pub(super) fn plain(node: &Sexpr) -> Sexpr {
    match node {
        Sexpr::Atom(a) => match a.parse::<f64>() {
            Ok(v) => num(v),
            Err(_) => node.clone(),
        },
        Sexpr::List(items) => {
            // KiCad works out how thick bold text is.
            let shows = items.iter().filter(|n| !matches!(n.key(), "id" | "uuid" | "thickness") && n.compact() != "(hide no)");
            // `hide` was a bare word once.
let even = |(i, n): (usize, &Sexpr)| match n {
                Sexpr::Atom(a) if i > 0 && a == "hide" => list("hide", [Sexpr::Atom("yes".into())]),
                n => plain(n),
            };
            Sexpr::List(shows.enumerate().map(even).collect())
        }
    }
}
/// What is drawn for each unit and body style, in any order.
pub(super) fn drawing(def: &Sexpr) -> BTreeMap<(u32, u32), Vec<String>> {
    let mut out: BTreeMap<_, Vec<String>> = BTreeMap::new();
    for unit in def.all("symbol") {
        let shapes = unit.items().iter().skip(2).filter(|n| n.key() != "unit_name").map(|n| plain(n).compact());
        out.entry(part_of(unit).unwrap_or_default()).or_default().extend(shapes);
    }
    out.retain(|_, shapes| !shapes.is_empty());
    out.values_mut().for_each(|shapes| shapes.sort());
    out
}
/// A definition as KiCad lays it out among a sheet's own.
fn definition_filed(def: &Sexpr) -> String {
    let file = list("kicad_sch", [list("lib_symbols", [def.clone()])]).to_file();
    file.trim_start_matches("(kicad_sch\n\t(lib_symbols\n\t\t").trim_end_matches("\n\t)\n)\n").to_owned()
}
pub(super) fn filed(node: &Sexpr) -> String {
    if node.get("lib_id").is_some() { sections::as_filed(node) } else { definition_filed(node) }
}

#[cfg(test)]
#[path = "change_symbol_tests.rs"]
mod tests;
