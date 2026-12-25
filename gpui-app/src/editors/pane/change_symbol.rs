//! The symbol browser places a new part, or gives the parts selected another symbol.
use super::*;

impl KicadBloodPane {
    fn selected_symbols(&mut self) -> Result<Vec<String>, String> {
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
        if ids.is_empty() { Err("Select a symbol first".into()) } else { Ok(names) }
    }
    pub(super) fn open_change_symbol(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let names = self.selected_symbols()?;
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
            let asked = self.open_symbols(Some(lib_id));
            self.say(asked);
        } else if let Ok(sheet) = self.sheet() {
            sheet.tools.set_mode(Mode::PlaceSymbol(lib_id));
            (sheet.tools.part, sheet.tools.all_units) = (part, all_units);
        }
        self.sync();
    }
}
