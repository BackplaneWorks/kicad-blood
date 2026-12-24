//! What follows the cursor while something is placed, and a part's units one after the other.
use super::*;
use crate::engine::{Unit, placed_units};

impl Sheet {
    /// Draws what the tool in hand would place, when that is not what it was.
    pub(super) fn show_ghost(&mut self) {
        let now = self.tools.placing([0.; 2]);
        if self.ghosted != now {
            // One that cannot be drawn says why once it is placed.
            self.tools.ghost = now.as_ref().and_then(|edit| self.doc.ghost(edit).ok()).unwrap_or_default();
            self.ghosted = now;
        }
    }
}

impl KicadBloodPane {
    fn missing_units(&mut self, part: &Unit) -> Vec<u32> {
        let sheets = self.sheets_now().unwrap_or_default();
        let placed = placed_units(sheets.iter().map(|s| &s.1), part);
        (1..=part.count).filter(|u| !placed.contains(u)).collect()
    }
    /// After a click placed a symbol: its next unit, or the symbol again.
    pub(super) fn go_on(&mut self, edits: &[Edit], made: &[u64]) -> Result<(), String> {
        let (Some(Edit::PlaceSymbol { .. } | Edit::PlaceUnit { .. }), &[id]) = (edits.last(), made) else { return Ok(()) };
        let sheet = self.sheet()?;
        let then = match sheet.tools.mode() {
            Mode::PlaceSymbol(lib_id) => Some((lib_id.clone(), sheet.tools.part.clone())),
            Mode::PlaceUnit { then, .. } => then.clone(),
            _ => return Ok(()),
        };
        let part = sheet.doc.unit_of(id)?;
        let next = if sheet.tools.all_units && part.count > 1 { self.missing_units(&part).into_iter().find(|u| *u > part.unit) } else { None };
        let tools = &mut self.sheet()?.tools;
        match (next, then) {
            (Some(unit), then) => tools.set_mode(Mode::PlaceUnit { like: id, unit, then }),
            (None, Some((lib_id, part))) => {
                tools.set_mode(Mode::PlaceSymbol(lib_id));
                tools.part = part;
            }
            (None, None) => tools.set_mode(Mode::Select),
        }
        self.message = next.map(|u| format!("Unit {} of {} is next. Esc leaves it out", crate::engine::unit_letter(u), part.reference));
        Ok(())
    }
    /// The first unit that the project has not got of the part selected.
    pub(super) fn place_next_unit(&mut self) -> Result<(), String> {
        let sheet = self.sheet()?;
        let one = sheet.tools.selection.iter().copied().collect::<Vec<_>>();
        let &[id] = &one[..] else { return Err("Select one symbol to place its next unit".into()) };
        let part = sheet.doc.unit_of(id)?;
        if part.count < 2 {
            return Err(format!("{} has only one unit", part.reference));
        }
        let unit = *self.missing_units(&part).first().ok_or(format!("All units of {} are placed", part.reference))?;
        let tools = &mut self.sheet()?.tools;
        tools.set_mode(Mode::PlaceUnit { like: id, unit, then: None });
        tools.angle = part.angle;
        self.message = Some(format!("Unit {} of {} is next", crate::engine::unit_letter(unit), part.reference));
        Ok(())
    }
}
