//! KiCad schematic.bom_settings and schematic.bom_presets. Changing views never
//! commits part edits. A save is a separate, explicit project-file operation.
use super::{Changed, REFERENCE, Table, TextBox, Typing};
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::editors::pane) enum Command {
    Previous,
    Next,
    Name,
    Save,
    Delete,
    Scope,
    Dnp,
}

#[derive(Clone, Copy)]
pub(super) enum Scope {
    Reference,
    Visible,
    All,
}
impl Scope {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Reference => "References",
            Self::Visible => "Shown fields",
            Self::All => "All fields",
        }
    }
    fn code(self) -> &'static str {
        match self {
            Self::Reference => "reference",
            Self::Visible => "visible",
            Self::All => "all",
        }
    }
}

pub(super) struct Views {
    pub(super) original: Vec<u8>,
    choices: Vec<Value>,
    current: usize,
    pub name: String,
    pub scope: Scope,
    pub exclude_dnp: bool,
    pub deleting: bool,
}
impl Views {
    pub fn new(settings: &Value) -> Self {
        Self {
            original: vec![],
            choices: vec![settings.clone()],
            current: 0,
            name: String::new(),
            scope: match settings["filter_scope"].as_str() {
                Some("all") => Scope::All,
                Some("reference") => Scope::Reference,
                None if settings.is_object() => Scope::Reference,
                _ => Scope::Visible,
            },
            exclude_dnp: settings["exclude_dnp"] == true,
            deleting: false,
        }
    }
    pub fn load(&mut self, raw: Vec<u8>, sheet: &Value) {
        self.original = raw;
        self.choices.truncate(1);
        self.choices.extend(
            sheet["bom_presets"]
                .as_array()
                .into_iter()
                .flatten()
                .cloned(),
        );
    }
    pub fn keep_selection(&mut self, old: &Self) {
        self.scope = old.scope;
        self.exclude_dnp = old.exclude_dnp;
        self.name.clone_from(&old.name);
        // Applying cell edits rereads the sheet. Do not silently bless a
        // concurrent project rewrite as the baseline for this open table.
        self.original.clone_from(&old.original);
        self.choices.clone_from(&old.choices);
        self.current = old.current;
    }
    pub fn multiple(&self) -> bool {
        self.choices.len() > 1
    }
    pub fn named(&self) -> bool {
        self.current != 0
    }
    pub fn can_save(&self) -> bool {
        !self.original.is_empty()
    }
}

pub(super) fn filter(text: &str) -> Option<regex::Regex> {
    if text.is_empty() {
        return None;
    }
    let pattern = regex::escape(text).replace(r"\*", ".*").replace(r"\?", ".");
    regex::RegexBuilder::new(&pattern)
        .case_insensitive(true)
        .build()
        // A pattern exceeding the regex size limit must not expose unrelated rows.
        .or_else(|_| regex::Regex::new(r"\b\B"))
        .ok()
}

impl Table {
    pub(super) fn matches_view(&self, p: usize, shown: &[usize], pattern: &regex::Regex) -> bool {
        let matches = |c| pattern.is_match(self.of_part(p, c));
        match self.views.scope {
            Scope::Reference => pattern.is_match(&self.parts[p].reference),
            Scope::Visible => shown.iter().copied().any(matches),
            Scope::All => (0..self.columns.len()).any(matches),
        }
    }

    fn snapshot(&self, base: &Value, name: &str) -> Value {
        let mut out = if base.is_object() {
            base.clone()
        } else {
            json!({})
        };
        let fields = self
            .columns
            .iter()
            .map(|c| {
                let mut f = base["fields_ordered"]
                    .as_array()
                    .and_then(|a| a.iter().find(|f| f["name"] == c.name))
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                f["name"] = json!(c.name);
                f["label"] = json!(c.label);
                f["show"] = json!(c.show);
                f["group_by"] = json!(c.group);
                f
            })
            .collect();
        out["name"] = json!(name);
        out["fields_ordered"] = Value::Array(fields);
        out["group_symbols"] = json!(self.grouped);
        out["sort_field"] = json!(self.columns[self.sort.0].name);
        out["sort_asc"] = json!(!self.sort.1);
        out["filter_scope"] = json!(self.views.scope.code());
        out["filter_string"] = json!(self.filter);
        out["exclude_dnp"] = json!(self.views.exclude_dnp);
        out["include_excluded_from_bom"] = json!(!self.listed);
        out
    }

    fn choose_view(&mut self, index: usize) -> Result<(), String> {
        if self.columns.iter().any(|c| c.was.is_some()) {
            return Err("Apply field renames before switching presets".into());
        }
        let settings = &self.views.choices[index];
        let mut next = Table::new(self.root.clone(), vec![], vec![], settings);
        // Column indices in staged edits and their undo history follow the field name.
        let mut indices = Vec::new();
        for column in &self.columns {
            let dest = next
                .columns
                .iter()
                .position(|c| c.name == column.name)
                .unwrap_or_else(|| {
                    let mut extra = column.clone();
                    extra.show = !settings["fields_ordered"]
                        .as_array()
                        .is_some_and(|a| !a.is_empty());
                    extra.group = false;
                    next.columns.push(extra);
                    next.columns.len() - 1
                });
            indices.push(dest);
        }
        let remap = |map: &mut Changed| {
            *map = std::mem::take(map)
                .into_iter()
                .map(|((s, c), v)| ((s, indices[c]), v))
                .collect();
        };
        remap(&mut self.changed);
        for past in &mut self.past {
            remap(past);
        }
        self.columns = next.columns;
        if self.shown().next().is_none() {
            if let Some(c) = self.columns.iter_mut().find(|c| c.name == REFERENCE) {
                c.show = true;
            }
        }
        self.sort = next.sort;
        self.grouped = next.grouped;
        self.listed = next.listed;
        self.filter = next.filter;
        self.views.scope = next.views.scope;
        self.views.exclude_dnp = next.views.exclude_dnp;
        self.views.current = index;
        self.views.name = if index == 0 {
            String::new()
        } else {
            settings["name"].as_str().unwrap_or_default().to_owned()
        };
        self.note.clear();
        self.open.clear();
        let first = self.shown().next().unwrap_or(0);
        self.at = (0, first);
        self.arrange();
        self.scroll.scroll_to_item(0, gpui::ScrollStrategy::Top);
        Ok(())
    }

    fn project_with_view(&self, delete: bool) -> Result<(Value, usize), String> {
        let mut project: Value =
            serde_json::from_slice(&self.views.original).map_err(|_| "Cannot read this project")?;
        let sheet = project
            .get_mut("schematic")
            .ok_or("Missing project settings")?;
        if !sheet.is_object() {
            return Err("Project has no schematic settings".into());
        }
        if sheet.get("bom_settings").is_some_and(|v| !v.is_object()) {
            return Err("Invalid project view settings".into());
        }
        if sheet.get("bom_presets").is_none() {
            sheet["bom_presets"] = json!([]);
        }
        let presets = sheet["bom_presets"]
            .as_array_mut()
            .ok_or("Invalid project presets")?;
        let name = self.views.name.trim();
        if delete {
            let i = self
                .views
                .current
                .checked_sub(1)
                .ok_or("Select a named preset")?;
            if presets.get(i).and_then(|p| p["name"].as_str()) != Some(name) {
                return Err("Select the preset again before deleting".into());
            }
            presets.remove(i);
            if sheet["bom_settings"]["name"] == name {
                sheet["bom_settings"]["name"] = json!("");
            }
            return Ok((project, 0));
        }
        let mut index = 0;
        if !name.is_empty() {
            if let Some(i) = presets.iter().position(|p| {
                p["name"]
                    .as_str()
                    .is_some_and(|n| n.eq_ignore_ascii_case(name))
            }) {
                if i + 1 != self.views.current {
                    return Err("Select the existing preset to update it, or use a new name".into());
                }
                presets[i] = self.snapshot(&presets[i], name);
                index = i + 1;
            } else {
                presets.push(self.snapshot(&Value::Null, name));
                index = presets.len();
            }
        }
        sheet["bom_settings"] = self.snapshot(&sheet["bom_settings"], name);
        Ok((project, index))
    }

    pub(super) fn view_command(&mut self, command: Command) -> Result<(), String> {
        match command {
            Command::Next | Command::Previous => {
                let n = self.views.choices.len();
                let stride = if command == Command::Next { 1 } else { n - 1 };
                return self.choose_view((self.views.current + stride) % n);
            }
            Command::Name => {
                self.typing = Some((Typing::Preset, TextBox::line(self.views.name.clone())))
            }
            Command::Scope => {
                self.views.scope = match self.views.scope {
                    Scope::Reference => Scope::Visible,
                    Scope::Visible => Scope::All,
                    Scope::All => Scope::Reference,
                }
            }
            Command::Dnp => self.views.exclude_dnp ^= true,
            Command::Save | Command::Delete => {
                if self.columns.iter().any(|c| c.was.is_some()) {
                    return Err("Apply field renames before saving a preset".into());
                }
                let delete = command == Command::Delete;
                if delete && !std::mem::take(&mut self.views.deleting) {
                    self.views.deleting = true;
                    return Err(
                        "Click Delete again to remove this named preset from the project".into(),
                    );
                }
                let (project, index) = self.project_with_view(delete)?;
                let mut bytes = serde_json::to_vec_pretty(&project).map_err(|e| e.to_string())?;
                bytes.push(b'\n');
                crate::engine::replace_unchanged(
                    &self.root.with_extension("kicad_pro"),
                    &self.views.original,
                    &bytes,
                )
                .map_err(|e| e.to_string())?;
                self.views.choices[0] = project["schematic"]["bom_settings"].clone();
                self.views.load(bytes, &project["schematic"]);
                self.views.current = index;
                if delete {
                    self.views.name.clear();
                }
                self.note = if delete {
                    "Preset removed"
                } else {
                    "View saved to project"
                }
                .into();
            }
        }
        self.arrange();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Table {
        let project = json!({"unrelated":42,"schematic":{
            "bom_settings":{"extra":true},
            "bom_presets":[{"name":"Parts","fields_ordered":[{"name":"Value","show":true,"group_by":true,"extra":1}],
             "exclude_dnp":true,"filter_scope":"reference","filter_string":"R?","include_excluded_from_bom":false}]
        }});
        let sheet = &project["schematic"];
        let mut t = Table::new(
            "sample.kicad_sch".into(),
            vec![],
            vec![],
            &sheet["bom_settings"],
        );
        t.views.load(serde_json::to_vec(&project).unwrap(), sheet);
        t
    }
    #[test]
    fn reorder_preserves_edits_and_history() {
        let mut t = fixture();
        let i = t.columns.iter().position(|c| c.name == "Value").unwrap();
        t.changed.insert((0, i), "new".into());
        t.past.push(Changed::from([((0, i), "old".into())]));
        t.view_command(Command::Next).unwrap();
        assert_eq!(t.columns[0].name, "Value");
        assert!(t.columns[0].group && t.views.exclude_dnp && t.listed);
        assert_eq!(t.changed[&(0, 0)], "new");
        assert_eq!(t.past[0][&(0, 0)], "old");
        assert!(filter(&t.filter).unwrap().is_match("r7"));
        t.view_command(Command::Previous).unwrap();
        assert_eq!(t.changed[&(0, i)], "new");
        assert_eq!(t.past[0][&(0, i)], "old");
    }
    #[test]
    fn named_views_preserve_unrelated_settings_and_check_external_changes() {
        let mut t = fixture();
        t.views.name = "Parts".into();
        assert!(t.project_with_view(false).is_err());
        t.choose_view(1).unwrap();
        let (p, i) = t.project_with_view(false).unwrap();
        assert_eq!(i, 1);
        assert_eq!(p["unrelated"], 42);
        assert_eq!(p["schematic"]["bom_settings"]["extra"], true);
        assert_eq!(
            p["schematic"]["bom_presets"][0]["fields_ordered"][0]["extra"],
            1
        );
        assert_eq!(
            t.project_with_view(true).unwrap().0["schematic"]["bom_presets"],
            json!([])
        );
        t.views.name = "Procurement".into();
        let (p, i) = t.project_with_view(false).unwrap();
        assert_eq!(i, 2);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fixture.json");
        std::fs::write(&path, &t.views.original).unwrap();
        let bytes = serde_json::to_vec(&p).unwrap();
        crate::engine::replace_unchanged(&path, &t.views.original, &bytes).unwrap();
        assert!(crate::engine::replace_unchanged(&path, &t.views.original, b"{}").is_err());
        let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["schematic"]["bom_presets"][1]["name"], "Procurement");
    }
}
