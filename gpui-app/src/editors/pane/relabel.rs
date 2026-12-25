//! Nets led out of a bus, places swapped, and labels and texts changed into one another.
use super::*;
use crate::engine::{PinSpot, Swappable, is_piece, net_shown};

/// How far from the end of a pin, in mm, still points at it.
const NEAR: f64 = 1.27;

/// The pins, or their labels, in each other's place: the first gets what the second has, and so on.
fn swap_edit(pins: &[Swappable], labels: bool) -> Result<Edit, String> {
    if labels {
        let mut row = pins.iter().map(|p| p.label.as_ref().map(|l| l.0)).collect::<Option<Vec<u64>>>().ok_or("Each pin selected needs one label on its wire, and no other pin")?;
        // An edit of labels hands each name on to the next in the row.
        row.reverse();
        return Ok(Edit::SwapLabels { rows: vec![row] });
    }
    if pins.iter().any(|p| p.symbol != pins[0].symbol) {
        return Err("Select only pins of one symbol".into());
    }
    Ok(Edit::SwapPins { id: pins[0].symbol, pins: pins.iter().map(|p| p.number.clone()).collect() })
}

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
        let chosen = self.pins_chosen()?;
        if chosen.len() > 1 {
            return self.apply(&[swap_edit(&chosen, labels)?]).map(|_| ());
        }
        let sheet = self.sheet()?;
        let at = sheet.view.cursor.unwrap_or([f64::MAX; 2]);
        let pins = sheet.doc.swappable()?;
        let far = |p: &Swappable| (p.at[0] - at[0]).hypot(p.at[1] - at[1]);
        let from = match chosen.into_iter().next() {
            Some(one) => one,
            None => pins.iter().filter(|p| far(p) <= NEAR).min_by(|a, b| far(a).total_cmp(&far(b))).cloned().ok_or("Select two pins, or point at the end of one")?,
        };
        if labels && from.label.is_none() {
            return Err(format!("{} pin {} needs one label on its wire, and no other pin", from.reference, from.number));
        }
        let named = |p: &Swappable| if matches!(p.name.as_str(), "" | "~") { p.number.clone() } else { format!("{} {}", p.number, p.name) };
        let others = pins.iter().cloned().filter(|p| (p.symbol, &p.number) != (from.symbol, &from.number));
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
            _ => Edit::SwapPins { id: from.symbol, pins: vec![from.number, to.number] },
        };
        self.apply(&[edit]).map(|_| ())
    }
    /// The pins of symbols that are selected, first chosen first.
    fn pins_chosen(&mut self) -> Result<Vec<Swappable>, String> {
        let sheet = self.sheet()?;
        let ids: Vec<u64> = sheet.tools.in_order().into_iter().filter(|id| is_piece(*id)).collect();
        if ids.is_empty() {
            return Ok(vec![]);
        }
        let all = sheet.doc.swappable()?;
        Ok(ids.iter().filter_map(|id| all.iter().find(|p| p.id == Some(*id)).cloned()).collect())
    }
    /// A wire, a cross or a label on each of the pins selected, or on the one under the cursor.
    pub(super) fn put_on_pins(&mut self, what: Helper) -> Result<(), String> {
        self.schematic_only()?;
        let (sheet, filter) = self.picked()?;
        let mut ids: Vec<u64> = sheet.tools.in_order().into_iter().filter(|id| is_piece(*id)).collect();
        if let (true, Some(at)) = (ids.is_empty(), sheet.view.cursor) {
            let (_, mut pick) = sheet.picking(filter);
            ids.extend(pick.hit(at).filter(|id| is_piece(*id)));
        }
        let pins = sheet.doc.swappable()?;
        let sheets = sheet.doc.sheet_pin_spots()?;
        let spot = |id: &u64| pins.iter().find(|p| p.id == Some(*id)).map(|p| p.spot.clone()).or_else(|| sheets.iter().find(|s| s.0 == *id).map(|s| s.1.clone()));
        let spots: Vec<PinSpot> = ids.iter().filter_map(spot).collect();
        if spots.is_empty() {
            return Err("Select one or more pins, or point at one".into());
        }
        let what = match what {
            Helper::Wires => {
                let step = if sheet.tools.grid > 0. { sheet.tools.grid } else { 1.27 };
                sheet.tools.lead(spots, step);
                self.message = Some("Click where the wires are to end. Esc draws none".into());
                return Ok(());
            }
            Helper::NoConnects => PutOn::NoConnects,
            Helper::Labels(kind) => PutOn::Labels(kind),
        };
        self.apply(&[Edit::PutOn { spots, what }]).map(|_| ())
    }
    /// Delete with nothing but pins of sheets selected takes those, not the sheets. False when it is not so.
    pub(super) fn drop_sheet_pins(&mut self) -> Result<bool, String> {
        if self.mode() != EditorMode::Schematic {
            return Ok(false);
        }
        let sheet = self.sheet()?;
        let ids: Vec<u64> = sheet.tools.selection.iter().copied().collect();
        let mut by: std::collections::BTreeMap<u64, Vec<String>> = Default::default();
        for id in &ids {
            if !is_piece(*id) || sheet.doc.kind(*id)?.0 != "sheet_pin" {
                return Ok(false);
            }
            let name = sheet.doc.pin_name(*id)?;
            by.entry(sheet.doc.owner(*id)?).or_default().push(name);
        }
        let edits: Vec<Edit> = by.into_iter().map(|(id, names)| Edit::DropPins { id, names }).collect();
        self.apply(&edits)?;
        Ok(!ids.is_empty())
    }
    /// What the pins selected are, for the line below.
    pub(super) fn say_pins(&mut self) {
        if self.mode() != EditorMode::Schematic {
            return;
        }
        let Ok(pins) = self.pins_chosen() else { return };
        self.message = match &pins[..] {
            [] => return,
            [p] => Some(format!("Pin {} of {}{}, {}", p.number, p.reference, if matches!(p.name.as_str(), "" | "~") { String::new() } else { format!(" ({})", p.name) }, p.kind.replace('_', " "))),
            all => Some(format!("{} pins: {}", all.len(), all.iter().take(8).map(|p| format!("{}.{}", p.reference, p.number)).collect::<Vec<_>>().join(", ") + if all.len() > 8 { ", …" } else { "" })),
        };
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
