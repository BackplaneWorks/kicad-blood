//! Nets led out of a bus, places swapped, and labels and texts changed into one another.
use super::*;
use crate::engine::{Swappable, net_shown};

/// How far from the end of a pin, in mm, still points at it.
const NEAR: f64 = 1.27;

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
        self.schematic_only()?;
        let (sheet, filter) = self.picked()?;
        let (tools, mut pick) = sheet.picking(filter);
        if tools.swap_in_hand(&mut pick) {
            // What cannot change places stays as it is held.
            return sheet.lay().map(|_| ()).inspect_err(|_| sheet.tools.swap_back());
        }
        let ids = self.chosen_items()?;
        self.apply(&[Edit::SwapPlaces { ids }]).map(|_| ())
    }
    /// Asks what the pin under the cursor is to change places with, or its label.
    pub(super) fn ask_swap(&mut self, labels: bool) -> Result<(), String> {
        self.schematic_only()?;
        let sheet = self.sheet()?;
        let at = sheet.view.cursor.ok_or("Point at the end of a pin first")?;
        let pins = sheet.doc.swappable()?;
        let far = |p: &Swappable| (p.at[0] - at[0]).hypot(p.at[1] - at[1]);
        let from = pins.iter().filter(|p| far(p) <= NEAR).min_by(|a, b| far(a).total_cmp(&far(b))).cloned().ok_or("Point at the end of a pin first")?;
        if labels && from.label.is_none() {
            return Err(format!("{} pin {} needs one label on its wire, and no other pin", from.reference, from.number));
        }
        let named = |p: &Swappable| if matches!(p.name.as_str(), "" | "~") { p.number.clone() } else { format!("{} {}", p.number, p.name) };
        let others = pins.into_iter().filter(|p| (p.symbol, &p.number) != (from.symbol, &from.number));
        let mut with: Vec<(String, Swappable)> = if labels {
            others.filter_map(|p| Some((format!("{} · {} pin {}", net_shown(&p.label.as_ref()?.1), p.reference, named(&p)), p))).collect()
        } else {
            others.filter(|p| p.symbol == from.symbol).map(|p| (named(&p), p)).collect()
        };
        with.sort_by_cached_key(|w| (w.1.symbol != from.symbol, crate::editors::library::natural(&w.0)));
        let first = with.first().ok_or(if labels { "No other pin has a label to itself" } else { "The symbol has no other pin" })?.0.clone();
        self.ask(Ask::SwapPin { from, with, labels }, first);
        Ok(())
    }
    pub(super) fn swap_with(&mut self, from: Swappable, with: Vec<(String, Swappable)>, labels: bool, value: &str) -> Result<(), String> {
        // Its number alone will do.
        let to = with.iter().find(|w| w.0 == value).or_else(|| with.iter().find(|w| !labels && w.1.number == value)).ok_or(format!("There is no pin {value} to swap with"))?.1.clone();
        let edit = match (from.label, to.label) {
            (Some(a), Some(b)) if labels => Edit::SwapLabels { rows: vec![vec![a.0, b.0]] },
            _ => Edit::SwapPins { id: from.symbol, pins: [from.number, to.number] },
        };
        self.apply(&[edit]).map(|_| ())
    }
    pub(super) fn swap_unit_labels(&mut self) -> Result<(), String> {
        let ids = self.chosen_items()?;
        if ids.len() < 2 {
            return Err("Select two or more units of one part".into());
        }
        let rows = self.sheet()?.doc.unit_labels(&ids)?;
        self.apply(&[Edit::SwapLabels { rows }]).map(|_| ())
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
