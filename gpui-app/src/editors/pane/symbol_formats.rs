//! Export formatting is independent of the columns and grouping in a BOM view.
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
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

pub(super) struct Formats(Vec<Format>);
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
        Self(formats)
    }
    pub fn current(&self) -> &Format {
        &self.0[0]
    }
    pub fn next(&mut self) {
        self.0.rotate_left(1)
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
