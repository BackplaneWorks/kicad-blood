//! Break Track, corners rounded, cut or drawn on until they meet, and drawn areas put together.
use super::*;
use crate::editors::tools::{Corner, Together};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    Break,
    Corner(Corner),
    Together(Together),
}
/// What it was last given, in mm.
#[derive(Clone, Copy)]
pub struct Last {
    pub fillet: f64,
    pub chamfer: f64,
    pub dogbone: f64,
}
impl Default for Last {
    fn default() -> Self {
        Self { fillet: 1., chamfer: 1., dogbone: 1. }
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
        if self.mode() != EditorMode::Pcb {
            return Err("This works on a board".into());
        }
        let mils = self.ui.status_bar.use_mils;
        let last = self.corners;
        let sheet = self.sheet()?;
        if act != Act::Break && sheet.tools.selection.is_empty() {
            return Err(if matches!(act, Act::Together(_)) { "Select two or more outlines, rectangles or circles first" } else { "Select the lines or tracks first" }.into());
        }
        match act {
            Act::Break => return self.break_track(),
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
    /// The length typed for a corner.
    pub(super) fn corner_answer(&mut self, corner: Corner, value: &str) -> Result<(), String> {
        let mils = self.ui.status_bar.use_mils;
        // A bare number is in the units shown.
        let mm = match value.trim().parse::<f64>() {
            Ok(n) if mils => n * 0.0254,
            Ok(n) => n,
            _ => crate::engine::length(value)?,
        };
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
