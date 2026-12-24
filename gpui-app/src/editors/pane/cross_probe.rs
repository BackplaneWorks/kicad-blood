//! From a part on the board to its symbols, and back.
use super::*;
use crate::editors::schematic_hierarchy::SymbolInstanceLocation;

/// How much is shown around what was gone to, at the least, in mm.
const ROOM: f64 = 60.;

/// The parts with enough around them to see where they are.
fn around([x, y, r, b]: Rect) -> Rect {
    let grow = |a: f64, b: f64| ((ROOM - (b - a)) / 2.).max((b - a) * 0.25);
    let (w, h) = (grow(x, r), grow(y, b));
    [x - w, y - h, r + w, b + h]
}

/// The copy of a sheet to go to: the one on screen if any of the parts is on it, or else the first.
fn sheet_of(found: &[SymbolInstanceLocation], here: &str) -> Option<(PathBuf, String, Vec<String>)> {
    let first = found.iter().find(|l| l.instance_path == here).or(found.first())?;
    let on = found.iter().filter(|l| l.instance_path == first.instance_path);
    Some((first.sheet_file.clone(), first.instance_path.clone(), on.map(|l| l.symbol_uuid.clone()).collect()))
}

impl Sheet {
    /// The references of the parts selected, also of those with only a pad or pin selected.
    fn chosen_parts(&mut self) -> Vec<String> {
        let mut ids: Vec<u64> = self.tools.selection.iter().copied().collect();
        ids.extend(self.children.iter().map(|c| c.parent));
        let mut out = vec![];
        for id in ids {
            if !self.doc.kind(id).is_ok_and(|k| k.0 == "footprint" || k.0 == "symbol") {
                continue;
            }
            let name = self.doc.properties(id).ok().and_then(|p| p.into_iter().find(|f| f.0 == "Reference")).map(|f| f.1);
            if let Some(name) = name.filter(|n| !n.is_empty() && !n.starts_with('#') && !out.contains(n)) {
                out.push(name);
            }
        }
        out
    }
    fn go_to(&mut self, parts: Vec<Address>) -> Result<(), String> {
        self.select(parts)?;
        self.scene.selected = self.tools.selection.iter().copied().collect();
        if let Some(bounds) = self.scene.selection_bounds() {
            self.view.fit(around(bounds));
        }
        Ok(())
    }
}

impl KicadBloodPane {
    pub(super) fn cross_probe(&mut self, cx: &mut Context<Self>) {
        let done = match self.mode() {
            EditorMode::Pcb => self.probe_schematic().map(|note| (EditorMode::Schematic, note)),
            EditorMode::Schematic => self.probe_board().map(|note| (EditorMode::Pcb, note)),
            _ => Err("Select a part on the board or in the schematic first".into()),
        };
        match done {
            Ok((mode, note)) => {
                self.enter(mode, cx);
                self.message = note;
            }
            Err(why) => self.message = Some(why),
        }
    }
    fn chosen(&mut self, mode: EditorMode) -> Result<Vec<String>, String> {
        let parts = self.sheets.get_mut(&mode).ok_or("Open a board or schematic first")?.chosen_parts();
        if parts.is_empty() { Err("Select a part first".into()) } else { Ok(parts) }
    }
    fn probe_board(&mut self) -> Result<Option<String>, String> {
        let parts = self.chosen(EditorMode::Schematic)?;
        self.bring_board()?;
        let board = self.sheets.get_mut(&EditorMode::Pcb).ok_or("Open the board first")?;
        let (on, off): (Vec<_>, Vec<_>) = parts.into_iter().partition(|p| board.doc.find(p).is_ok());
        let missing = (!off.is_empty()).then(|| format!("Not on the board, or there more than once: {}", off.join(", ")));
        if on.is_empty() {
            return Err(missing.unwrap_or_default());
        }
        board.go_to(on.into_iter().map(Address::Name).collect())?;
        Ok(missing)
    }
    fn probe_schematic(&mut self) -> Result<Option<String>, String> {
        let parts = self.chosen(EditorMode::Pcb)?;
        if self.hierarchy.tree.is_none() {
            let board = self.sheets.get(&EditorMode::Pcb).ok_or("Open the board first")?.doc.path().to_owned();
            let root = [Some(board.clone()), only_project(&board)].into_iter().flatten().map(|p| p.with_extension("kicad_sch"));
            let root = root.into_iter().find(|p| p.is_file()).ok_or("This board has no schematic beside it")?;
            self.hierarchy.load_root(&root)?;
        }
        let tree = self.hierarchy.tree.as_ref().ok_or("This board has no schematic beside it")?;
        let found: Vec<_> = parts.iter().map(|p| (p, tree.resolve_reference(p))).collect();
        let nowhere: Vec<_> = found.iter().filter(|f| f.1.is_empty()).map(|f| f.0.as_str()).collect();
        let places: Vec<_> = found.iter().flat_map(|f| f.1.iter().cloned()).collect();
        let Some((file, copy, symbols)) = sheet_of(&places, &self.hierarchy.active_path) else {
            return Err(format!("Not in the saved schematic: {}", nowhere.join(", ")));
        };
        let elsewhere = found.iter().filter(|f| !f.1.is_empty() && !f.1.iter().any(|l| l.instance_path == copy)).map(|f| f.0.as_str());
        let elsewhere: Vec<_> = elsewhere.collect();
        let mut notes = vec![];
        if !nowhere.is_empty() {
            notes.push(format!("Not in the saved schematic: {}", nowhere.join(", ")));
        }
        if !elsewhere.is_empty() {
            notes.push(format!("On other sheets: {}", elsewhere.join(", ")));
        }
        self.activate_schematic_sync(&file, Some(&copy))?;
        let sheet = self.sheets.get_mut(&EditorMode::Schematic).ok_or("Open the schematic first")?;
        sheet.go_to(symbols.into_iter().map(Address::Name).collect())?;
        Ok((!notes.is_empty()).then(|| notes.join(". ")))
    }
}

#[cfg(test)]
mod tests {
    use super::{SymbolInstanceLocation, around, sheet_of};

    #[test]
    fn a_small_part_keeps_room_and_a_large_one_grows() {
        assert_eq!(around([10., 10., 12., 11.]), [-19., -19.5, 41., 40.5]);
        assert_eq!(around([0., 0., 200., 100.]), [-50., -25., 250., 125.]);
    }
    #[test]
    fn the_copy_on_screen_is_preferred() {
        let at = |copy: &str, id: &str| SymbolInstanceLocation {
            reference: "U1".into(),
            symbol_uuid: id.into(),
            sheet_file: "a.kicad_sch".into(),
            instance_path: copy.into(),
            sheet_name: String::new(),
            unit: 1,
        };
        let all = [at("/1", "a"), at("/2", "b"), at("/2", "c")];
        assert_eq!(sheet_of(&all, "/2").unwrap().2, ["b", "c"]);
        assert_eq!(sheet_of(&all, "/9").unwrap().1, "/1");
        assert!(sheet_of(&[], "/").is_none());
    }
}
