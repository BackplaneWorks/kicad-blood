//! What follows the cursor while something is placed, and a part's units one after the other.
use super::*;
use crate::engine::{Unit, placed_units};

impl Sheet {
    /// Draws what the tool in hand would place, when that is not what it was.
    pub(super) fn show_ghost(&mut self) {
        let mut now = self.tools.placed([0.; 2]);
        if let Some(Edit::PlaceSymbol { numbers, .. }) = now.first_mut() {
            *numbers = self.foreseen.as_ref().and_then(|f| f.1.clone());
        }
        if self.ghosted != now {
            // One that cannot be drawn says why once it is placed.
            self.tools.ghost = if now.is_empty() { vec![] } else { self.doc.ghost(&now).unwrap_or_default() };
            self.ghosted = now;
        }
        // What is turned in the hand on a sheet is drawn by the engine, as its letters stay readable.
        let laid = self.tools.on_sheet_twist().map(|t| (self.doc.revision(), t));
        if self.laid != laid {
            let shapes = laid.and_then(|_| self.lay().ok());
            self.tools.laid = laid.map(|l| l.1).zip(shapes);
            self.laid = laid;
        }
    }
    pub(super) fn lay(&mut self) -> Result<Vec<crate::canvas::Item>, String> {
        let mut then = self.tools.turns_in_hand();
        if self.tools.holding() {
            then.insert(0, self.pasting.clone().ok_or("Nothing is pasted")?);
            return self.doc.ghost(&then);
        }
        // They change places in the order in which they were chosen.
        let ids = self.tools.in_order();
        Ok(crate::engine::glimpse_after(&self.doc.copy_out(&ids, [0.; 2])?, false, &then)?.shapes)
    }
}

impl KicadBloodPane {
    /// Before a new symbol is drawn at the cursor: what it will be called, as in KiCad. Read again when a sheet changed.
    pub(super) fn foresee(&mut self) {
        if self.mode() != EditorMode::Schematic {
            return;
        }
        let Ok(sheet) = self.sheet() else { return };
        if !matches!(sheet.tools.mode(), Mode::PlaceSymbol(_)) {
            sheet.foreseen = None;
            return;
        }
        // Nothing waits here for an agent that is busy with the sheet.
        if sheet.doc.turn_now().is_none() {
            return;
        }
        let mut now: Vec<_> = self.open_schematics().map(|s| (s.doc.path().to_owned(), s.doc.revision())).collect();
        now.sort();
        // Another copy of the same sheet has other numbers.
        now.push((format!("{:?}", self.hierarchy.active_path).into(), 0));
        if self.sheet().is_ok_and(|s| s.foreseen.as_ref().is_some_and(|f| f.0 == now)) {
            return;
        }
        // Without them it says `U?` until it is placed.
        let numbers = self.sheets_now().ok().and_then(|all| {
            let taken = all.iter().flat_map(|(_, sheet)| crate::engine::references(sheet)).collect();
            let parts = all.iter().flat_map(|(_, sheet)| crate::engine::part_units(sheet)).collect();
            self.numbers_with_parts(taken, parts)
        });
        if let Ok(sheet) = self.sheet() {
            sheet.foreseen = Some((now, numbers));
        }
    }
    fn missing_units(&mut self, part: &Unit) -> Vec<u32> {
        let sheets = self.sheets_now().unwrap_or_default();
        let placed = placed_units(sheets.iter().map(|s| &s.1), part);
        (1..=part.count).filter(|u| !placed.contains(u)).collect()
    }
    /// After a click placed a symbol: its next unit, or the symbol again.
    pub(super) fn go_on(&mut self, edits: &[Edit], made: &[u64]) -> Result<(), String> {
        let (Some(Edit::PlaceSymbol { .. } | Edit::PlaceUnit { .. }), &[id]) = (edits.first(), made) else { return Ok(()) };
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
        tools.lie_like(&part);
        self.message = Some(format!("Unit {} of {} is next", crate::engine::unit_letter(unit), part.reference));
        Ok(())
    }
}
