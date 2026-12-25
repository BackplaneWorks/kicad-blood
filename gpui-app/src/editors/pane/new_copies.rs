//! Sheets that show a file once more: their parts get numbers in the same step, as in KiCad.
use super::*;
use crate::engine::new_copies::{Counting, Used, note, number_copy};
use std::collections::BTreeMap;

/// The sheets of the project by KiCad's paths, with their files.
type Copies = HashMap<String, PathBuf>;

fn may_add_copies(edit: &Edit) -> bool {
    let sheet_file = |key: &str| matches!(key, "Sheetfile" | "Sheet file");
    match edit {
        Edit::Sheet { .. } | Edit::Paste { .. } | Edit::Duplicate { .. } => true,
        Edit::SetProperty { key, .. } => sheet_file(key),
        Edit::SetProperties { changes } => changes.iter().any(|(_, key, _)| sheet_file(key)),
        _ => false,
    }
}

impl KicadBloodPane {
    fn copies_now(&mut self) -> Option<Copies> {
        self.follow_sheets();
        let tree = self.hierarchy.tree.as_ref()?;
        Some(tree.nodes.iter().map(|n| (tree.kicad_instance_path(n), n.file.clone())).collect())
    }
    /// The person's edits. What was turned, flipped or swapped in the hand is put down so in one step.
    pub(super) fn apply(&mut self, edits: &[Edit]) -> Result<Vec<u64>, String> {
        let [first, then @ ..] = edits else { return Ok(vec![]) };
        if then.is_empty() || !then.iter().all(|e| matches!(e, Edit::Rotate { .. } | Edit::Flip { .. } | Edit::SwapPlaces { .. })) {
            return self.apply_counted(edits);
        }
        let new = matches!(first, Edit::Duplicate { .. } | Edit::Paste { .. } | Edit::PlaceSymbol { .. } | Edit::PlaceUnit { .. } | Edit::PlaceFootprint { .. });
        let mode = self.mode();
        let earlier = self.sheet()?.doc.history().last();
        let (last, chosen) = (self.last_made.clone(), self.sheet()?.tools.selection.clone());
        crate::engine::steps::together(|| {
            let made = self.apply_counted(std::slice::from_ref(first))?;
            for edit in then {
                let mut edit = edit.clone();
                if let (true, Edit::Rotate { ids, .. } | Edit::Flip { ids, .. } | Edit::SwapPlaces { ids }) = (new, &mut edit) {
                    ids.clone_from(&made);
                }
                if let Err(e) = self.apply_counted(&[edit]) {
                    // All of it or nothing, also on the sheets inside whose parts were numbered.
                    let step = self.sheet()?.doc.history().last().filter(|s| Some(*s) != earlier);
                    let files: Vec<&mut Sheet> = if mode == EditorMode::Schematic { self.open_schematics().collect() } else { vec![self.sheet()?] };
                    for sheet in files {
                        let mut any = false;
                        while step.is_some() && sheet.doc.history().last() == step {
                            sheet.doc.take_back()?;
                            any = true;
                        }
                        if any {
                            sheet.refresh()?;
                        }
                    }
                    self.last_made = last;
                    self.sheet()?.tools.selection = chosen;
                    self.refresh(mode)?;
                    return Err(e);
                }
            }
            if mode == EditorMode::Schematic && new && let Some(again) = Self::as_it_is(self.sheet()?, &made) {
                self.last_made = Some(again);
            }
            Ok(made)
        })
    }
    /// The parts inside sheets that are new with the edits are numbered too.
    fn apply_counted(&mut self, edits: &[Edit]) -> Result<Vec<u64>, String> {
        let before = if self.mode() == EditorMode::Schematic && edits.iter().any(may_add_copies) { self.copies_now() } else { None };
        let Some(before) = before else { return self.apply_edits(edits) };
        let (made, numbered) = crate::engine::steps::together(|| {
            let made = self.apply_edits(edits)?;
            Ok::<_, String>((made, self.number_copies(&before)))
        })?;
        match numbered {
            Ok(0) => {}
            Ok(n) => self.message = Some(format!("{n} part{} inside numbered", if n == 1 { "" } else { "s" })),
            Err(why) => self.message = Some(format!("The parts inside have no numbers yet, use Annotate: {why}")),
        }
        Ok(made)
    }
    /// Number the parts in the copies that were not there `before`. Answers how many.
    fn number_copies(&mut self, before: &Copies) -> Result<usize, String> {
        self.follow_sheets();
        let Some(tree) = &self.hierarchy.tree else { return Ok(0) };
        let Some(project) = tree.root_file.file_stem().map(|s| s.to_string_lossy().into_owned()) else { return Ok(0) };
        let all: Vec<(usize, String, PathBuf)> = tree
            .in_page_order()
            .into_iter()
            .enumerate()
            .filter(|(_, n)| !n.missing && !n.looped)
            .map(|(i, n)| (i, tree.kicad_instance_path(n), n.file.clone()))
            .collect();
        let new = |path: &str, file: &PathBuf| before.get(path) != Some(file);
        if !all.iter().any(|(_, path, file)| new(path, file)) {
            return Ok(0);
        }
        let rules = self.numbering_rules();
        let mut sheets = self.sheets_now()?;
        let mut used = Used::new();
        for (file, sheet) in &sheets {
            for (_, path, _) in all.iter().filter(|(_, path, f)| f == file && !new(path, f)) {
                note(sheet, &project, path, &mut used);
            }
        }
        let mut changed: BTreeMap<PathBuf, std::collections::BTreeSet<usize>> = BTreeMap::new();
        let mut count = 0;
        for (i, path, file) in all.iter().filter(|(_, path, file)| new(path, file)) {
            let Some((_, sheet)) = sheets.iter_mut().find(|(f, _)| f == file) else { continue };
            let other = all.iter().find(|(_, p, f)| f == file && p != path).map(|(_, p, _)| p.as_str());
            let how = Counting { project: &project, path, after: rules.after(*i), like: other.filter(|_| rules.shared) };
            let made = number_copy(sheet, &how, &mut used);
            count += made.len();
            changed.entry(file.clone()).or_default().extend(made);
        }
        changed.retain(|_, items| !items.is_empty());
        let files: Vec<PathBuf> = changed.keys().cloned().collect();
        self.on_sheets(&files, |file, doc| {
            let sheet = &sheets.iter().find(|(f, _)| f == file).ok_or("A sheet was closed meanwhile")?.1;
            let items: Vec<_> = changed[file].iter().map(|i| sheet.items()[*i].clone()).collect();
            doc.rewrite("Number parts", &items)
        })?;
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::{Edit, may_add_copies};

    #[test]
    fn sheet_file_edits_trigger_numbering_in_both_inspectors() {
        let value = "channel.kicad_sch".to_string();
        let other = (1, "Sheetname".to_string(), "Channel".to_string());
        for key in ["Sheetfile", "Sheet file"] {
            assert!(may_add_copies(&Edit::SetProperty { id: 2, key: key.into(), value: value.clone() }));
            assert!(may_add_copies(&Edit::SetProperties {
                changes: vec![other.clone(), (2, key.into(), value.clone())],
            }));
        }
        assert!(!may_add_copies(&Edit::SetProperties { changes: vec![other] }));
    }
}
