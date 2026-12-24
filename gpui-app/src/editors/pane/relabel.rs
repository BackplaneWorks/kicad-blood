//! Nets led out of a bus, places swapped, and labels and texts changed into one another.
use super::*;

impl KicadBloodPane {
    fn chosen_items(&mut self) -> Result<Vec<u64>, String> {
        self.schematic_only()?;
        let (sheet, filter) = self.picked()?;
        let (tools, mut pick) = sheet.picking(filter);
        tools.chosen(&mut pick);
        Ok(tools.in_order())
    }
    /// Asks which net of the bus selected, or under the cursor, is to be led out of it.
    pub(super) fn ask_unfold(&mut self) -> Result<(), String> {
        let ids = self.chosen_items()?;
        let sheet = self.sheet()?;
        let near = sheet.view.cursor.map_or([0.; 2], |c| sheet.view.snap(c));
        let bus = match ids[..] {
            [id] => id,
            _ => return Err("Select one bus, or point at it, to lead a net out of it".into()),
        };
        let (at, nets) = sheet.doc.bus_nets(bus, near)?;
        let first = nets.first().cloned().unwrap_or_default();
        self.ask(Ask::Unfold { at, nets }, first);
        Ok(())
    }
    pub(super) fn swap_places(&mut self) -> Result<(), String> {
        let ids = self.chosen_items()?;
        self.apply(&[Edit::SwapPlaces { ids }]).map(|_| ())
    }
    pub(super) fn change_texts(&mut self, to: Becomes) -> Result<(), String> {
        let ids = self.chosen_items()?;
        if ids.is_empty() {
            return Err("Select a label or text, or point at one, to change it".into());
        }
        let grid = self.sheet()?.tools.grid;
        self.apply(&[Edit::ChangeText { ids, to, grid }]).map(|_| ())
    }
}
