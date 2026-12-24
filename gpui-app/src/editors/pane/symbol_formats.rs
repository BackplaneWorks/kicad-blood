//! Export formatting is independent of the columns and grouping in a BOM view.
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub(super) struct Format {
    pub name: String,
    field_delimiter: String,
    string_delimiter: String,
    ref_delimiter: String,
    ref_range_delimiter: String,
    keep_line_breaks: bool,
    keep_tabs: bool,
    include_byte_order_mark: bool,
}

impl Default for Format {
    fn default() -> Self {
        Self {
            name: "CSV".into(),
            field_delimiter: ",".into(),
            string_delimiter: "\"".into(),
            ref_delimiter: ",".into(),
            ref_range_delimiter: String::new(),
            keep_line_breaks: false,
            keep_tabs: false,
            include_byte_order_mark: false,
        }
    }
}

pub(super) struct Formats {
    choices: Vec<Format>,
    active: Format,
    pub open: bool,
    pub deleting: bool,
}
impl Formats {
    pub fn load(sheet: &Value) -> Self {
        let mut formats = vec![];
        let saved = std::iter::once(&sheet["bom_fmt_settings"])
            .chain(sheet["bom_fmt_presets"].as_array().into_iter().flatten())
            .filter_map(|v| {
                let mut f = Format::deserialize_object(v)?;
                if v["name"].as_str().unwrap_or("").trim().is_empty() {
                    f.name = "Project format".into();
                }
                Some(f)
            });
        for f in saved.chain([
            Format::default(),
            Format {
                name: "TSV".into(),
                field_delimiter: "\t".into(),
                string_delimiter: String::new(),
                ..Format::default()
            },
            Format {
                name: "Semicolons".into(),
                field_delimiter: ";".into(),
                string_delimiter: "'".into(),
                ..Format::default()
            },
        ]) {
            if !formats.contains(&f) {
                formats.push(f)
            }
        }
        Self {
            active: formats[0].clone(),
            choices: formats,
            open: false,
            deleting: false,
        }
    }
    pub fn current(&self) -> &Format {
        &self.active
    }
    pub fn next(&mut self) {
        self.choices.rotate_left(1);
        self.active = self.choices[0].clone();
    }
}
impl Format {
    fn deserialize_object(v: &Value) -> Option<Self> {
        v.as_object()?;
        serde_json::from_value(v.clone()).ok()
    }
    pub fn extension(&self) -> &'static str {
        if self.field_delimiter == "\t" {
            "tsv"
        } else {
            "csv"
        }
    }
    pub fn description(&self) -> String {
        format!(
            "Next export format · {} · separator {:?} · quotes {:?} · refs {:?} · range {:?}{}",
            self.name,
            self.field_delimiter,
            self.string_delimiter,
            self.ref_delimiter,
            self.ref_range_delimiter,
            if self.include_byte_order_mark {
                " · UTF-8 BOM"
            } else {
                ""
            }
        )
    }
    pub fn header(&self) -> String {
        if self.include_byte_order_mark {
            "\u{feff}".into()
        } else {
            String::new()
        }
    }
    pub fn line(&self, cells: impl Iterator<Item = String>) -> String {
        let q = &self.string_delimiter;
        let mut line = String::new();
        for (i, mut cell) in cells.enumerate() {
            if i > 0 {
                line.push_str(&self.field_delimiter)
            }
            cell.retain(|c| match c {
                '\r' | '\n' => self.keep_line_breaks,
                '\t' => self.keep_tabs,
                _ => true,
            });
            if q.is_empty() {
                line.push_str(&cell)
            } else {
                line.push_str(q);
                line.push_str(&cell.replace(q, &q.repeat(2)));
                line.push_str(q);
            }
        }
        line.push('\n');
        line
    }
    pub fn references(&self, refs: &[&str]) -> String {
        if self.ref_range_delimiter.is_empty() {
            return refs.join(&self.ref_delimiter);
        }
        fn split(r: &str) -> Option<(&str, u64)> {
            let prefix = r.trim_end_matches(|c: char| c.is_ascii_digit());
            Some((prefix, r[prefix.len()..].parse().ok()?))
        }
        let mut out = Vec::new();
        let mut i = 0;
        while i < refs.len() {
            let mut end = i + 1;
            if let Some((prefix, n)) = split(refs[i]) {
                while end < refs.len()
                    && n.checked_add((end - i) as u64)
                        .is_some_and(|next| split(refs[end]) == Some((prefix, next)))
                {
                    end += 1
                }
            }
            if end - i >= 3 {
                out.push(format!(
                    "{}{}{}",
                    refs[i],
                    self.ref_range_delimiter,
                    refs[end - 1]
                ));
            } else {
                out.extend(refs[i..end].iter().map(|r| r.to_string()));
            }
            i = end;
        }
        out.join(&self.ref_delimiter)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn project_format_precedes_named_and_builtin_formats() {
        let mut list = Formats::load(
            &json!({"bom_fmt_settings":{"name":"CSV"},"bom_fmt_presets":[{"name":"Assembly","ref_delimiter":" | ","ref_range_delimiter":"..","include_byte_order_mark":true,"keep_line_breaks":true,"keep_tabs":true}]}),
        );
        assert_eq!(list.current(), &Format::default());
        list.next();
        let f = list.current();
        assert_eq!(
            f.references(&["R8", "R9", "R10", "R12", "R13", "C14", "C15", "C16", "U?"]),
            "R8..R10 | R12 | R13 | C14..C16 | U?"
        );
        assert_eq!(
            f.header() + &f.line(["a\"b\nc\t".into()].into_iter()),
            "\u{feff}\"a\"\"b\nc\t\"\n"
        );
        list.next();
        assert_eq!(list.current().extension(), "tsv");
        assert_eq!(
            list.current().line(["a\tb".into(), "Ω".into()].into_iter()),
            "ab\tΩ\n"
        );
        list.next();
        assert_eq!(
            list.current().line(["a'b".into(), "".into()].into_iter()),
            "'a''b';''\n"
        );
        list.next();
        assert_eq!(list.current(), &Format::default());
    }
}

#[test]
#[ignore = "set KICAD_TEST_SHEET and KICAD_CLI to compare all export formats with KiCad"]
fn compare_kicad_formats() {
    use super::*;
    use serde_json::json;
    let root = PathBuf::from(std::env::var_os("KICAD_TEST_SHEET").unwrap());
    let tree = schematic_hierarchy::HierarchyTree::from_root(&root).unwrap();
    let sheets: Vec<_> = tree
        .unique_files()
        .into_iter()
        .map(|f| {
            (
                f.clone(),
                sexpr::parse(&std::fs::read_to_string(f).unwrap()).unwrap(),
            )
        })
        .collect();
    let (symbols, parts) = collect(
        &sheets,
        |f| {
            tree.find_by_file(f)
                .into_iter()
                .map(|n| tree.kicad_instance_path(n))
                .collect()
        },
        &root.file_stem().unwrap().to_string_lossy(),
    );
    let mut table = Table::new(
        root.clone(),
        symbols,
        parts,
        &json!({"group_symbols":true,"fields_ordered":[
            {"name":"Reference"},{"name":"Value","group_by":true},{"name":"Footprint","group_by":true},{"name":QUANTITY,"label":"Qty"}
        ]}),
    );
    let path = std::env::temp_dir().join(format!("bom-compare-{}.csv", std::process::id()));
    for name in ["CSV", "TSV", "Semicolons", "Ranges"] {
        let mut cli = std::process::Command::new(std::env::var_os("KICAD_CLI").unwrap());
        cli.args([
            "sch",
            "export",
            "bom",
            "--group-by",
            "Value,Footprint",
            "--fields",
            "Reference,Value,Footprint,QUANTITY",
            "--labels",
            "Reference,Value,Footprint,Qty",
        ]);
        if name == "Ranges" {
            table.formats = Formats::load(
                &json!({"bom_fmt_settings":{"name":"Ranges","ref_delimiter":"|","ref_range_delimiter":"~","include_byte_order_mark":true}}),
            );
            cli.args([
                "--ref-delimiter",
                "|",
                "--ref-range-delimiter",
                "~",
                "--include-byte-order-mark",
            ]);
        } else {
            cli.args(["--format-preset", name]);
        }
        assert!(
            cli.arg("-o")
                .arg(&path)
                .arg(&root)
                .status()
                .unwrap()
                .success()
        );
        let expected = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let actual = table.csv();
        assert_eq!(table.formats.current().name, name);
        assert_eq!(actual.lines().count(), expected.lines().count());
        for (i, (a, b)) in actual.lines().zip(expected.lines()).enumerate() {
            assert_eq!(a, b, "{name} row {}", i + 1);
        }
        table.formats.next();
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::editors::pane) enum Field {
    Name,
    Columns,
    Quotes,
    References,
    Range,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::editors::pane) enum Command {
    Toggle,
    Edit(Field),
    Tabs,
    Lines,
    Mark,
    Save,
    Delete,
}

impl Formats {
    pub fn text(&self, field: Field) -> String {
        let f = &self.active;
        match field {
            Field::Name => return f.name.clone(),
            Field::Columns => &f.field_delimiter,
            Field::Quotes => &f.string_delimiter,
            Field::References => &f.ref_delimiter,
            Field::Range => &f.ref_range_delimiter,
        }
        .replace('\\', "\\\\")
        .replace('\t', "\\t")
    }
    pub fn set(&mut self, field: Field, text: String) {
        let f = &mut self.active;
        let dest = match field {
            Field::Name => {
                f.name = text.trim().to_owned();
                return;
            }
            Field::Columns => &mut f.field_delimiter,
            Field::Quotes => &mut f.string_delimiter,
            Field::References => &mut f.ref_delimiter,
            Field::Range => &mut f.ref_range_delimiter,
        };
        dest.clear();
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            match (c, chars.peek()) {
                ('\\', Some('t')) => {
                    dest.push('\t');
                    chars.next();
                }
                ('\\', Some('\\')) => {
                    dest.push('\\');
                    chars.next();
                }
                _ => dest.push(c),
            }
        }
    }
    pub fn flags(&self) -> (bool, bool, bool) {
        (
            self.active.keep_tabs,
            self.active.keep_line_breaks,
            self.active.include_byte_order_mark,
        )
    }
    fn project(&self, original: &[u8], delete: bool) -> Result<Value, String> {
        let mut project: Value =
            serde_json::from_slice(original).map_err(|_| "Cannot read this project")?;
        let sheet = project
            .get_mut("schematic")
            .filter(|v| v.is_object())
            .ok_or("Missing schematic settings")?;
        let name = self.active.name.as_str();
        if name.is_empty()
            || ["CSV", "TSV", "Semicolons"]
                .iter()
                .any(|n| n.eq_ignore_ascii_case(name))
        {
            return Err("Give your format a name different from the built-in formats".into());
        }
        if !delete && self.active.field_delimiter.is_empty() {
            return Err("Choose a column separator".into());
        }
        if sheet
            .get("bom_fmt_settings")
            .is_some_and(|s| !s.is_object())
        {
            return Err("Invalid project format".into());
        }
        let presets = sheet
            .as_object_mut()
            .unwrap()
            .entry("bom_fmt_presets")
            .or_insert_with(|| Value::Array(vec![]))
            .as_array_mut()
            .ok_or("Invalid format presets")?;
        let found = presets.iter().position(|v| v["name"] == name);
        if delete {
            presets.remove(found.ok_or("No saved format by that name")?);
            if sheet["bom_fmt_settings"]["name"] == name {
                sheet["bom_fmt_settings"]["name"] = Value::String(String::new());
            }
        } else {
            let data = serde_json::to_value(&self.active).map_err(|e| e.to_string())?;
            let merge = |dest: &mut Value| {
                if dest.is_null() {
                    *dest = data.clone()
                } else if let Some(map) = dest.as_object_mut() {
                    map.extend(data.as_object().unwrap().clone())
                }
            };
            if let Some(index) = found {
                merge(&mut presets[index])
            } else {
                presets.push(data.clone())
            }
            merge(&mut sheet["bom_fmt_settings"]);
        }
        Ok(project)
    }
}
impl super::Table {
    pub(super) fn format_command(&mut self, cmd: Command) -> Result<(), String> {
        let formats = &mut self.formats;
        match cmd {
            Command::Toggle => formats.open ^= true,
            Command::Edit(field) => {
                self.typing = Some((
                    super::Typing::Format(field),
                    super::TextBox::line(formats.text(field)),
                ))
            }
            Command::Tabs => formats.active.keep_tabs ^= true,
            Command::Lines => formats.active.keep_line_breaks ^= true,
            Command::Mark => formats.active.include_byte_order_mark ^= true,
            Command::Save | Command::Delete => {
                let delete = cmd == Command::Delete;
                let project = formats.project(&self.views.original, delete)?;
                if delete && !std::mem::take(&mut formats.deleting) {
                    formats.deleting = true;
                    return Err("Click Delete format again to confirm".into());
                }
                let mut bytes = serde_json::to_vec_pretty(&project).map_err(|e| e.to_string())?;
                bytes.push(b'\n');
                crate::engine::replace_unchanged(
                    &self.root.with_extension("kicad_pro"),
                    &self.views.original,
                    &bytes,
                )
                .map_err(|e| e.to_string())?;
                self.views.original = bytes;
                *formats = Formats::load(&project["schematic"]);
                formats.open = true;
                self.note = if delete {
                    "Format removed"
                } else {
                    "Export format saved to project"
                }
                .into();
            }
        }
        Ok(())
    }
}

#[test]
fn format_save_update_delete_preserves_other_project_settings() {
    use serde_json::json;
    let project = json!({"schematic":{"bom_settings":{"name":"My view"},"bom_fmt_settings":{"future":3},"bom_fmt_presets":[{"name":"Shop","extra":true}]}});
    let bytes = serde_json::to_vec(&project).unwrap();
    let mut list = Formats::load(&project["schematic"]);
    list.set(Field::Name, "TSV".into());
    assert!(list.project(&bytes, false).is_err());
    list.set(Field::Name, "Shop".into());
    list.set(Field::Columns, r"\t".into());
    list.set(Field::References, ", ".into());
    list.set(Field::Range, r"\\t".into());
    assert_eq!(list.text(Field::Range), r"\\t");
    let saved = list.project(&bytes, false).unwrap();
    let sheet = &saved["schematic"];
    assert_eq!(sheet["bom_fmt_settings"]["future"], 3);
    assert_eq!(sheet["bom_settings"], project["schematic"]["bom_settings"]);
    assert_eq!(sheet["bom_fmt_presets"][0]["extra"], true);
    assert_eq!(sheet["bom_fmt_presets"][0]["field_delimiter"], "\t");
    assert_eq!(Formats::load(sheet).current(), list.current());
    let removed = list
        .project(&serde_json::to_vec(&saved).unwrap(), true)
        .unwrap();
    assert_eq!(removed["schematic"]["bom_fmt_presets"], json!([]));
    assert_eq!(removed["schematic"]["bom_fmt_settings"]["name"], "");
    assert_eq!(
        list.project(&serde_json::to_vec(&removed).unwrap(), false)
            .unwrap()["schematic"]["bom_fmt_presets"][0]["name"],
        "Shop"
    );
}
