//! Choosing a footprint, for a new part or for those selected, and bringing a board's parts up to
//! their libraries.
use super::*;
use crate::engine::FootprintPlan;

/// The names with every word of `query` in them, in any order. Those that begin with it come first,
/// then those that have all of it after the library's name.
pub(super) fn named<'a>(names: &'a [String], query: &str) -> Vec<&'a String> {
    let query = query.to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    let rank = |name: &&String| {
        let low = name.to_lowercase();
        let own = low.split_once(':').map_or(low.as_str(), |n| n.1);
        words.iter().all(|w| low.contains(w)).then(|| match () {
            _ if own.starts_with(query.trim()) => 0,
            _ if words.iter().all(|w| own.contains(w)) => 1,
            _ => 2,
        })
    };
    let mut found: Vec<_> = names.iter().filter_map(|n| Some((rank(&n)?, n))).collect();
    found.sort_by_key(|f| f.0);
    found.into_iter().map(|f| f.1).collect()
}

fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}
/// The first few names, and how many more there are.
fn few(names: &[&str]) -> String {
    match names.len() {
        0..=5 => names.join(", "),
        n => format!("{} and {} more", names[..4].join(", "), n - 4),
    }
}

/// What an update did, or that there was nothing to do.
fn told(plan: &FootprintPlan) -> String {
    let mut out = vec![];
    let (rounding, real): (Vec<_>, Vec<_>) = plan.lines.iter().partition(|l| l.what == ["rounding"]);
    let names = |lines: &[&crate::engine::FootprintLine]| few(&lines.iter().map(|l| l.reference.as_str()).collect::<Vec<_>>());
    out.push(match real.len() {
        0 if rounding.is_empty() => format!("{} up to date with the libraries", count(plan.parts, "footprint")),
        0 => format!("{} evened out by a few nanometres", count(rounding.len(), "footprint")),
        n => {
            let what: std::collections::BTreeSet<&str> = real.iter().flat_map(|l| l.what.iter().copied()).collect();
            let what = what.into_iter().collect::<Vec<_>>().join(", ");
            format!("Updated {}: {} ({what})", count(n, "footprint"), names(&real))
        }
    });
    if !real.is_empty() && !rounding.is_empty() {
        out.push(format!("{} more by a few nanometres", rounding.len()));
    }
    let moved: Vec<_> = real.iter().filter(|l| l.pads != Default::default()).copied().collect();
    if !moved.is_empty() {
        out.push(format!("Pads moved, came or went on {}. Run DRC", names(&moved)));
    }
    if plan.own_models > 0 {
        out.push(match plan.own_models {
            1 => "1 keeps its own 3D model. Select it to take the library's".into(),
            n => format!("{n} keep their own 3D models. Select them to take the library's"),
        });
    }
    let left: Vec<&str> = plan.skipped.values().flatten().map(String::as_str).collect();
    if let Some(why) = plan.skipped.keys().next() {
        let why = why.rsplit(": ").next().unwrap_or(why);
        let why = if plan.skipped.keys().all(|k| k.ends_with(why)) { why } else { "not readable or not in any library" };
        out.push(format!("Left as they are, {why}: {}", few(&left)));
    }
    out.join(". ")
}

impl KicadBloodPane {
    fn selected_footprints(&mut self) -> Result<Vec<u64>, String> {
        if self.mode() != EditorMode::Pcb {
            return Err("This works on boards. On a schematic, change the Footprint field".into());
        }
        let sheet = self.sheet()?;
        let mut ids: Vec<u64> = sheet.tools.selection.iter().copied().chain(sheet.children.iter().map(|c| c.parent)).collect();
        ids.sort_unstable();
        ids.dedup();
        ids.retain(|&id| sheet.doc.kind(id).is_ok_and(|k| k.0 == "footprint"));
        Ok(ids)
    }
    /// Every footprint there is: those on the board, the project's own, then KiCad's.
    pub(super) fn footprints(&mut self) -> Vec<String> {
        let Ok(sheet) = self.sheet() else { return vec![] };
        let folder = sheet.doc.path().parent().unwrap_or(Path::new(".")).to_owned();
        let mut used: Vec<String> = vec![];
        let mut ids: Vec<u64> = sheet.scene.items().iter().map(|i| i.id).collect();
        ids.sort_unstable();
        ids.dedup();
        for id in ids {
            if sheet.doc.kind(id).is_ok_and(|k| k.0 == "footprint") {
                let fields = sheet.doc.properties(id).unwrap_or_default();
                used.extend(fields.into_iter().find(|f| f.0 == "Name").map(|f| f.1));
            }
        }
        used.sort();
        used.dedup();
        let mut seen: HashSet<String> = used.iter().cloned().collect();
        used.extend(crate::engine::library_footprints(&folder).into_iter().filter(|n| seen.insert(n.clone())));
        used
    }
    pub(super) fn open_change_footprint(&mut self) -> Result<(), String> {
        let ids = self.selected_footprints()?;
        if ids.is_empty() {
            return Err("Select a footprint first".into());
        }
        let mut names = vec![];
        for &id in &ids {
            let fields = self.sheet()?.doc.properties(id)?;
            names.extend(fields.into_iter().find(|f| f.0 == "Reference").map(|f| f.1));
        }
        let names = few(&names.iter().map(String::as_str).collect::<Vec<_>>());
        self.ask(Ask::Footprint { ids, names }, "");
        Ok(())
    }
    pub(super) fn change_footprints(&mut self, ids: Vec<u64>, lib_id: String) -> Result<(), String> {
        let n = ids.len();
        self.apply(&[Edit::ChangeFootprint { ids, lib_id: lib_id.clone() }])?;
        self.message = Some(format!("{} now {lib_id}. Give the symbol this footprint too, or Update PCB brings the old one back", if n == 1 { "The part is".into() } else { format!("{n} parts are") }));
        Ok(())
    }
    /// The pads and drawing of the parts selected, or of all, as in their libraries now.
    pub(super) fn update_footprints(&mut self) -> Result<(), String> {
        let ids = self.selected_footprints()?;
        let plan = self.sheet()?.doc.plan_footprints(&ids)?;
        if !plan.lines.is_empty() {
            self.apply(&[Edit::UpdateFootprints { ids }])?;
        }
        self.message = Some(told(&plan));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{FootprintPlan, named, told};
    use crate::engine::{FootprintLine, PadChanges};

    #[test]
    fn footprints_are_found_by_their_words() {
        let names = ["Capacitor_SMD:C_0603_1608Metric", "Resistor_SMD:R_0603_1608Metric", "Resistor_SMD:R_Array_4x0603", "Resistor_THT:R_Axial"].map(String::from);
        assert_eq!(named(&names, "R_0603"), [&names[1]]);
        assert_eq!(named(&names, "resistor 0603"), [&names[1], &names[2]]);
        assert_eq!(named(&names, "").len(), 4);
    }

    #[test]
    fn an_update_says_what_it_did() {
        let line = |r: &str, what: &[&'static str], moved| FootprintLine {
            id: 1, reference: r.into(), footprint: "L:F".into(), pads: PadChanges { moved, ..Default::default() }, what: what.to_vec(),
        };
        let mut plan = FootprintPlan::default();
        plan.parts = 9;
        assert_eq!(told(&plan), "9 footprints up to date with the libraries");
        plan.lines = vec![line("U1", &["drawing", "pads"], 2), line("R1", &["rounding"], 0), line("U2", &["drawing"], 0)];
        plan.own_models = 1;
        plan.skipped.insert("X:Y: not in any library".into(), vec!["J1".into()]);
        assert_eq!(
            told(&plan),
            "Updated 2 footprints: U1, U2 (drawing, pads). 1 more by a few nanometres. Pads moved, came or went on U1. Run DRC. \
             1 keeps its own 3D model. Select it to take the library's. Left as they are, not in any library: J1"
        );
    }
}
