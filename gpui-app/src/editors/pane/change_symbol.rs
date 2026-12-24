//! The symbol browser places a new part, or gives the parts selected another symbol.
use super::*;

impl KicadBloodPane {
    fn selected_symbols(&mut self) -> Result<(Vec<u64>, Vec<String>), String> {
        if self.mode() != EditorMode::Schematic {
            return Err("Change Symbol works on schematics. Update PCB then brings the footprints".into());
        }
        let sheet = self.sheet()?;
        let mut ids: Vec<u64> = sheet.tools.selection.iter().copied().chain(sheet.children.iter().map(|c| c.parent)).collect();
        ids.sort_unstable();
        ids.dedup();
        ids.retain(|&id| sheet.doc.kind(id).is_ok_and(|k| k.0 == "symbol"));
        let mut names = vec![];
        for &id in &ids {
            let fields = sheet.doc.properties(id)?;
            let of = |key: &str| fields.iter().find(|f| f.0 == key).map(|f| f.1.clone()).unwrap_or_default();
            // A power symbol goes by its net.
            let name = Some(of("Reference")).filter(|r| !r.starts_with('#')).unwrap_or_else(|| of("Value"));
            if !names.contains(&name) {
                names.push(name);
            }
        }
        if ids.is_empty() { Err("Select a symbol first".into()) } else { Ok((ids, names)) }
    }
    pub(super) fn open_change_symbol(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let (_, names) = self.selected_symbols()?;
        self.open_symbol_browser(false, cx);
        self.symbol_browser.change = Some(match names.len() {
            0..=4 => names.join(", "),
            n => format!("{} and {} more", names[..3].join(", "), n - 3),
        });
        Ok(())
    }
    /// What was chosen in the browser.
    pub(super) fn use_symbol(&mut self, lib_id: String, part: crate::editors::tools::Part) {
        let all_units = !self.symbol_browser.one_unit;
        self.symbol_browser.close();
        self.refocus = true;
        if self.symbol_browser.change.take().is_some() {
            let changed = self.change_symbols(lib_id);
            self.say(changed);
        } else if let Ok(sheet) = self.sheet() {
            sheet.tools.set_mode(Mode::PlaceSymbol(lib_id));
            (sheet.tools.part, sheet.tools.all_units) = (part, all_units);
        }
        self.sync();
    }
    fn change_symbols(&mut self, lib_id: String) -> Result<(), String> {
        let (ids, names) = self.selected_symbols()?;
        self.apply(&[Edit::ChangeSymbol { ids, lib_id: lib_id.clone() }])?;
        // The units of a part on other sheets are in other documents.
        let tree = self.hierarchy.tree.as_ref();
        let here = tree.and_then(|t| t.find_by_path(&self.hierarchy.active_path)).map(|n| n.file.clone());
        let elsewhere = names.iter().filter_map(|name| {
            let other = tree?.resolve_reference(name).into_iter().find(|l| Some(&l.sheet_file) != here.as_ref())?;
            Some(format!("{name} on {}", other.sheet_name))
        });
        let elsewhere: Vec<_> = elsewhere.collect();
        if !elsewhere.is_empty() {
            self.message = Some(format!("Other units still have the old symbol: {}. Change them to {lib_id} too", elsewhere.join(", ")));
        }
        Ok(())
    }
    /// The drawing and pins of the parts selected, or of all, as in their libraries now. On every
    /// sheet, as a sheet keeps one drawing for all parts with the same symbol.
    pub(super) fn update_symbols(&mut self) -> Result<(), String> {
        if self.mode() != EditorMode::Schematic {
            return Err("This works on schematics".into());
        }
        let sheet = self.sheet()?;
        let ids: Vec<u64> = sheet.tools.selection.iter().copied().collect();
        let mut chosen = HashSet::new();
        for id in ids {
            if sheet.doc.kind(id)?.0 == "symbol" {
                chosen.extend(sheet.doc.properties(id)?.into_iter().find(|f| f.0 == "Name").map(|f| f.1));
            }
        }
        let folder = sheet.doc.path().parent().unwrap_or(Path::new(".")).to_owned();
        let sheets = self.sheets_now()?;
        let mut wanted: std::collections::BTreeSet<String> = sheets.iter().flat_map(|s| crate::engine::used(&s.1)).collect();
        wanted.retain(|id| chosen.is_empty() || chosen.contains(id));
        let library = crate::engine::library_symbols(&folder, wanted.iter().map(String::as_str));
        let lost: Vec<&str> = library.iter().filter(|l| l.1.is_err()).map(|l| l.0.as_str()).collect();
        let lost = if lost.is_empty() { String::new() } else { format!(". Not found in any library: {}", lost.join(", ")) };
        let plan: HashMap<PathBuf, Vec<String>> = sheets.into_iter()
            .map(|(file, sheet)| (file, crate::engine::outdated(&sheet, &library).into_iter().collect::<Vec<_>>()))
            .filter(|p| !p.1.is_empty()).collect();
        let names: std::collections::BTreeSet<&str> = plan.values().flatten().map(String::as_str).collect();
        let s = |n: usize| if n == 1 { "" } else { "s" };
        let note = match names.len() {
            0 => format!("Up to date with the libraries: {} symbol{}{lost}", wanted.len(), s(wanted.len())),
            n => format!("Updated {n} symbol{} on {} sheet{}: {}{lost}", s(n), plan.len(), s(plan.len()), names.into_iter().collect::<Vec<_>>().join(", ")),
        };
        let files: Vec<PathBuf> = plan.keys().cloned().collect();
        self.on_sheets(&files, |file, doc| doc.apply(&Edit::UpdateSymbols { lib_ids: plan[file].clone() }).map(|_| ()))?;
        self.message = Some(note);
        Ok(())
    }
}
