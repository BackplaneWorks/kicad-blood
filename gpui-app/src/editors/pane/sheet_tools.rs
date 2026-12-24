//! Drawing sheets, their pins and net class flags: what is asked, and the files of new sheets.
use super::*;
use crate::editors::sexpr::{self, Sexpr};

/// The file that KiCad's users would give a sheet of this name.
fn file_for(name: &str) -> String {
    let safe = |c: char| if c.is_whitespace() || c.is_control() || "/\\:*?\"<>|".contains(c) { '_' } else { c };
    format!("{}.kicad_sch", name.trim().chars().map(safe).collect::<String>())
}
fn with_ending(file: &str) -> String {
    let file = file.trim().replace('\\', "/");
    if file.to_ascii_lowercase().ends_with(".kicad_sch") { file } else { format!("{file}.kicad_sch") }
}

/// The pins of `sheet` that have no label inside. Capitals do not count here, as in KiCad.
fn spare_pins(sheet: &Sexpr, inside: &Sexpr) -> Vec<String> {
    let labels: std::collections::BTreeSet<String> = inside.all("hierarchical_label").map(|l| l.arg(0).to_lowercase()).collect();
    let mut out: Vec<String> = sheet.all("pin").map(|p| p.arg(0)).filter(|p| !labels.contains(&p.to_lowercase())).collect();
    out.dedup();
    out
}
/// The labels of `inside` that have no pin on `sheet`, with their shapes.
fn unplaced(sheet: &Sexpr, inside: &Sexpr) -> Vec<(String, String)> {
    let mut seen: std::collections::BTreeSet<String> = sheet.all("pin").map(|p| p.arg(0)).collect();
    let labels = inside.all("hierarchical_label").map(|l| (l.arg(0), l.get("shape").map_or("input".into(), |s| s.arg(0))));
    let mut out: Vec<_> = labels.filter(|l| seen.insert(l.0.clone())).collect();
    out.sort();
    out
}

impl KicadBloodPane {
    pub(super) fn ask_sheet(&mut self) -> Result<(), String> {
        self.schematic_only()?;
        self.ask(Ask::SheetName, "");
        Ok(())
    }
    pub(super) fn schematic_only(&mut self) -> Result<(), String> {
        self.sheet()?;
        if self.mode() == EditorMode::Schematic { Ok(()) } else { Err("Open a schematic first".into()) }
    }
    pub(super) fn ask_sheet_file(&mut self, name: String) {
        let file = file_for(&name);
        self.ask(Ask::SheetFile { name }, file);
    }
    /// The schematics beside this one, for a sheet to show.
    pub(super) fn sheet_files(&mut self) -> Vec<String> {
        let Some(own) = self.sheet().ok().map(|s| s.doc.path().to_owned()) else { return vec![] };
        let all = own.parent().and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten().map(|f| f.path());
        let mut names: Vec<String> = all
            .filter(|f| f.extension().is_some_and(|e| e == "kicad_sch") && *f != own)
            .filter_map(|f| Some(f.file_name()?.to_string_lossy().into_owned()))
            .filter(|n| !n.starts_with('.') && !n.starts_with('_'))
            .collect();
        names.sort();
        names
    }
    pub(super) fn draw_sheet(&mut self, name: String, file: &str) -> Result<(), String> {
        // On some systems the case of a name makes no difference.
        let asked = with_ending(file);
        let file = self.sheet_files().into_iter().find(|f| f.eq_ignore_ascii_case(&asked)).unwrap_or(asked);
        let sheet = self.sheet()?;
        let there = sheet.doc.path().parent().unwrap_or(Path::new("")).join(&file).is_file();
        sheet.tools.set_mode(Mode::Sheet { name, file: file.clone() });
        self.message = Some(format!("Click two corners of the sheet. {file} {}", if there { "is there already" } else { "is made when you save" }));
        Ok(())
    }
    /// The sheet symbol that pins are for: the selected one, or the only one.
    fn sheet_for_pins(&mut self) -> Result<(u64, Sexpr), String> {
        self.schematic_only()?;
        let s = self.sheet()?;
        let chosen: Vec<u64> = s.tools.selection.iter().copied().filter(|&id| s.doc.kind(id).is_ok_and(|k| k.0 == "sheet")).collect();
        let tree = sexpr::parse(&s.doc.text()?).map_err(|e| e.to_string())?;
        let uuid = |n: &Sexpr| n.get("uuid").map(|u| u.arg(0)).unwrap_or_default();
        let id = match chosen[..] {
            [id] => id,
            _ => {
                let mut all = tree.all("sheet");
                let (Some(one), None) = (all.next(), all.next()) else { return Err("Select the sheet that the pins are for".into()) };
                let key = uuid(one);
                let ids: Vec<u64> = s.doc.scene()?.items().iter().map(|i| i.id).collect();
                ids.into_iter().find(|&id| s.doc.uuid(id).is_ok_and(|u| u.eq_ignore_ascii_case(&key))).ok_or("The sheet is gone")?
            }
        };
        let key = s.doc.uuid(id)?;
        let node = tree.all("sheet").find(|n| uuid(n).eq_ignore_ascii_case(&key)).cloned().ok_or("The sheet is gone")?;
        Ok((id, node))
    }
    /// The labels inside that still need a pin.
    fn inside(&mut self, sheet: &Sexpr) -> Result<Vec<(String, String)>, String> {
        Ok(self.sheet_inside(sheet)?.map_or(vec![], |inside| unplaced(sheet, &inside)))
    }
    /// The sheet that a sheet symbol stands for, as it is in the editor or else on disk.
    fn sheet_inside(&mut self, sheet: &Sexpr) -> Result<Option<Sexpr>, String> {
        let named = sheet.all("property").find(|p| matches!(p.arg(0).as_str(), "Sheetfile" | "Sheet file")).map(|p| p.arg(1)).unwrap_or_default();
        let file = self.sheet()?.doc.path().parent().unwrap_or(Path::new("")).join(named);
        let open = self.open_schematics().find(|s| is_file(&file, s.doc.path())).map(|s| s.doc.text()).transpose()?;
        let text = match open {
            Some(text) => text,
            None if !file.is_file() => return Ok(None),
            None => std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?,
        };
        sexpr::parse(&text).map(Some).map_err(|e| format!("{}: {e}", file.display()))
    }
    /// Pins that no label inside the sheet goes with are deleted.
    pub(super) fn clean_sheet_pins(&mut self) -> Result<(), String> {
        let (id, sheet) = self.sheet_for_pins()?;
        let inside = self.sheet_inside(&sheet)?.ok_or("The file of this sheet is not there, so its pins cannot be checked")?;
        let names = spare_pins(&sheet, &inside);
        if names.is_empty() {
            return Err("Every pin of this sheet has its label inside".into());
        }
        let count = sheet.all("pin").filter(|p| names.contains(&p.arg(0))).count();
        self.message = Some(format!("{count} sheet pin{} deleted: {}", if count == 1 { "" } else { "s" }, names.iter().map(|n| n.replace("{slash}", "/")).collect::<Vec<_>>().join(", ")));
        self.apply(&[Edit::DropPins { id, names }]).map(|_| ())
    }
    pub(super) fn ask_sheet_pin(&mut self) -> Result<(), String> {
        let (_, sheet) = self.sheet_for_pins()?;
        let inside = self.inside(&sheet)?;
        let first = inside.first().map(|l| l.0.clone()).unwrap_or_default();
        self.ask(Ask::SheetPin { inside }, first);
        Ok(())
    }
    /// This pin with the next click, then the labels after it in the list.
    pub(super) fn place_sheet_pins(&mut self, name: String, inside: Vec<(String, String)>) -> Result<(), String> {
        let left = match inside.iter().position(|l| l.0 == name) {
            Some(i) => inside[i..].iter().chain(&inside[..i]).cloned().collect(),
            None => vec![(name, "input".to_owned())],
        };
        self.sheet()?.tools.set_mode(Mode::SheetPin { left });
        Ok(())
    }
    pub(super) fn all_sheet_pins(&mut self) -> Result<(), String> {
        let (id, sheet) = self.sheet_for_pins()?;
        let labels = self.inside(&sheet)?;
        if labels.is_empty() {
            return Err("There is no hierarchical label inside without a pin".into());
        }
        let count = labels.len();
        self.apply(&[Edit::SheetPins { id, labels }])?;
        self.message = Some(format!("{count} sheet pin{} placed", if count == 1 { "" } else { "s" }));
        Ok(())
    }
    /// The pages of the project's sheets, which a new one must not have.
    pub(super) fn pages(&self) -> Vec<String> {
        self.hierarchy.tree.iter().flat_map(|t| &t.nodes).map(|n| n.page.clone()).filter(|p| !p.is_empty()).collect()
    }
    /// After an edit went through: what the tool in hand does next.
    pub(super) fn drew(sheet: &mut Sheet, edit: &Edit, made: &[u64], new: &mut Vec<PathBuf>) {
        match edit {
            Edit::Sheet { file, .. } => {
                let file = sheet.doc.path().parent().unwrap_or(Path::new("")).join(file);
                if !file.exists() && !new.contains(&file) {
                    new.push(file);
                }
                sheet.tools.set_mode(Mode::Select);
                sheet.tools.selection = made.iter().copied().collect();
            }
            // Points go on, one for each click.
            Edit::Plate { what: Plate::Point, .. } => {}
            Edit::Plate { .. } => {
                // Its cells and the rest are filled in under Properties.
                sheet.tools.set_mode(Mode::Select);
                sheet.tools.selection = made.iter().copied().collect();
            }
            Edit::SheetPin { name, .. } => {
                if let Mode::SheetPin { left } = sheet.tools.mode() {
                    let left: Vec<_> = left.iter().filter(|l| l.0 != *name).cloned().collect();
                    sheet.tools.set_mode(if left.is_empty() { Mode::Select } else { Mode::SheetPin { left } });
                }
            }
            Edit::Label { text, .. } => {
                if let Mode::Inside { left } = sheet.tools.mode() {
                    let left: Vec<_> = left.iter().filter(|l| l.0 != *text).cloned().collect();
                    sheet.tools.set_mode(if left.is_empty() { Mode::Select } else { Mode::Inside { left } });
                }
            }
            _ => {}
        }
    }
    /// An empty file for a sheet drawn here that has none yet. Other missing files are left alone.
    pub(super) fn make_sheet(&mut self, file: &Path) -> Result<(), String> {
        if file.exists() || !self.hierarchy.new_files.iter().any(|f| f == file) {
            return Ok(());
        }
        project::make_schematic(file)?;
        self.hierarchy.new_files.retain(|f| f != file);
        self.reread_tree()
    }
    /// The files of all sheets drawn here that are still on some sheet.
    pub(super) fn make_sheets(&mut self) -> Result<(), String> {
        let shown: Vec<PathBuf> = self.hierarchy.tree.iter().flat_map(|t| &t.nodes).map(|n| n.file.clone()).collect();
        let wanted: Vec<PathBuf> = self.hierarchy.new_files.iter().filter(|f| shown.contains(f)).cloned().collect();
        wanted.iter().try_for_each(|f| self.make_sheet(f))
    }
    pub(super) fn class_names(&mut self) -> Vec<String> {
        let root = self.hierarchy.tree.as_ref().map(|t| t.root_file.clone());
        let Some(root) = root.or_else(|| self.sheet().ok().map(|s| s.doc.path().to_owned())) else { return vec![] };
        let project: serde_json::Value = std::fs::read(root.with_extension("kicad_pro")).ok().and_then(|v| serde_json::from_slice(&v).ok()).unwrap_or_default();
        let all = project["net_settings"]["classes"].as_array().into_iter().flatten();
        all.filter_map(|c| c["name"].as_str()).filter(|n| *n != "Default").map(str::to_owned).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{file_for, spare_pins, unplaced, with_ending};
    use crate::editors::sexpr::parse;
    use core::prelude::v1::test;

    #[test]
    fn a_sheet_gets_a_file_of_its_name() {
        assert_eq!(file_for("Power / 5 V"), "Power___5_V.kicad_sch");
        assert_eq!([with_ending("adc"), with_ending("sub\\adc.kicad_sch")], ["adc.kicad_sch", "sub/adc.kicad_sch"]);
    }
    #[test]
    fn labels_without_pins_are_offered_once() {
        let sheet = parse(r#"(sheet (pin "A" input))"#).unwrap();
        let inside = parse(r#"(kicad_sch (hierarchical_label "B" (shape output)) (hierarchical_label "A" (shape input)) (hierarchical_label "B" (shape output)) (label "C"))"#).unwrap();
        assert_eq!(unplaced(&sheet, &inside), [("B".to_owned(), "output".to_owned())]);
    }
    #[test]
    fn pins_without_a_label_are_spare() {
        let sheet = parse(r#"(sheet (pin "A" input) (pin "b" input) (pin "C" input))"#).unwrap();
        let inside = parse(r#"(kicad_sch (hierarchical_label "A") (hierarchical_label "B") (label "C"))"#).unwrap();
        assert_eq!(spare_pins(&sheet, &inside), ["C"]);
    }
}
