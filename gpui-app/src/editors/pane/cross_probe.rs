//! From a part or net on the board to where it is in the schematic, and back.
use super::*;
use crate::editors::schematic_hierarchy::SymbolInstanceLocation;

/// How much is shown around what was gone to, at the least, in mm.
const ROOM: f64 = 60.;

/// What to go to in the other editor.
enum Target {
    Parts(Vec<String>),
    Net(String),
}

/// What is there with enough around them to see where they are.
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
        self.references(ids)
    }
    fn references(&mut self, ids: Vec<u64>) -> Vec<String> {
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
    fn chosen_net(&mut self) -> Option<String> {
        let ids: Vec<u64> = self.tools.selection.iter().copied().collect();
        let nets = ids.into_iter().filter_map(|id| self.doc.properties(id).ok()?.into_iter().find(|p| p.0 == "Net"));
        nets.map(|p| p.1).find(|n| !n.is_empty())
    }
    /// The net stands out, all of it in view. False when there is nothing of it here.
    pub(super) fn go_to_net(&mut self, net: &str) -> Result<bool, String> {
        if self.doc.net_items(net)?.is_empty() {
            return Ok(false);
        }
        self.highlight(Some(net))?;
        if let Some(bounds) = self.scene.lit_bounds() {
            self.view.fit(around(bounds));
        }
        Ok(true)
    }
    pub(super) fn go_to(&mut self, parts: Vec<Address>) -> Result<(), String> {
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
    /// The parts selected, or else the net of what is selected, or else the net that stands out.
    fn chosen(&mut self, mode: EditorMode) -> Result<Target, String> {
        let sheet = self.sheets.get_mut(&mode).ok_or("Open a board or schematic first")?;
        let parts = sheet.chosen_parts();
        if !parts.is_empty() {
            return Ok(Target::Parts(parts));
        }
        let net = sheet.chosen_net().or_else(|| self.ui.layers.highlighted_net.clone().filter(|n| !n.is_empty()));
        net.map(Target::Net).ok_or_else(|| "Select a part or a wire first".into())
    }
    fn probe_board(&mut self) -> Result<Option<String>, String> {
        let target = self.chosen(EditorMode::Schematic)?;
        self.bring_board()?;
        let board = self.sheets.get_mut(&EditorMode::Pcb).ok_or("Open the board first")?;
        let parts = match target {
            Target::Parts(parts) => parts,
            Target::Net(net) if board.go_to_net(&net)? => {
                self.ui.layers.highlighted_net = Some(net);
                return Ok(None);
            }
            Target::Net(net) => return Err(format!("Not on the board: {net}")),
        };
        let (on, off): (Vec<_>, Vec<_>) = parts.into_iter().partition(|p| board.doc.find(p).is_ok());
        let missing = (!off.is_empty()).then(|| format!("Not on the board, or there more than once: {}", off.join(", ")));
        if on.is_empty() {
            return Err(missing.unwrap_or_default());
        }
        board.go_to(on.into_iter().map(Address::Name).collect())?;
        Ok(missing)
    }
    fn probe_schematic(&mut self) -> Result<Option<String>, String> {
        let target = self.chosen(EditorMode::Pcb)?;
        if self.hierarchy.tree.is_none() {
            let board = self.sheets.get(&EditorMode::Pcb).ok_or("Open the board first")?.doc.path().to_owned();
            let root = [Some(board.clone()), only_project(&board)].into_iter().flatten().map(|p| p.with_extension("kicad_sch"));
            let root = root.into_iter().find(|p| p.is_file()).ok_or("This board has no schematic beside it")?;
            self.hierarchy.load_root(&root)?;
        }
        let parts = match target {
            Target::Parts(parts) => parts,
            Target::Net(net) => return self.probe_net(net).map(|()| None),
        };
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
    /// A copy of the sheet that was on screen has the same items, with other nets.
    pub(super) fn show_active_copy(&mut self) -> Result<(), String> {
        let copy = self.hierarchy.active_node().map(|n| n.file.clone()).zip(self.hierarchy.active_instance());
        if let (Some(sheet), Some((file, (project, path)))) = (self.sheets.get_mut(&EditorMode::Schematic), copy)
            && is_file(&file, sheet.doc.path())
            && sheet.doc.show_copy(&project, &path)?
        {
            sheet.refresh()?;
        }
        Ok(())
    }
    /// The sheet on screen if the net is on it, or else that of the first part on the net.
    fn probe_net(&mut self, net: String) -> Result<(), String> {
        self.show_active_copy()?;
        let here = self.sheets.get_mut(&EditorMode::Schematic).map(|s| s.go_to_net(&net)).transpose()?;
        if here != Some(true) {
            let board = self.sheets.get_mut(&EditorMode::Pcb).ok_or("Open the board first")?;
            let on = board.doc.net_items(&net)?;
            let parts = board.references(on);
            let tree = self.hierarchy.tree.as_ref().ok_or("This board has no schematic beside it")?;
            let place = parts.iter().find_map(|p| tree.resolve_reference(p).into_iter().next());
            let place = place.ok_or_else(|| format!("No part on {net} is in the saved schematic"))?;
            self.activate_schematic_sync(&place.sheet_file, Some(&place.instance_path))?;
            self.show_active_copy()?;
            let sheet = self.sheets.get_mut(&EditorMode::Schematic).ok_or("Open the schematic first")?;
            if !sheet.go_to_net(&net)? {
                return Err(format!("{} has no net {net}: the board is not up to date with the schematic", place.sheet_name));
            }
        }
        self.ui.layers.highlighted_net = Some(net);
        Ok(())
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
