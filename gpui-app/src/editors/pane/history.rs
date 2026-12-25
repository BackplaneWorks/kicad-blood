//! Undo and redo. The sheets of a schematic have one history, as in KiCad.
use super::*;
use crate::engine::steps::due;

impl KicadBloodPane {
    pub(super) fn history(&mut self, redo: bool) -> Result<(), String> {
        let mode = self.mode();
        let sheet = self.sheet()?;
        // While a track is drawn, undo takes back its last corner.
        if !redo && (sheet.tools.routing() || sheet.tools.stepping().is_some()) {
            sheet.tools.step_back();
            return Ok(());
        }
        if mode == EditorMode::Schematic {
            return self.sheet_history(redo);
        }
        let turn = |doc: &mut Document, redo| if redo { doc.redo() } else { doc.undo() };
        let step = sheet.doc.history().at(redo);
        turn(&mut sheet.doc, redo).map_err(|e| match e.ends_with("history entry not found") {
            true => nothing(redo),
            false => e,
        })?;
        // One step can be several edits.
        let mut done = 1;
        while step.is_some() && sheet.doc.history().at(redo) == step {
            if let Err(e) = turn(&mut sheet.doc, redo) {
                (0..done).try_for_each(|_| turn(&mut sheet.doc, !redo))?;
                self.refresh(mode)?;
                return Err(e);
            }
            done += 1;
        }
        sheet.shared.record(HUMAN_ACTOR_ID, word(redo), vec![]);
        self.refresh(mode)
    }
    /// Whether there is something to undo, and to redo, on any sheet.
    pub(super) fn sheet_steps(&mut self) -> (bool, bool) {
        let files: Vec<&Sheet> = self.open_schematics().map(|s| &*s).collect();
        let due = |redo| due(files.iter().map(|s| s.doc.history()), redo).is_some();
        (due(false), due(true))
    }
    fn sheet_history(&mut self, redo: bool) -> Result<(), String> {
        let shown = self.sheet()?.doc.path().to_owned();
        let mut files: Vec<&mut Sheet> = self.open_schematics().collect();
        let step = due(files.iter().map(|s| s.doc.history()), redo).ok_or_else(|| nothing(redo))?;
        let turn = |doc: &mut Document, redo| if redo { doc.redo() } else { doc.undo() };
        let mut done: Vec<usize> = vec![];
        let mut why = None;
        'files: for i in 0..files.len() {
            // One step can be several on the same sheet.
            while files[i].doc.history().at(redo) == Some(step) {
                if let Err(e) = turn(&mut files[i].doc, redo) {
                    why = Some(format!("{}: {e}", files[i].doc.path().display()));
                    break 'files;
                }
                done.push(i);
            }
        }
        if why.is_some() {
            for &i in done.iter().rev() {
                if let Err(e) = turn(&mut files[i].doc, !redo) {
                    why = why.map(|w| format!("{w}. {} could not be put back: {e}", files[i].doc.path().display()));
                }
            }
        }
        done.dedup();
        let page = done.iter().find_map(|&i| {
            let doc = &files[i].doc;
            let instance = doc.history().page_instance(step)?;
            Some((doc.path().to_owned(), instance.to_owned()))
        });
        let (mut names, mut elsewhere) = (vec![], false);
        for &i in &done {
            files[i].refresh()?;
            files[i].shared.record(HUMAN_ACTOR_ID, word(redo), vec![]);
            elsewhere |= files[i].doc.path() != shown;
            names.push(files[i].doc.path().file_stem().unwrap_or_default().to_string_lossy().into_owned());
        }
        if let Some(why) = why {
            return Err(why);
        }
        if elsewhere {
            // The page or the name of a sheet is in the one above it.
            self.reread_tree()?;
            let what = if redo { "Redone" } else { "Undone" };
            self.message = Some(format!("{what} on {}", names.join(", ")));
        }
        if let Some((file, instance)) = page {
            // Keep a reused sheet on the copy where Page Settings was applied.
            // Never load a replacement document just to show a history step.
            if self.activate_parked_schematic(&file) {
                if self.hierarchy.tree.as_ref().and_then(|t| t.find_by_path(&instance))
                    .is_some_and(|n| n.file == file)
                {
                    self.hierarchy.enter_sheet(&instance);
                }
                self.sync();
            }
        }
        self.refresh(EditorMode::Schematic)
    }
}

fn word(redo: bool) -> &'static str {
    if redo { "redo" } else { "undo" }
}
fn nothing(redo: bool) -> String {
    format!("Nothing to {}", word(redo))
}
