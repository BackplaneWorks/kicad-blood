//! Which of the zones that overlap comes first, by KiCad's rules, and zones without their fill.
use super::*;
use crate::{editors::corners, engine::ZoneLine};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Raise,
    Lower,
    Top,
    Bottom,
}

/// The zones at `from` and on without a gap, going up or down. None when they reach the end of
/// the numbers, so that nothing can give way.
fn row(by: &BTreeMap<u32, Vec<u64>>, from: Option<u32>, up: bool) -> Option<Vec<(u64, u32)>> {
    let mut out = vec![];
    let mut at = from?;
    while let Some(zones) = by.get(&at) {
        let next = if up { at.checked_add(1) } else { at.checked_sub(1) }?;
        out.extend(zones.iter().map(|id| (*id, next)));
        at = next;
    }
    Some(out)
}

/// The new priorities: the zone's own first, then of those that give way to it. Empty when it is
/// there already.
fn order(zones: &[ZoneLine], id: u64, to: Order) -> Result<Vec<(u64, u32)>, String> {
    let zone = zones.iter().find(|z| z.id == id).ok_or("Select one zone first")?;
    if zone.rule {
        return Err("A rule area has no priority".into());
    }
    let meets = |z: &&ZoneLine| z.id != id && !z.rule && z.layers.iter().any(|l| zone.layers.contains(l)) && corners::meet(&z.outline, &zone.outline);
    let others: Vec<&ZoneLine> = zones.iter().filter(meets).collect();
    if others.is_empty() {
        return Err("No other zone overlaps this one".into());
    }
    let own = zone.priority;
    if matches!(to, Order::Raise | Order::Lower) {
        let above = to == Order::Raise;
        let past = others.iter().filter(|z| if above { z.priority > own } else { z.priority < own });
        let Some(next) = (if above { past.min_by_key(|z| z.priority) } else { past.max_by_key(|z| z.priority) }) else { return Ok(vec![]) };
        let free = if above { next.priority.checked_add(1) } else { next.priority.checked_sub(1) };
        // At the end of the numbers the two change places.
        return Ok(match free {
            Some(p) => vec![(id, p)],
            None => vec![(id, next.priority), (next.id, own)],
        });
    }
    let up = to == Order::Top;
    let all = others.iter().map(|z| z.priority);
    let edge = if up { all.max() } else { all.min() }.unwrap_or(own);
    if if up { own >= edge } else { own <= edge } {
        return Ok(vec![]);
    }
    let mut by: BTreeMap<u32, Vec<u64>> = BTreeMap::new();
    for z in zones.iter().filter(|z| z.id != id && !z.rule) {
        by.entry(z.priority).or_default().push(z.id);
    }
    // Take the last one's place and send it back, or go past it. Whichever moves fewer zones.
    let past = if up { edge.checked_add(1) } else { edge.checked_sub(1) };
    let back = row(&by, Some(edge), !up).map(|r| (edge, r));
    let on = row(&by, past, up).zip(past).map(|(r, p)| (p, r));
    let (own, rest) = match (back, on) {
        (Some(a), Some(b)) => if a.1.len() <= b.1.len() { a } else { b },
        (a, b) => a.or(b).ok_or("The priorities have run out")?,
    };
    Ok([(id, own)].into_iter().chain(rest).collect())
}

impl KicadBloodPane {
    pub(super) fn order_zone(&mut self, to: Order) -> Result<(), String> {
        if self.mode() != EditorMode::Pcb {
            return Err("This works on a board".into());
        }
        let sheet = self.sheet()?;
        let Some(&id) = sheet.tools.selection.first().filter(|_| sheet.tools.selection.len() == 1) else {
            return Err("Select one zone first".into());
        };
        let new = order(&sheet.doc.zones()?, id, to)?;
        let Some(&(_, own)) = new.first() else {
            let end = if matches!(to, Order::Raise | Order::Top) { "above" } else { "below" };
            self.message = Some(format!("It is {end} all zones that it overlaps already"));
            return Ok(());
        };
        let changes = new.iter().map(|(id, p)| (*id, "Priority".to_owned(), p.to_string())).collect();
        self.apply(&[Edit::SetProperties { changes }])?;
        let others = match new.len() - 1 {
            0 => String::new(),
            1 => ", 1 other gave way".into(),
            n => format!(", {n} others gave way"),
        };
        self.message = Some(format!("Priority {own}{others}. B fills the zones again"));
        Ok(())
    }
    /// The zone in hand, when nothing else is.
    fn one_zone(&mut self) -> Result<ZoneLine, String> {
        if self.mode() != EditorMode::Pcb {
            return Err("This works on a board".into());
        }
        let sheet = self.sheet()?;
        let one = sheet.tools.selection.first().filter(|_| sheet.tools.selection.len() == 1).copied();
        sheet.doc.zones()?.into_iter().find(|z| Some(z.id) == one).ok_or("Select one zone first".into())
    }
    /// The selected zones that touch, as one zone.
    pub(super) fn merge_zones(&mut self) -> Result<(), String> {
        if self.mode() != EditorMode::Pcb {
            return Err("This works on a board".into());
        }
        let sheet = self.sheet()?;
        let mut ids: Vec<u64> = sheet.doc.zones()?.iter().map(|z| z.id).collect();
        ids.retain(|id| sheet.tools.selection.contains(id));
        if ids.len() < 2 {
            return Err("Select two or more zones first".into());
        }
        let found = sheet.doc.merging(&ids)?;
        let mut why: Vec<&str> = found.left.iter().map(|l| l.1.why()).collect();
        why.sort();
        why.dedup();
        let why = why.join(", ");
        if found.ids.len() < 2 {
            return Err(format!("These zones cannot become one: {why}"));
        }
        let n = found.ids.len();
        self.apply(&[Edit::MergeZones { ids: found.ids }])?;
        let left = if why.is_empty() { String::new() } else { format!("; {} left out ({why})", found.left.len()) };
        self.message = Some(format!("{n} zones are one now{left}. B fills it"));
        Ok(())
    }
    /// Take up drawing a cutout in the selected zone, or another zone with its settings.
    pub(super) fn zone_from(&mut self, cut: bool) -> Result<(), String> {
        let zone = self.one_zone()?;
        let tools = &mut self.sheet()?.tools;
        if let (false, Some(first)) = (zone.layers.contains(&tools.layer), zone.layers.first()) {
            tools.layer = first.clone();
        }
        tools.set_mode(Mode::ZoneFrom { id: zone.id, cut });
        let what = if cut { "cutout" } else { "new zone" };
        self.message = Some(format!("Click the corners of the {what}. A double click or Enter ends it, Backspace takes a corner back"));
        Ok(())
    }
    /// A second one like the selected zone: in its place on the active layer, or beside it when it
    /// is on that layer already.
    pub(super) fn copy_zone(&mut self) -> Result<(), String> {
        let zone = self.one_zone()?;
        let sheet = self.sheet()?;
        let to = sheet.tools.layer.clone();
        let copper = sheet.layers.iter().any(|l| l.copper && l.name == to);
        let layer = (!zone.layers.contains(&to) && (copper || zone.rule)).then_some(to);
        let delta = if layer.is_some() { [0.; 2] } else { [1.; 2] };
        let on = layer.as_ref().map_or("1 mm beside it. For another layer make that one active first".to_string(), |l| format!("on {l}. B fills it"));
        self.apply(&[Edit::CopyZone { id: zone.id, delta, points: None, layer }])?;
        self.message = Some(format!("Zone duplicated {on}"));
        Ok(())
    }
    /// What to say, and whether there is still a zone to go on with.
    pub(super) fn after_zone(&mut self, edits: &[Edit]) {
        let said = match edits {
            [Edit::CutZone { id, .. }] => {
                let Ok(sheet) = self.sheet() else { return };
                if sheet.doc.zones().is_ok_and(|all| all.iter().any(|z| z.id == *id)) {
                    "Zone cut. Draw another cutout, or Esc. B fills it"
                } else {
                    sheet.tools.set_mode(Mode::Select);
                    "The cutout took the whole zone. Undo brings it back"
                }
            }
            [Edit::CopyZone { points: Some(_), .. }] => "Zone added. B fills it",
            _ => return,
        };
        self.message = Some(said.into());
    }
    /// Take the copper out of the selected zones, or of all.
    pub(super) fn unfill(&mut self, all: bool) -> Result<(), String> {
        if self.mode() != EditorMode::Pcb {
            return Err("This works on a board".into());
        }
        let sheet = self.sheet()?;
        let mut zones = sheet.doc.zones()?;
        zones.retain(|z| z.filled && (all || sheet.tools.selection.contains(&z.id)));
        if zones.is_empty() {
            return Err(if all { "No zone is filled" } else { "Select a filled zone first" }.into());
        }
        let held = sheet.tools.selection.clone();
        let n = zones.len();
        self.apply(&[Edit::Unfill { ids: zones.iter().map(|z| z.id).collect() }])?;
        self.sheet()?.tools.selection = held;
        self.message = Some(format!("{n} zone{} emptied. B fills all", if n == 1 { "" } else { "s" }));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{Order, ZoneLine, order};

    fn zone(id: u64, priority: u32, x: f64) -> ZoneLine {
        let outline = vec![vec![[x, 0.], [x + 10., 0.], [x + 10., 10.], [x, 10.]]];
        ZoneLine { id, priority, layers: vec!["F.Cu".into()], outline, rule: false, filled: true }
    }

    #[test]
    fn a_zone_goes_past_those_it_overlaps() {
        // 1 overlaps 2 and 3. 4 is elsewhere, but its number counts when others give way.
        let mut zones = vec![zone(1, 0, 0.), zone(2, 3, 5.), zone(3, 5, 8.), zone(4, 4, 50.)];
        assert_eq!(order(&zones, 1, Order::Raise), Ok(vec![(1, 4)]));
        assert_eq!(order(&zones, 1, Order::Lower), Ok(vec![]));
        // Past 5 nothing is in the way; at 5 three would have to move down.
        assert_eq!(order(&zones, 1, Order::Top), Ok(vec![(1, 6)]));
        zones.push(zone(5, 6, 80.));
        zones.push(zone(6, 7, 80.));
        zones.push(zone(7, 8, 80.));
        zones.push(zone(8, 9, 80.));
        assert_eq!(order(&zones, 1, Order::Top), Ok(vec![(1, 5), (3, 4), (4, 3), (2, 2)]));
        assert_eq!(order(&zones, 3, Order::Lower), Ok(vec![(3, 2)]));
        // Nothing is below 0, so the others go up.
        assert_eq!(order(&zones, 3, Order::Bottom), Ok(vec![(3, 0), (1, 1)]));
        assert_eq!(order(&zones, 2, Order::Lower), Ok(vec![(2, 0), (1, 3)]));
        assert_eq!(order(&zones, 4, Order::Raise).unwrap_err(), "No other zone overlaps this one");
    }
    #[test]
    fn only_zones_on_the_same_layer_count() {
        let mut zones = vec![zone(1, 0, 0.), zone(2, 3, 5.)];
        zones[1].layers = vec!["B.Cu".into()];
        assert!(order(&zones, 1, Order::Raise).is_err());
        zones[1].layers.push("F.Cu".into());
        assert_eq!(order(&zones, 1, Order::Raise), Ok(vec![(1, 4)]));
        zones[1].rule = true;
        assert!(order(&zones, 1, Order::Raise).is_err() && order(&zones, 2, Order::Raise).is_err());
        // One inside the other overlaps too, without their sides meeting.
        zones[1].rule = false;
        zones[1].outline = vec![vec![[2., 2.], [3., 2.], [3., 3.]]];
        assert_eq!(order(&zones, 1, Order::Top), Ok(vec![(1, 4)]));
    }
}
