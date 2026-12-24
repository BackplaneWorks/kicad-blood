//! Cleanup Graphics: the form for `engine/tidy_drawings.rs`.
use super::*;
use crate::engine::tidy_drawings::{Drawings, Tidied, Tidying};

const REDUNDANT: &str = "Drawings that are nothing, or there twice";
const RECTANGLES: &str = "Turn four lines into one rectangle";
const OUTLINE: &str = "Close gaps in the outline of the board";
const GAP: &str = "Gaps up to";

#[derive(Default)]
pub(super) struct Neat {
    drawings: Option<Drawings>,
    edit: Option<Edit>,
}
impl Neat {
    pub(super) fn read(doc: &mut crate::engine::Document) -> Result<Self, String> {
        Ok(Self { drawings: Some(doc.drawings()?), edit: None })
    }
}

impl Form {
    pub(super) fn lay_out_neat(&mut self) {
        self.head("What to clean up");
        self.tick(REDUNDANT, true);
        self.tick(RECTANGLES, true);
        self.tick(OUTLINE, false);
        // As KiCad has it at first.
        self.text(GAP, "2 mm");
    }
    /// What becomes of the drawings, in words. Keeps the edit that does it.
    pub(super) fn neat_outcome(&mut self) -> Result<String, String> {
        self.neat.edit = None;
        let drawings = self.neat.drawings.as_ref().ok_or("The drawings are not read")?;
        let outline = if self.is(OUTLINE) { Some(self.long(GAP)?).map(|g| if g > 0. { Ok(g) } else { Err(format!("{GAP}: type a length above zero")) }).transpose()? } else { None };
        let how = Tidying { redundant: self.is(REDUNDANT), rectangles: self.is(RECTANGLES), outline };
        if how == Tidying::default() {
            return Err("Tick what to clean up".into());
        }
        let found = drawings.clean(how);
        let ids = found.touched();
        if ids.is_empty() {
            return Err("Nothing to clean up".into());
        }
        self.neat.edit = Some(Edit::TidyDrawings { ids, how });
        Ok(said(&found))
    }
    pub(super) fn neat_edit(&self) -> Result<(Edit, String), String> {
        let said = self.outcome()?;
        Ok((self.neat.edit.clone().ok_or("Nothing to clean up")?, said))
    }
}
fn said(found: &Tidied) -> String {
    let gone = [(found.nothing.len(), "empty drawing"), (found.twice.len(), "double drawing")];
    let gone: Vec<String> = gone.into_iter().filter(|g| g.0 > 0).map(|(n, one)| counted(n, one)).collect();
    let mut all = vec![];
    if !gone.is_empty() {
        all.push(format!("Deletes {}", gone.join(", ")));
    }
    if !found.rectangles.is_empty() {
        all.push(format!("Turns {} into {}", counted(4 * found.rectangles.len(), "line"), counted(found.rectangles.len(), "rectangle")));
    }
    if !found.moved.is_empty() {
        all.push(format!("Moves the ends of {} of the outline", counted(found.moved.len(), "piece")));
    }
    all.join(". ")
}
/// How it reads once it is done.
pub(super) fn done(said: &str) -> String {
    said.replacen("Deletes", "Deleted", 1).replacen("Turns", "Turned", 1).replacen("Moves", "Moved", 1)
}
