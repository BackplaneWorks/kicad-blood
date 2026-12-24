//! Compute shown field values without replacing editable expressions. A shared
//! sheet can give the same symbol different references in different instances.
use super::{HashMap, PathBuf, REFERENCE, Sexpr, Table};
use serde_json::Value;
use std::borrow::Cow;

#[derive(Default)]
pub(super) struct Variables {
    addresses: std::cell::OnceCell<HashMap<String, (usize, usize)>>,
    project: HashMap<String, String>,
    // The manager may already be editing an entirely different variant.
    descriptions: HashMap<String, String>,
    places: HashMap<String, crate::engine::Place>,
    titles: HashMap<PathBuf, HashMap<String, String>>,
}
impl Variables {
    pub(super) fn set_places(&mut self, tree: &crate::editors::schematic_hierarchy::HierarchyTree) {
        self.places = tree
            .nodes
            .iter()
            .filter(|n| !n.looped)
            .filter_map(|n| {
                let place = super::super::sheet_pages::place(tree, &n.instance_path)?;
                Some((tree.kicad_instance_path(n), place))
            })
            .collect();
    }

    pub(super) fn load(sheets: &[(PathBuf, Sexpr)], project: &Value) -> Self {
        let mut titles = HashMap::new();
        for (file, sheet) in sheets {
            let mut fields = HashMap::new();
            let block = sheet.get("title_block");
            for (key, name) in [
                ("title", "TITLE"),
                ("date", "ISSUE_DATE"),
                ("rev", "REVISION"),
                ("company", "COMPANY"),
            ] {
                fields.insert(
                    name.to_owned(),
                    block
                        .and_then(|b| b.get(key))
                        .map(|v| v.arg(0))
                        .unwrap_or_default(),
                );
            }
            for i in 1..=9 {
                fields.insert(format!("COMMENT{i}"), String::new());
            }
            if let Some(block) = block {
                for c in block.all("comment") {
                    fields.insert(format!("COMMENT{}", c.arg(0)), c.arg(1));
                }
            }
            titles.insert(file.clone(), fields);
        }
        Self {
            project: crate::engine::of_project(project).into_iter().collect(),
            descriptions: project["schematic"]["variants"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| {
                    let name = v["name"].as_str()?;
                    if name.is_empty() {
                        return None;
                    }
                    Some((
                        name.to_owned(),
                        v["description"].as_str().unwrap_or_default().to_owned(),
                    ))
                })
                .collect(),
            addresses: Default::default(),
            places: HashMap::new(),
            titles,
        }
    }
}

impl Table {
    fn variable(&self, p: usize, name: &str) -> Option<String> {
        let Some((address, token)) = name.split_once(':') else {
            return self.unit_variable(p, 0, name);
        };
        // Explicit requests for another assembly need a separate set of
        // field overrides. Preserve them rather than show the wrong part.
        let key = match token.split_once(':') {
            Some((key, variant)) if variant == self.variant => key,
            Some(_) => return None,
            None => token,
        };
        let addresses = self.variables.addresses.get_or_init(|| {
            let mut map = HashMap::new();
            for (i, part) in self.parts.iter().enumerate() {
                map.entry(part.reference.clone()).or_insert((i, 0));
                for (u, &index) in part.symbols.iter().enumerate() {
                    if let Some((reference, _)) = part.unit_refs.get(u) {
                        map.entry(reference.clone()).or_insert((i, u));
                    }
                    let uuid = &self.symbols[index].uuid;
                    if !uuid.is_empty() {
                        let path = part.instances[u].trim_matches('/');
                        map.insert(format!("{path}/{uuid}"), (i, u));
                    }
                }
            }
            map
        });
        let Some(&(other, unit)) = addresses.get(address.trim_start_matches('/')) else {
            // Keep literal fields containing a colon and unsupported tokens.
            return self.unit_variable(p, 0, name);
        };
        self.unit_variable(other, unit, key).or_else(|| {
            Some(format!(
                "<Unresolved: {}:{key}>",
                self.parts[other].reference
            ))
        })
    }

    fn unit_variable(&self, p: usize, unit: usize, name: &str) -> Option<String> {
        let part = &self.parts[p];
        let index = *part.symbols.get(unit)?;
        let symbol = &self.symbols[index];
        let file = &symbol.file;
        let field = |key: &str| {
            self.columns
                .iter()
                .position(|c| c.name.eq_ignore_ascii_case(key))
                .map(|c| self.of_symbol(index, c))
        };
        // A field defined only on a different symbol must not shadow
        // this sheet's title or a project variable.
        if name.eq_ignore_ascii_case(REFERENCE) {
            return Some(
                part.unit_refs
                    .get(unit)
                    .map_or(&part.reference, |u| &u.0)
                    .clone(),
            );
        }
        if let Some((c, _)) = self.columns.iter().enumerate().find(|(c, column)| {
            column.name.eq_ignore_ascii_case(name)
                && (symbol.values.contains_key(column.filed())
                    || self.changed.contains_key(&(index, *c)))
        }) {
            return Some(self.of_symbol(index, c).to_owned());
        }
        match name {
            "#" | "##" | "SHEETNAME" | "SHEETPATH" => {
                let place = self.variables.places.get(part.instances.get(unit)?)?;
                Some(
                    match name {
                        "#" => &place.page,
                        "##" => &place.count,
                        "SHEETNAME" => &place.name,
                        _ => &place.path,
                    }
                    .clone(),
                )
            }
            "PROJECTNAME" => Some(self.root.file_stem()?.to_string_lossy().into_owned()),
            "FILENAME" => Some(file.file_name()?.to_string_lossy().into_owned()),
            "FILEPATH" => Some(file.display().to_string()),
            "VARIANT" | "VARIANTNAME" => Some(self.variant.clone()),
            "VARIANT_DESC" => Some(
                self.variables
                    .descriptions
                    .get(&self.variant)
                    .cloned()
                    .unwrap_or_default(),
            ),
            "SIM.DEVICE" | "SIM.TYPE" | "SIM.PINS" | "SIM.PARAMS" | "SIM.LIBRARY" | "SIM.NAME" => {
                Some(String::new())
            }
            "FOOTPRINT_LIBRARY" | "FOOTPRINT_NAME" => {
                let footprint = field("Footprint")?;
                let (lib, item) = footprint.split_once(':').unwrap_or((footprint, ""));
                Some(
                    if name == "FOOTPRINT_LIBRARY" {
                        lib
                    } else {
                        item
                    }
                    .to_owned(),
                )
            }
            _ => self
                .variables
                .titles
                .get(file)
                .and_then(|vars| vars.get(name))
                .cloned()
                .or_else(|| self.variables.project.get(name).cloned()),
        }
    }

    pub(super) fn resolved(&self, p: usize, c: usize) -> Cow<'_, str> {
        let raw = self.of_part(p, c);
        if !raw.contains("${") && !raw.contains("@{") {
            return Cow::Borrowed(raw);
        }
        // Keep a self-referential project variable from multiplying output
        // on every expansion pass. Preserve the original if it exceeds budget.
        let remaining = std::cell::Cell::new(1usize << 20);
        let overflow = std::cell::Cell::new(false);
        let value = crate::engine::expand_text(raw, &|name| {
            if overflow.get() {
                return None;
            }
            let text = self.variable(p, name)?;
            if let Some(left) = remaining.get().checked_sub(text.len()) {
                remaining.set(left);
                Some(text)
            } else {
                overflow.set(true);
                None
            }
        });
        if overflow.get() {
            Cow::Borrowed(raw)
        } else {
            let file = self.parts[p].symbols.first().map_or(&self.root, |&i| &self.symbols[i].file);
            Cow::Owned(crate::engine::evaluate_text(value, file))
        }
    }

    pub(super) fn export_values(&self, parts: &[usize], c: usize) -> String {
        let mut values: Vec<_> = parts
            .iter()
            .map(|&p| self.resolved(p, c))
            .filter(|s| !s.is_empty())
            .collect();
        values.sort_unstable();
        values.dedup();
        values.join(",")
    }
}

#[cfg(test)]
mod tests {
    use super::super::{collect_project, sexpr};
    use super::{PathBuf, Table, Variables};
    use serde_json::json;

    #[test]
    #[ignore = "Blood EvaluateText dispatch"]
    fn export_evaluates_formulas_without_replacing_field_sources() {
        let file = PathBuf::from("root.kicad_sch");
        let sheet = sexpr::parse(
            r#"(kicad_sch (symbol (uuid "x") (property "Reference" "R1")
                (property "Value" "@{3*4}k")))"#,
        ).unwrap();
        let sheets = vec![(file.clone(), sheet)];
        let (symbols, parts) = collect_project(&sheets, |_| vec!["/root".into()], "root", &json!({}));
        let mut table = Table::new(file, symbols, parts,
            &json!({"fields_ordered":[{"name":"Reference"},{"name":"Value"}]}));
        table.arrange();
        assert_eq!(table.resolved(0, 1), "12k");
        assert!(table.csv().contains("12k"));
        assert_eq!(table.of_part(0, 1), "@{3*4}k");
    }

    #[test]
    fn export_uses_selected_variant_even_while_drafting_another() {
        let file = PathBuf::from("root.kicad_sch");
        let sheet = sexpr::parse(
            r#"(kicad_sch
            (symbol (uuid "x") (property "Reference" "R1")
             (property "Value" "${VARIANT}/${VARIANTNAME}/${VARIANT_DESC}")))"#,
        )
        .unwrap();
        let sheets = vec![(file.clone(), sheet)];
        let (symbols, parts) =
            collect_project(&sheets, |_| vec!["/root".into()], "root", &json!({}));
        let mut table = Table::new(
            file,
            symbols,
            parts,
            &json!({"fields_ordered":[{"name":"Reference"},{"name":"Value"}]}),
        );
        table.variables = Variables::load(
            &sheets,
            &json!({"schematic":{"variants":[
                {"name":"A","description":"Production"},{"name":"B","description":"Test"}
            ]}}),
        );
        table.manager.description = "Draft".into();
        for (name, expected) in [("A", "A/A/Production"), ("B", "B/B/Test"), ("", "//")] {
            table.variant = name.into();
            table.arrange();
            assert_eq!(table.resolved(0, 1), expected);
            assert!(table.csv().contains(expected));
        }
    }

    #[test]
    fn group_by_expansion_but_edit_original() {
        let file = PathBuf::from("root.kicad_sch");
        let sheet=sexpr::parse(r#"(kicad_sch (title_block (rev "B"))
          (symbol (uuid "x") (property "Reference" "R1") (property "Value" "${Sim.Params}") (property "Sim.Params" "10k") (property "Part" "${PREFIX}-${REFERENCE}-${REVISION}"))
          (symbol (uuid "y") (property "Reference" "R2") (property "Value" "${Sim.Params}") (property "Sim.Params" "20k") (property "Part" "${PREFIX}-${REFERENCE}-${REVISION}")))"#).unwrap();
        let sheets = vec![(file.clone(), sheet)];
        let (symbols, parts) =
            collect_project(&sheets, |_| vec!["/root".into()], "root", &json!({}));
        let mut table = Table::new(
            file,
            symbols,
            parts,
            &json!({"fields_ordered":[{"name":"Reference"},{"name":"Value","group_by":true},{"name":"Part"}],"group_symbols":true}),
        );
        table.variables = Variables::load(
            &sheets,
            &json!({"text_variables":{"PREFIX":"${PROJECTNAME}"}}),
        );
        assert_eq!(table.rows.len(), 2);
        assert!(table.csv().contains("\"R2\",\"20k\",\"root-R2-B\""));
        assert_eq!(table.of_part(0, 1), "${Sim.Params}");
        let params = table
            .columns
            .iter()
            .position(|c| c.name == "Sim.Params")
            .unwrap();
        table.step(|t| t.put(0, params, "20k"));
        let csv = table.export_csv();
        assert_eq!(table.rows.len(), 1);
        assert!(csv.contains("\"R1,R2\",\"20k\",\"root-R1-B,root-R2-B\""));
        assert_eq!(table.of_part(0, 1), "${Sim.Params}");
    }
}

#[test]
#[ignore = "KICAD_TEST_SHEET points to QPP root"]
fn qpp_channel_paths() {
    use crate::editors::{schematic_hierarchy::HierarchyTree, sexpr};
    use serde_json::json;
    let root = PathBuf::from(std::env::var_os("KICAD_TEST_SHEET").unwrap());
    let tree = HierarchyTree::from_root(&root).unwrap();
    let sheets: Vec<_> = tree
        .unique_files()
        .into_iter()
        .map(|f| {
            let sheet = sexpr::parse(&std::fs::read_to_string(&f).unwrap()).unwrap();
            (f, sheet)
        })
        .collect();
    let copies = |file: &std::path::Path| {
        tree.find_by_file(file)
            .into_iter()
            .map(|n| tree.kicad_instance_path(n))
            .collect()
    };
    let (symbols, parts) =
        super::collect_project(&sheets, copies, "quad_power_profiler", &Value::Null);
    let mut table = Table::new(
        root,
        symbols,
        parts,
        &json!({"fields_ordered":[{"name":"Reference"},{"name":"Value"}]}),
    );
    table.variables.set_places(&tree);
    let raw = "${#}/${##} ${SHEETNAME} ${SHEETPATH}";
    let mut shared = None;
    for channel in 1..=4 {
        let reference = format!("D{}14", channel + 1);
        let p = table
            .parts
            .iter()
            .position(|p| p.reference == reference)
            .unwrap();
        let symbol = table.parts[p].symbols[0];
        let address = format!(
            "{}/{}",
            table.parts[p].instances[0], table.symbols[symbol].uuid
        );
        assert_eq!(
            table.variable(0, &format!("{address}:REFERENCE")),
            Some(reference.clone())
        );
        assert_eq!(
            table.variable(0, &format!("{reference}:SHEETPATH")),
            Some(format!("/Channel {channel}/"))
        );
        assert_eq!(*shared.get_or_insert(symbol), symbol);
        table.changed.insert((symbol, 1), raw.into());
        assert_eq!(
            table.resolved(p, 1),
            format!("{}/12 Channel {channel} /Channel {channel}/", channel + 1)
        );
        assert_eq!(table.of_part(p, 1), raw);
    }
    table.arrange();
    let csv = table.csv();
    for channel in 1..=4 {
        assert!(csv.contains(&format!("Channel {channel} /Channel {channel}/")));
    }
}

#[test]
fn cross_part_fields_follow_pending_edits() {
    use crate::editors::sexpr;
    use serde_json::json;
    let file = PathBuf::from("root.kicad_sch");
    let sheet = sexpr::parse(r#"(kicad_sch
        (symbol (uuid "x") (property "Reference" "R1") (property "Value" "${R2:Value} ${/root/y:REFERENCE}"))
        (symbol (uuid "y") (property "Reference" "R2") (property "Value" "10k")))"#).unwrap();
    let (symbols, parts) = super::collect_project(
        &[(file.clone(), sheet)],
        |_| vec!["/root".into()],
        "root",
        &Value::Null,
    );
    let mut table = Table::new(
        file,
        symbols,
        parts,
        &json!({"fields_ordered":[{"name":"Reference"},{"name":"Value"}]}),
    );
    assert_eq!(table.resolved(0, 1), "10k R2");
    table.step(|t| t.put(1, 1, "20k"));
    assert_eq!(table.resolved(0, 1), "20k R2");
    assert!(table.csv().contains("20k R2"));
    assert_eq!(table.of_part(0, 1), "${R2:Value} ${/root/y:REFERENCE}");
}
