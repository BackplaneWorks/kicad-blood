//! Break Track, corners rounded, cut or drawn on until they meet, and drawn areas put together.
use super::*;
use crate::editors::tools::{Corner, Form, Keepout, Mend, Together, ZoneSpec};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    Break,
    /// Wires only: the halves are no longer joined.
    Slice,
    Corner(Corner),
    Together(Together),
    Convert(To),
    Mend(Mend),
    /// What is converted stays, or no longer does.
    Keep,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum To {
    Polygon,
    /// With the line width of what it is made from, not filled.
    Outline,
    Zone,
    RuleArea,
    Lines,
    Tracks,
    Arc,
}
/// What it was last given, in mm.
#[derive(Clone, Copy)]
pub struct Last {
    pub fillet: f64,
    pub chamfer: f64,
    pub dogbone: f64,
    pub keep: bool,
    pub simplify: f64,
    pub heal: f64,
}
impl Default for Last {
    fn default() -> Self {
        Self { fillet: 1., chamfer: 1., dogbone: 1., keep: false, simplify: 0.1, heal: 0.5 }
    }
}
/// What the prompt line asks for.
pub fn mend_asks(how: Mend) -> &'static str {
    match how {
        Mend::Simplify { .. } => "Take out corners this near to the line without them",
        Mend::Heal { .. } => "Join ends less than this apart",
    }
}
/// What the prompt line asks for.
pub fn asks(corner: Corner) -> &'static str {
    match corner {
        Corner::Fillet { .. } => "Fillet radius",
        Corner::Chamfer { .. } => "Chamfer setback",
        _ => "Dogbone radius",
    }
}

impl KicadBloodPane {
    pub(super) fn reshape(&mut self, act: Act) -> Result<(), String> {
        if self.mode() == EditorMode::Schematic && matches!(act, Act::Break | Act::Slice) {
            return self.part_wires(act == Act::Slice);
        }
        if act == Act::Slice {
            return Err("Only wires of a schematic can be sliced".into());
        }
        if self.mode() != EditorMode::Pcb {
            return Err("This works on a board".into());
        }
        let mils = self.ui.status_bar.use_mils;
        let last = self.corners;
        if act == Act::Keep {
            self.corners.keep = !last.keep;
            self.message = Some(if last.keep { "Converting replaces the originals" } else { "Converting keeps the originals from now on" }.into());
            return Ok(());
        }
        let sheet = self.sheet()?;
        if act != Act::Break && sheet.tools.selection.is_empty() {
            return Err(if matches!(act, Act::Together(_)) { "Select two or more outlines, rectangles or circles first" } else if matches!(act, Act::Convert(_)) { "Select what to convert first" } else { "Select the lines or tracks first" }.into());
        }
        match act {
            Act::Keep | Act::Slice => {}
            Act::Break => return self.break_track(),
            Act::Mend(how) => {
                let mm = match how {
                    Mend::Simplify { .. } => last.simplify,
                    Mend::Heal { .. } => last.heal,
                };
                self.ask(Ask::Mend(how), tool_options::shown(mm, mils));
            }
            Act::Convert(to) => return self.convert(to),
            Act::Corner(Corner::Extend) => return self.cut_corners(Corner::Extend),
            Act::Corner(corner) => {
                let mm = match corner {
                    Corner::Fillet { .. } => last.fillet,
                    Corner::Chamfer { .. } => last.chamfer,
                    _ => last.dogbone,
                };
                self.ask(Ask::Corner(corner), tool_options::shown(mm, mils));
            }
            Act::Together(how) => {
                let ids: Vec<u64> = sheet.tools.selection.iter().copied().collect();
                self.apply(&[Edit::PutTogether { ids, how }])?;
                self.message = Some(match how {
                    Together::Merge => "Outlines merged",
                    Together::Subtract => "The others were taken out of the largest",
                    Together::Intersect => "What they had in common is left",
                }.into());
            }
        }
        Ok(())
    }
    /// The selection as something else, on the active layer.
    fn convert(&mut self, to: To) -> Result<(), String> {
        let keep = self.corners.keep;
        let tools = &mut self.sheet()?.tools;
        let (layer, ids) = (tools.layer.clone(), tools.selection.iter().copied().collect());
        let form = match to {
            To::Polygon => Form::Polygon { line: false, width: None },
            To::Outline => Form::Polygon { line: true, width: None },
            To::Zone => Form::Zone { spec: ZoneSpec { keepout: None, ..tools.zone.clone() } },
            To::RuleArea => Form::Zone { spec: ZoneSpec { keepout: Some(tools.zone.keepout.clone().unwrap_or_else(Keepout::default)), ..tools.zone.clone() } },
            To::Lines => Form::Lines,
            To::Tracks => Form::Tracks,
            To::Arc => Form::Arc,
        };
        let net = tools.zone.net.clone();
        let n = self.apply(&[Edit::Convert { ids, to: form, layer: layer.clone(), keep, around: None }])?.len();
        let s = if n == 1 { "" } else { "s" };
        let inside = matches!(to, To::Polygon | To::Outline) && self.holds_a_part();
        self.message = Some(match to {
            _ if inside => format!("Polygons on {layer}, in the footprint"),
            To::Polygon | To::Outline => format!("{n} polygon{s} on {layer}"),
            To::Zone if net.is_empty() => format!("{n} zone{s} without a net on {layer}. Choose the net in the properties, then B fills"),
            To::Zone => format!("{n} zone{s} of {net} on {layer}. B fills"),
            To::RuleArea => format!("{n} rule area{s} on {layer}"),
            To::Lines => format!("{n} line{s} on {layer}"),
            To::Tracks => format!("{n} track{s} on {layer}"),
            To::Arc => "Arc added. Drag its middle to bend it".into(),
        });
        Ok(())
    }
    /// A length as typed, in mm. A bare number is in the units shown.
    fn typed(&self, value: &str) -> Result<f64, String> {
        match value.trim().parse::<f64>() {
            Ok(n) if self.ui.status_bar.use_mils => Ok(n * 0.0254),
            Ok(n) => Ok(n),
            _ => crate::engine::length(value),
        }
    }
    /// The length typed for fewer corners, or ends that meet.
    pub(super) fn mend_answer(&mut self, how: Mend, value: &str) -> Result<(), String> {
        let mm = self.typed(value)?;
        let last = &mut self.corners;
        let how = match how {
            Mend::Simplify { .. } => {
                last.simplify = mm;
                Mend::Simplify { tolerance: mm }
            }
            Mend::Heal { .. } => {
                last.heal = mm;
                Mend::Heal { tolerance: mm }
            }
        };
        let sheet = self.sheet()?;
        let ids: Vec<u64> = sheet.tools.selection.iter().copied().collect();
        let failed = sheet.doc.mending(&ids, how)?;
        let n = self.apply(&[Edit::Mend { ids, how }])?.len();
        let s = if n == 1 { "" } else { "s" };
        let mut said = match how {
            Mend::Simplify { .. } => format!("{n} outline{s} simplified"),
            Mend::Heal { .. } => format!("{n} line{s} moved so that the ends meet"),
        };
        if failed > 0 {
            said += &format!(". {failed} left out");
        }
        self.message = Some(said);
        Ok(())
    }
    /// The length typed for a corner.
    pub(super) fn corner_answer(&mut self, corner: Corner, value: &str) -> Result<(), String> {
        let mm = self.typed(value)?;
        let corner = match corner {
            Corner::Fillet { .. } => {
                self.corners.fillet = mm;
                Corner::Fillet { radius: mm }
            }
            Corner::Chamfer { .. } => {
                self.corners.chamfer = mm;
                Corner::Chamfer { setback: mm }
            }
            _ => {
                self.corners.dogbone = mm;
                Corner::Dogbone { radius: mm }
            }
        };
        self.cut_corners(corner)
    }
    fn cut_corners(&mut self, how: Corner) -> Result<(), String> {
        let sheet = self.sheet()?;
        let ids: Vec<u64> = sheet.tools.selection.iter().copied().collect();
        let tally = sheet.doc.corners(&ids, how)?;
        self.apply(&[Edit::CutCorners { ids, how }])?;
        let (n, s) = (tally.made, if tally.made == 1 { "" } else { "s" });
        let mut said = match how {
            Corner::Fillet { .. } => format!("{n} corner{s} rounded"),
            Corner::Chamfer { .. } => format!("{n} corner{s} cut"),
            Corner::Dogbone { .. } => format!("{n} dogbone corner{s}"),
            Corner::Extend => "The lines meet".into(),
        };
        if tally.slots > 0 {
            said += &format!(", {} with a slot for the cutter", tally.slots);
        }
        if tally.failed > 0 {
            said += &format!(". {} could not be: too short, or something else is joined there", tally.failed);
        }
        self.message = Some(said);
        Ok(())
    }
    /// The selected wires, or the one under the cursor, come apart where the next click is.
    fn part_wires(&mut self, slice: bool) -> Result<(), String> {
        let (sheet, filter) = self.picked()?;
        let (tools, mut pick) = sheet.picking(filter);
        let ids = tools.chosen(&mut pick);
        if ids.is_empty() {
            return Err("Select a wire, or point at it where it is to come apart".into());
        }
        let wires = sheet.doc.wires(&ids)?;
        let labels = sheet.doc.wire_labels(&ids)?;
        let [a, b] = wires[0];
        let middle = [(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.];
        let at = sheet.view.cursor.map_or(middle, |c| sheet.view.snap(c));
        sheet.tools.part(ids, wires, labels, at, slice);
        self.message = Some(if slice { "Click where the loose end is to go. Esc leaves the wire whole" } else { "Click for each corner. A double click ends it, Esc keeps the corners made so far" }.into());
        Ok(())
    }
    /// What Repeat Last Item is to do again after this edit. A single item that was pasted, copied
    /// or drawn is kept as it is, so that it can go down again though it was changed or deleted since.
    pub(super) fn to_repeat(sheet: &mut Sheet, edit: &Edit, made: &[u64]) -> Option<Edit> {
        match edit {
            Edit::Paste { .. } | Edit::Duplicate { .. } | Edit::Graphic { .. } => Self::as_it_is(sheet, made),
            _ => crate::editors::tools::repeated(edit).is_some().then(|| edit.clone()),
        }
    }
    /// The one item just made, to go down again as it stands now.
    pub(super) fn as_it_is(sheet: &mut Sheet, made: &[u64]) -> Option<Edit> {
        let [id] = made[..] else { return None };
        let text = sheet.doc.copy_out(&[id], [0.; 2]).ok()?;
        Some(Edit::Paste { text, from: [0.; 2], to: [0.; 2], numbers: None })
    }
    /// What was last drawn on a sheet again, 100 mil further down. A symbol follows the cursor.
    pub(super) fn repeat_last(&mut self) -> Result<(), String> {
        if self.mode() != EditorMode::Schematic {
            return Err("This repeats what was drawn on a schematic".into());
        }
        let last = self.last_made.clone().ok_or("Nothing has been drawn yet")?;
        if let Edit::Paste { text, .. } = &last {
            if crate::engine::is_symbol_clip(text) {
                return self.hold_clip(text.clone());
            }
        }
        let edit = crate::editors::tools::repeated(&last).ok_or("This cannot be repeated")?;
        let sheet = self.sheet()?;
        if let Edit::PlaceSymbol { lib_id, angle, part, .. } = edit {
            sheet.tools.set_mode(Mode::PlaceSymbol(lib_id));
            (sheet.tools.angle, sheet.tools.part) = (angle, part);
            return Ok(());
        }
        let made = self.apply(&[edit])?;
        self.sheet()?.tools.selection = made.into_iter().collect();
        Ok(())
    }
    /// The fields of the selected symbols, or of the one under the cursor, where there is room.
    pub(super) fn autoplace_fields(&mut self) -> Result<(), String> {
        let (sheet, filter) = self.picked()?;
        let (tools, mut pick) = sheet.picking(filter);
        let ids = tools.chosen(&mut pick);
        if ids.is_empty() {
            return Err("Select a symbol, label or sheet, or point at one, to arrange its fields".into());
        }
        self.apply(&[Edit::Autoplace { ids }]).map(|_| ())
    }
    /// The selected track, or the one under the cursor.
    fn break_track(&mut self) -> Result<(), String> {
        let (sheet, filter) = self.picked()?;
        let raw = sheet.view.cursor.ok_or("Point at the track where it is to break")?;
        let grid = sheet.view.snap(raw);
        let one = sheet.tools.selection.first().copied().filter(|_| sheet.tools.selection.len() == 1);
        let (_, mut pick) = sheet.picking(filter);
        let id = one.or_else(|| pick.hit(raw)).ok_or("Point at the track where it is to break")?;
        self.apply(&[Edit::BreakTrack { id, at: raw, grid: Some(grid) }])?;
        self.message = Some("Track broken in two".into());
        Ok(())
    }
}
