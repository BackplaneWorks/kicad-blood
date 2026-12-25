//! The units of a part, and placing one after the other.
use super::*;
use crate::editors::sexpr::{Sexpr, atom, list, num};
use std::collections::BTreeSet;

/// What a symbol on a sheet is one of.
#[derive(Clone, Debug, PartialEq)]
pub struct Unit {
    pub reference: String,
    pub lib_id: String,
    pub unit: u32,
    /// How many its symbol has.
    pub count: u32,
    pub angle: f64,
    /// Turned over from left to right after that.
    pub over: bool,
}

fn most(def: &Sexpr, back: usize) -> u32 {
    def.all("symbol").filter_map(|s| s.arg(0).rsplit('_').nth(back)?.parse().ok()).max().unwrap_or(1).max(1)
}
pub(super) fn count(def: &Sexpr) -> u32 {
    most(def, 1)
}
pub(super) fn styles(def: &Sexpr) -> u32 {
    most(def, 0)
}

/// The units of this part that these sheets have. Parts without a number are told apart by their symbol.
pub fn placed_units<'a>(sheets: impl Iterator<Item = &'a Sexpr>, part: &Unit) -> BTreeSet<u32> {
    let mut out = BTreeSet::new();
    let bare = part.reference.ends_with('?');
    for symbol in sheets.flat_map(|s| s.all("symbol")).filter(|s| !bare || s.get("lib_id").is_some_and(|l| l.arg(0) == part.lib_id)) {
        let unit = |n: &Sexpr| n.get("unit").and_then(|u| u.arg(0).parse().ok()).unwrap_or(1);
        let mut paths = symbol.get("instances").into_iter().flat_map(|i| i.all("project")).flat_map(|p| p.all("path")).peekable();
        if paths.peek().is_none() {
            let own = symbol.all("property").any(|p| p.arg(0) == "Reference" && p.arg(1) == part.reference);
            out.extend(own.then(|| unit(symbol)));
        }
        out.extend(paths.filter(|p| p.get("reference").is_some_and(|r| r.arg(0) == part.reference)).map(unit));
    }
    out
}

impl Doc {
    pub(super) fn unit_of(&self, id: u64) -> R<Unit> {
        let t = self.get(id)?;
        let n = self.expression(t)?;
        if n.key() != "symbol" {
            return Err("Select a symbol".into());
        }
        let (project, here) = self.copy();
        let own = instances::reference_unit(&n, project, here);
        let (reference, unit) = own.unwrap_or_else(|| (n.all("property").find(|p| p.arg(0) == "Reference").map(|p| p.arg(1)).unwrap_or_default(), None));
        let angle = n.get("at").and_then(|a| a.num(2)).unwrap_or(0.);
        let mirror = n.get("mirror").map(|m| m.arg(0));
        Ok(Unit {
            reference,
            lib_id: n.get("lib_id").map(|l| l.arg(0)).unwrap_or_default(),
            unit: unit.or_else(|| n.get("unit")?.arg(0).parse().ok()).unwrap_or(1),
            count: self.ways(&n).0,
            // From top to bottom is the same and half a turn.
            angle: if mirror.as_deref() == Some("x") { (angle + 180.).rem_euclid(360.) } else { angle },
            over: mirror.is_some(),
        })
    }
    /// A copy of `like` with everything but its place, as another unit.
    pub(super) fn next_unit(&mut self, like: u64, unit: u32, at: XY, angle: f64, over: bool) -> R<Sexpr> {
        let mut n = self.expression(self.get(like)?)?;
        if n.key() != "symbol" {
            return Err("Select a symbol".into());
        }
        let most = self.ways(&n).0;
        if !(1..=most).contains(&unit) {
            return Err(format!("This part has {most} unit{}", if most == 1 { "" } else { "s" }));
        }
        let from = n.xy("at").ok_or("Missing position")?;
        board_edits::shift(&mut n, [at[0] - from[0], at[1] - from[1]]);
        placement::renew(&mut n);
        if let Some(a) = n.get_mut("at") {
            a.items_mut().truncate(3);
            a.items_mut().push(num(angle));
        }
        n.items_mut().retain(|c| c.key() != "mirror");
        if over {
            let i = n.items().iter().position(|c| c.key() == "at").map_or(1, |i| i + 1);
            n.items_mut().insert(i, list("mirror", [atom("y")]));
        }
        let number = || list("unit", [num(unit as f64)]);
        n.set(number());
        let paths = n.items_mut().iter_mut().filter(|c| c.key() == "instances").flat_map(|i| i.items_mut()).filter(|p| p.key() == "project");
        paths.flat_map(|p| p.items_mut()).filter(|p| p.key() == "path").for_each(|p| p.set(number()));
        self.resettle(&mut n, &mut None)?;
        Ok(n)
    }
}

#[cfg(test)]
#[path = "units_tests.rs"]
mod tests;
