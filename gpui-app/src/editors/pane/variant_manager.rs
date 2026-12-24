//! Assembly names live in the project. Field and population overrides live
//! on the owning project's symbol and sheet paths, including parked sheets.
use super::{KicadBloodPane, Sexpr, TextBox, Typing, list, quote, variants};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::editors::pane) enum Command {
    Toggle,
    New,
    Name,
    Description,
    Save,
    Delete,
}

#[derive(Default)]
pub(super) struct Editor {
    pub open: bool,
    pub new: bool,
    pub confirm: bool,
    pub name: String,
    pub description: String,
}

fn objects(sheet: &Sexpr) -> impl Iterator<Item = &Sexpr> {
    sheet
        .items()
        .iter()
        .filter(|n| matches!(n.key(), "symbol" | "sheet") && n.get("instances").is_some())
}
fn paths<'a>(item: &'a Sexpr, project: &'a str) -> impl Iterator<Item = &'a Sexpr> {
    item.all("instances")
        .flat_map(|n| n.all("project"))
        .filter(move |o| o.arg(0) == project)
        .flat_map(|o| o.all("path"))
}
fn name(v: &Sexpr) -> String {
    v.get("name").map(|n| n.arg(0)).unwrap_or_default()
}
pub(super) fn available(
    settings: &Value,
    sheets: &[(PathBuf, Sexpr)],
    project: &str,
) -> Vec<String> {
    let mut names = variants::names(settings);
    names.extend(
        sheets
            .iter()
            .flat_map(|(_, sheet)| objects(sheet))
            .flat_map(|n| paths(n, project))
            .flat_map(|p| p.all("variant"))
            .map(name)
            .filter(|n| !n.is_empty()),
    );
    names.sort();
    names.dedup();
    names
}

fn rewrites(
    sheets: &[(PathBuf, Sexpr)],
    project: &str,
    old: &str,
    next: &str,
) -> BTreeMap<PathBuf, Vec<Sexpr>> {
    let mut edits = BTreeMap::<PathBuf, Vec<Sexpr>>::new();
    if old.is_empty() || old == next {
        return edits;
    }
    for (file, sheet) in sheets {
        for item in objects(sheet)
            .filter(|item| paths(item, project).any(|p| p.all("variant").any(|v| name(v) == old)))
        {
            let mut item = item.clone();
            for owner in item
                .get_mut("instances")
                .unwrap()
                .items_mut()
                .iter_mut()
                .filter(|n| n.key() == "project" && n.arg(0) == project)
            {
                for path in owner.items_mut().iter_mut().filter(|n| n.key() == "path") {
                    path.items_mut().retain_mut(|v| {
                        if v.key() != "variant" || name(v) != old {
                            return true;
                        }
                        if next.is_empty() {
                            return false;
                        }
                        v.set(list("name", [quote(next)]));
                        true
                    });
                }
            }
            edits.entry(file.clone()).or_default().push(item);
        }
    }
    edits
}

impl Editor {
    pub fn load(sheet: &Value, current: &str) -> Self {
        let description = sheet["variants"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|v| v["name"] == current)
            .and_then(|v| v["description"].as_str())
            .unwrap_or_default()
            .to_owned();
        Self {
            new: current.is_empty(),
            name: current.into(),
            description,
            ..Self::default()
        }
    }

    fn project(
        &self,
        original: &[u8],
        old: &str,
        next: &str,
        sheets: &[(PathBuf, Sexpr)],
        project: &str,
    ) -> Result<Vec<u8>, String> {
        let mut settings: Value =
            serde_json::from_slice(original).map_err(|_| "Cannot read project settings")?;
        let sheet = settings
            .get_mut("schematic")
            .filter(|s| s.is_object())
            .ok_or("Missing schematic settings")?;
        let names = available(sheet, sheets, project);
        if !old.is_empty() && !names.iter().any(|n| n == old) {
            return Err("The variant no longer exists".into());
        }
        if next.is_empty() && old.is_empty() {
            return Err("Enter a variant name".into());
        }
        if next.eq_ignore_ascii_case("< Default >")
            || next.eq_ignore_ascii_case("Base design")
            || next.chars().any(char::is_control)
        {
            return Err("Choose a different variant name".into());
        }
        if names
            .iter()
            .any(|n| n != old && n.to_lowercase() == next.to_lowercase())
        {
            return Err("A variant with that name already exists".into());
        }
        if sheet.get("variants").is_none() {
            sheet["variants"] = json!([]);
        }
        let entries = sheet["variants"]
            .as_array_mut()
            .ok_or("Invalid project variant list")?;
        let pos = entries
            .iter()
            .position(|v| v["name"] == old && !old.is_empty());
        if next.is_empty() {
            if let Some(i) = pos {
                entries.remove(i);
            }
        } else {
            let i = pos.unwrap_or_else(|| {
                entries.push(json!({}));
                entries.len() - 1
            });
            entries[i]["name"] = json!(next);
            entries[i]["description"] = json!(self.description);
        }
        let mut bytes = serde_json::to_vec_pretty(&settings).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        Ok(bytes)
    }
}

impl KicadBloodPane {
    pub(super) fn manage_variant(&mut self, command: Command) -> Result<(), String> {
        let table = self.fields.as_mut().unwrap();
        let edit = &mut table.manager;
        match command {
            Command::Toggle => edit.open ^= true,
            Command::New => {
                *edit = Editor {
                    open: true,
                    new: true,
                    ..Default::default()
                };
                table.typing = Some((Typing::VariantName, TextBox::line(String::new())));
            }
            Command::Name => {
                table.typing = Some((Typing::VariantName, TextBox::line(edit.name.clone())))
            }
            Command::Description => {
                table.typing = Some((
                    Typing::VariantDescription,
                    TextBox::line(edit.description.clone()),
                ))
            }
            Command::Save | Command::Delete => {
                if command == Command::Delete && !std::mem::take(&mut edit.confirm) {
                    edit.confirm = true;
                    return Err(format!(
                        "Delete {} and its overrides on all sheets? Click Confirm delete",
                        table.variant
                    ));
                }
                if command == Command::Save && edit.name.trim().is_empty() {
                    return Err("Enter a variant name".into());
                }
                let old = if edit.new {
                    String::new()
                } else {
                    table.variant.clone()
                };
                let next = if command == Command::Delete {
                    String::new()
                } else {
                    edit.name.trim().to_owned()
                };
                if table.pending() != 0 {
                    return Err("Apply or undo field changes first".into());
                }
                let path = table.root.with_extension("kicad_pro");
                let project = table
                    .root
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let original = table.views.original.clone();
                let sheets = self.sheets_now()?;
                let bytes = self
                    .fields
                    .as_ref()
                    .unwrap()
                    .manager
                    .project(&original, &old, &next, &sheets, &project)?;
                let edits = rewrites(&sheets, &project, &old, &next);
                let files = edits.keys().cloned().collect::<Vec<_>>();
                crate::engine::replace_unchanged(&path, &original, &bytes)
                    .map_err(|e| e.to_string())?;
                if !files.is_empty() {
                    if let Err(e) = self.on_sheets(&files, |file, doc| {
                        doc.rewrite("Edit assembly variant", &edits[file])
                    }) {
                        crate::engine::replace_unchanged(&path, &bytes, &original)
                            .map_err(|why| format!("{e}. Could not restore project: {why}"))?;
                        return Err(e);
                    }
                    self.sync();
                }
                self.fields.as_mut().unwrap().views.original = bytes;
                self.reload_fields(&next)?;
                self.fields.as_mut().unwrap().note = if files.is_empty() {
                    "Project variants saved".into()
                } else {
                    "Project saved. Save sheet overrides with Ctrl+S. Undo affects sheets only."
                        .into()
                };
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::sexpr::parse;
    use super::*;

    #[test]
    fn project_keeps_unknown_settings_and_guards_duplicates() {
        let original = br#"{"schematic":{"variants":[{"name":"Main","custom":1}]},"other":true}"#;
        let edit = Editor {
            description: "Production".into(),
            ..Editor::default()
        };
        assert!(edit.project(original, "", "main", &[], "p").is_err());
        assert!(edit.project(original, "", "< Default >", &[], "p").is_err());
        let bytes = edit.project(original, "", "Test", &[], "p").unwrap();
        let bytes = edit.project(&bytes, "Main", "Final", &[], "p").unwrap();
        let bytes = edit.project(&bytes, "Test", "", &[], "p").unwrap();
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            value,
            json!({"schematic":{"variants":[{"name":"Final","custom":1,"description":"Production"}]},"other":true})
        );
    }

    #[test]
    fn shared_sheets_keep_other_project_and_alternate_symbol() {
        let sheet=parse(r#"(kicad_sch
          (symbol (uuid "x") (instances
            (project "p" (path "/a" (variant (name "A") (symbol_override "x:y"))) (path "/b" (variant (name "A") (dnp yes))))
            (project "other" (path "/z" (variant (name "A") (dnp yes))))))
          (sheet (uuid "y") (instances (project "p" (path "/r" (variant (name "A") (in_bom no)))))))"#).unwrap();
        let files = vec![("child".into(), sheet)];
        assert_eq!(available(&Value::Null, &files, "p"), ["A"]);
        let edited = rewrites(&files, "p", "A", "B");
        let items = edited.values().next().unwrap();
        assert_eq!(items.len(), 2);
        let updated = list("kicad_sch", items.clone());
        assert_eq!(updated.compact().matches("(name \"B\")").count(), 3);
        assert!(updated.compact().contains("(symbol_override \"x:y\")"));
        assert_eq!(
            available(&Value::Null, &[("child".into(), updated.clone())], "other"),
            ["A"]
        );
        let removed = rewrites(&[("child".into(), updated)], "p", "B", "");
        let after = list("kicad_sch", removed.values().next().unwrap().clone());
        assert_eq!(after.compact().matches("(variant ").count(), 1);
    }
}

#[test]
#[ignore = "KB_TEST_VARIANT points to KiCad issue25869.kicad_sch"]
fn rename_then_delete_in_real_document() {
    let file = PathBuf::from(std::env::var_os("KB_TEST_VARIANT").unwrap());
    let mut doc = crate::engine::Document::open(&file).unwrap();
    let original = doc.text().unwrap();
    for (old, new) in [("Alt", "Prototype"), ("Prototype", "")] {
        let sheet = super::sexpr::parse(&doc.text().unwrap()).unwrap();
        let edits = rewrites(&[(file.clone(), sheet)], "issue25869", old, new);
        doc.rewrite("Edit assembly variant", &edits[&file]).unwrap();
        let updated = super::sexpr::parse(&doc.text().unwrap()).unwrap();
        let names = available(&Value::Null, &[(file.clone(), updated)], "issue25869");
        if new.is_empty() {
            assert!(names.is_empty())
        } else {
            assert_eq!(names, [new]);
            assert!(doc.text().unwrap().contains("vo_lib:R_ALT"));
        }
    }
    doc.undo().unwrap();
    doc.undo().unwrap();
    assert_eq!(doc.text().unwrap(), original);
}
