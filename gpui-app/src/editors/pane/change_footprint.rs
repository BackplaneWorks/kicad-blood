//! Choosing a footprint, for a new part or for those that are there.
use super::*;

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

/// The first few names, and how many more there are.
fn few(names: &[&str]) -> String {
    match names.len() {
        0..=5 => names.join(", "),
        n => format!("{} and {} more", names[..4].join(", "), n - 4),
    }
}

impl KicadBloodPane {
    pub(super) fn selected_footprints(&mut self) -> Result<Vec<u64>, String> {
        if self.mode() != EditorMode::Pcb {
            return Err("This works on boards. On a schematic, change the Footprint field".into());
        }
        let sheet = self.sheet()?;
        let mut ids = sheet.whole_parts();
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
        let files = crate::engine::footprint_files(&folder);
        used.extend(files.iter().map(|f| f.0.clone()).filter(|n| seen.insert(n.clone())));
        self.pictured = super::chosen_footprint::Pictured::of(files);
        used
    }
    pub(super) fn open_change_footprint(&mut self) -> Result<(), String> {
        let ids = self.selected_footprints()?;
        let mut names = vec![];
        for &id in &ids {
            let fields = self.sheet()?.doc.properties(id)?;
            names.extend(fields.into_iter().find(|f| f.0 == "Reference").map(|f| f.1));
        }
        let names = few(&names.iter().map(String::as_str).collect::<Vec<_>>());
        let names = if ids.is_empty() { "parts to choose next".into() } else { names };
        self.ask(Ask::Footprint { names }, "");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::named;

    #[test]
    fn footprints_are_found_by_their_words() {
        let names = ["Capacitor_SMD:C_0603_1608Metric", "Resistor_SMD:R_0603_1608Metric", "Resistor_SMD:R_Array_4x0603", "Resistor_THT:R_Axial"].map(String::from);
        assert_eq!(named(&names, "R_0603"), [&names[1]]);
        assert_eq!(named(&names, "resistor 0603"), [&names[1], &names[2]]);
        assert_eq!(named(&names, "").len(), 4);
    }
}
