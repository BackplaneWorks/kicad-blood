//! KiCad assembly variants belong to a symbol's sheet instance. Several
//! rows can therefore rewrite distinct paths in the same symbol in one edit.
use super::{BOM, MARKS, REFERENCE, Sexpr, Symbol, Table, atom, list, mark_of, quote, read_symbol};
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Target {
    owner: String,
    path: Sexpr,
    legacy: bool,
    pub(super) definition: Option<std::sync::Arc<Sexpr>>,
    replacement: HashMap<String, String>,
    base: HashMap<String, String>,
}

pub(super) fn names(sheet: &serde_json::Value) -> Vec<String> {
    sheet["variants"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v["name"].as_str())
        .filter(|n| !n.is_empty())
        .map(str::to_owned)
        .collect()
}
fn named(node: &Sexpr, name: &str) -> bool {
    node.get("name").is_some_and(|n| n.arg(0) == name)
}
fn flag(value: &Sexpr, key: &str, on: &str, legacy: bool) -> bool {
    (value.arg(0) == on) ^ (legacy && key == BOM)
}

/// The first four MARKS are DNP, BOM, board and simulation. Position
/// file exclusion belongs to the symbol alone.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Inherited([bool; 4]);
#[path = "area_marks.rs"]
mod area_marks;
pub(super) use area_marks::Areas;

impl Inherited {
    pub(super) fn value(self, column: &str) -> Option<&'static str> {
        MARKS
            .iter()
            .zip(self.0)
            .find_map(|(mark, on)| (on && mark.column == column).then_some(mark.says))
    }
    pub(super) fn common(self, other: Self) -> Self {
        Self(std::array::from_fn(|i| self.0[i] && other.0[i]))
    }
}

/// Each sheet block is in the parent file. Index its settings by the
/// full path to the child, then fold ancestor settings from the root down.
pub(super) fn sheet_flags(
    sheets: &[(PathBuf, Sexpr)],
    copies: &impl Fn(&Path) -> Vec<String>,
    project: &str,
    variant: &str,
) -> HashMap<String, Inherited> {
    let mut direct = HashMap::new();
    for (file, sheet) in sheets {
        let parents = copies(file);
        let legacy = sheet
            .get("version")
            .and_then(|v| v.num(0))
            .is_some_and(|v| v < 20260306.);
        let areas = Areas::read(sheet);
        for block in sheet.all("sheet") {
            let Some(uuid) = block.get("uuid").map(|u| u.arg(0)) else {
                continue;
            };
            for parent in &parents {
                let parent = parent.trim_end_matches('/');
                let overrides = if variant.is_empty() {
                    None
                } else {
                    block
                        .get("instances")
                        .into_iter()
                        .flat_map(|n| n.all("project"))
                        .flat_map(|owner| owner.all("path").map(move |p| (owner, p)))
                        .filter(|(_, p)| p.arg(0).trim_end_matches('/') == parent)
                        .min_by_key(|(o, _)| o.arg(0) != project)
                        .and_then(|(_, p)| p.all("variant").find(|v| named(v, variant)))
                };
                let flags = Inherited(std::array::from_fn(|i| {
                    let m = &MARKS[i];
                    if let Some(value) = overrides.and_then(|v| v.get(m.key)) {
                        flag(value, m.column, m.on, legacy)
                    } else {
                        block.get(m.key).is_some_and(|v| v.arg(0) == m.on)
                    }
                }));
                direct.insert(format!("{parent}/{uuid}"), areas.block(block, flags));
            }
        }
    }
    let mut paths = direct.keys().cloned().collect::<Vec<_>>();
    paths.sort_unstable();
    for path in paths {
        if let Some((parent, _)) = path.rsplit_once('/') {
            if let Some(above) = direct.get(parent).copied() {
                let flags = direct.get_mut(&path).unwrap();
                for (f, inherited) in flags.0.iter_mut().zip(above.0) {
                    *f |= inherited;
                }
            }
        }
    }
    direct
}

pub(super) fn read(
    file: &Path,
    sheet: &Sexpr,
    node: &Sexpr,
    project: &str,
    here: &str,
    variant: &str,
) -> Symbol {
    let mut result = read_symbol(file, node);
    let Some(instances) = node.get("instances") else {
        return result;
    };
    let candidates = instances
        .all("project")
        .flat_map(|owner| owner.all("path").map(move |p| (owner, p)))
        .filter(|(_, p)| p.arg(0).trim_end_matches('/') == here.trim_end_matches('/'));
    let Some((owner, path)) = candidates.min_by_key(|(o, _)| o.arg(0) != project) else {
        return result;
    };
    let legacy = sheet
        .get("version")
        .and_then(|v| v.num(0))
        .is_some_and(|v| v < 20260306.);
    result.target = Some(Target {
        owner: owner.arg(0),
        path: path.clone(),
        legacy,
        definition: None,
        replacement: HashMap::new(),
        base: result.values.clone(),
    });
    if let Some(v) = path.all("variant").find(|v| named(v, variant)) {
        for m in &MARKS {
            if let Some(value) = v.get(m.key) {
                if flag(value, m.column, m.on, legacy) {
                    result.values.insert(m.column.into(), m.says.into());
                } else {
                    result.values.remove(m.column);
                }
            }
        }
        for field in v.all("field") {
            if let (Some(name), Some(value)) = (field.get("name"), field.get("value")) {
                let name = name.arg(0);
                if name != REFERENCE && mark_of(&name).is_none() {
                    result.values.insert(name, value.arg(0));
                }
            }
        }
    }
    result
}

impl Target {
    fn update(
        &self,
        node: &mut Sexpr,
        variant: &str,
        texts: Vec<(&str, &str)>,
    ) -> Result<(), String> {
        let path = node
            .get_mut("instances")
            .and_then(|i| {
                i.items_mut()
                    .iter_mut()
                    .find(|n| n.key() == "project" && n.arg(0) == self.owner)
            })
            .and_then(|owner| owner.items_mut().iter_mut().find(|n| **n == self.path))
            .ok_or("The variant changed on disk. Reopen the table")?;
        let mut v = path
            .all("variant")
            .find(|n| named(n, variant))
            .cloned()
            .unwrap_or_else(|| list("variant", [list("name", [quote(variant)])]));
        for (name, text) in texts {
            let inherit = self
                .replacement
                .get(name)
                .or_else(|| self.base.get(name))
                .map_or("", String::as_str)
                == text;
            if let Some(m) = mark_of(name) {
                v.items_mut().retain(|n| n.key() != m.key);
                if !inherit {
                    let on = (!text.is_empty()) ^ (self.legacy && name == BOM);
                    v.set(list(m.key, [atom(if on { m.on } else { m.off })]));
                }
            } else {
                v.items_mut()
                    .retain(|n| n.key() != "field" || !named(n, name));
                if !inherit {
                    v.items_mut().push(list(
                        "field",
                        [list("name", [quote(name)]), list("value", [quote(text)])],
                    ));
                }
            }
        }
        path.items_mut()
            .retain(|n| n.key() != "variant" || !named(n, variant));
        if v.items().len() > 2 {
            path.items_mut().push(v);
        }
        Ok(())
    }
}
impl Table {
    pub(super) fn write_variant(
        &self,
        sheets: &[(PathBuf, Sexpr)],
    ) -> Result<HashMap<PathBuf, Vec<Sexpr>>, String> {
        let mut updated = BTreeMap::new();
        for (s, (renamed, texts)) in self.plan() {
            if !renamed.is_empty() {
                return Err("Rename fields in the base design".into());
            }
            let known = &self.symbols[s];
            let target = known
                .target
                .as_ref()
                .ok_or("Missing instance path for variant edit")?;
            let original = sheets
                .iter()
                .find(|(file, _)| *file == known.file)
                .and_then(|(_, sheet)| {
                    sheet
                        .all("symbol")
                        .find(|n| n.get("uuid").is_some_and(|u| u.arg(0) == known.uuid))
                })
                .filter(|n| read_symbol(&known.file, n).values == target.base)
                .ok_or("The base symbol changed. Reopen the table")?;
            let node = updated
                .entry((known.file.clone(), known.uuid.clone()))
                .or_insert_with(|| original.clone());
            target.update(node, &self.variant, texts)?;
        }
        let mut out = HashMap::<_, Vec<_>>::new();
        for ((file, _), node) in updated {
            out.entry(file).or_default().push(node);
        }
        Ok(out)
    }

    pub(super) fn export_path(&self) -> PathBuf {
        let ext = self.formats.current().extension();
        if self.variant.is_empty() {
            return self.root.with_extension(ext);
        }
        // Encode separators as well as literal percent signs to keep exports distinct.
        let suffix: String = self
            .variant
            .bytes()
            .map(|b| {
                if b.is_ascii_alphanumeric() || b == b'-' || b == b'_' {
                    (b as char).to_string()
                } else {
                    format!("%{b:02X}")
                }
            })
            .collect();
        let mut name = self.root.file_stem().unwrap_or_default().to_owned();
        name.push(format!("-{suffix}.{ext}"));
        self.root.with_file_name(name)
    }
}

/// Resolve each alternate library symbol once. Explicit instance field overrides win.
pub(super) fn resolve(symbols: &mut [Symbol], root: &Path, variant: &str) -> Result<(), String> {
    let alternate = |target: &Target| {
        target
            .path
            .all("variant")
            .find(|v| named(v, variant))
            .and_then(|v| v.get("symbol_override"))
            .map(|n| n.arg(0))
            .filter(|id| !id.is_empty())
    };
    let ids: std::collections::BTreeSet<_> = symbols
        .iter()
        .filter_map(|s| s.target.as_ref().and_then(alternate))
        .collect();
    if ids.is_empty() {
        return Ok(());
    }
    let defs: BTreeMap<_,_> = crate::engine::library_symbols(root, ids.iter().map(String::as_str))
        .into_iter().map(|(id, def)| (id, def.map(std::sync::Arc::new))).collect();
    for symbol in symbols {
        let Some(target) = symbol.target.as_mut() else {
            continue;
        };
        let Some(id) = alternate(target) else {
            continue;
        };
        let def = defs[&id]
            .as_ref()
            .map_err(|e| format!("Variant {variant}, {id}: {e}"))?;
        let v = target
            .path
            .all("variant")
            .find(|v| named(v, variant))
            .unwrap();
        target.definition = Some(def.clone());
        for field in def.all("property") {
            let name = field.arg(0);
            if name == REFERENCE || name.starts_with("ki_") {
                continue;
            }
            target.replacement.insert(name.clone(), field.arg(1));
            if !v.all("field").any(|f| named(f, &name)) {
                symbol.values.insert(name, field.arg(1));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::{DNP, collect_variant, sexpr};
    use super::*;
    use serde_json::Value;
    #[test]
    fn edits_merge_by_instance_without_touching_base() {
        let sheet=sexpr::parse(r#"(kicad_sch (version 20260722)
         (symbol (uuid "x") (property "Reference" "R1") (property "Value" "10k")
          (instances (project "p"
            (path "/a" (reference "R1") (variant (name "Alt") (dnp yes) (field (name "Value") (value "4k7"))))
            (path "/b" (reference "R2") (variant (name "Other") (dnp yes)))))))"#).unwrap();
        let mut sheets = vec![("file".into(), sheet)];
        let (symbols, parts) = collect_variant(
            &sheets,
            |_| vec!["/a".into(), "/b".into()],
            "p",
            &Value::Null,
            "Alt",
        );
        let mut t = Table::new("p.kicad_sch".into(), symbols, parts, &Value::Null);
        t.variant = "Alt".into();
        let val = t.columns.iter().position(|c| c.name == "Value").unwrap();
        let dnp = t.columns.iter().position(|c| c.name == DNP).unwrap();
        assert_eq!(t.of_part(0, val), "4k7");
        assert_eq!(t.of_part(1, val), "10k");
        t.changed.insert((0, val), "10k".into());
        t.changed.insert((0, dnp), "".into());
        t.changed.insert((1, val), "1k".into());
        let result = t.written(&sheets).unwrap();
        let edited = &result[Path::new("file")];
        assert_eq!(edited.len(), 1);
        let node = &edited[0];
        assert_eq!(read_symbol(Path::new("file"), node).values["Value"], "10k");
        let paths = node.at(&["instances", "project"]).unwrap();
        let mut paths = paths.all("path");
        assert!(paths.next().unwrap().get("variant").is_none());
        assert_eq!(paths.next().unwrap().all("variant").count(), 2);
        assert_eq!(
            read(Path::new("file"), &sheets[0].1, node, "p", "/b", "Alt").values["Value"],
            "1k"
        );
        sheets[0].1.set(node.clone());
        assert!(t.written(&sheets).is_err());
    }
    #[test]
    #[ignore = "KB_TEST_VARIANT points to KiCad issue25869.kicad_sch"]
    fn alternate_library_part() {
        let file = PathBuf::from(std::env::var_os("KB_TEST_VARIANT").unwrap());
        let sheet = sexpr::parse(&std::fs::read_to_string(&file).unwrap()).unwrap();
        let path = format!("/{}", sheet.get("uuid").unwrap().arg(0));
        let (mut symbols, parts) = collect_variant(
            &[(file.clone(), sheet)],
            |_| vec![path.clone()],
            "issue25869",
            &Value::Null,
            "Alt",
        );
        resolve(&mut symbols, file.parent().unwrap(), "Alt").unwrap();
        assert_eq!(symbols[0].values["Value"], "10K");
        assert_eq!(symbols[0].values["MPN"], "ALT-MPN-0603-10K");
        assert_eq!(
            symbols[0].values["Footprint"],
            "Resistor_SMD:R_0603_1608Metric"
        );
        let settings = serde_json::json!({"fields_ordered":[{"name":"Reference"},{"name":"Value"},{"name":"MPN"},{"name":"Footprint"}]});
        let mut t = Table::new(file, symbols, parts, &settings);
        t.variant = "Alt".into();
        assert_eq!(t.export_path().file_name().unwrap(), "issue25869-Alt.csv");
        if let Some(csv) = std::env::var_os("KB_VARIANT_CSV") {
            assert_eq!(t.csv(), std::fs::read_to_string(csv).unwrap());
        }
    }
}

#[cfg(test)]
mod inherited_tests {
    use super::super::{BOM, DNP, collect_variant, schematic_hierarchy, sexpr};
    use super::*;
    use serde_json::json;

    #[test]
    fn matching_unit_must_itself_pass_sheet_filters() {
        let root = sexpr::parse(
            r#"(kicad_sch (version 20260722)
            (sheet (uuid "a") (in_bom no))
            (sheet (uuid "b") (dnp yes)))"#,
        )
        .unwrap();
        let child = sexpr::parse(
            r#"(kicad_sch (version 20260722)
            (lib_symbols (symbol "x:Logic" (symbol "Logic_1_1") (symbol "Logic_2_1")))
            (symbol (lib_id "x:Logic") (uuid "x") (property "Reference" "U1")
                (instances (project "p"
                  (path "/r/a" (reference "U1") (unit 1))
                  (path "/r/b" (reference "U1") (unit 2))))))"#,
        )
        .unwrap();
        let sheets = vec![("root".into(), root), ("child".into(), child)];
        let (symbols, parts) = collect_variant(
            &sheets,
            |path| {
                if path == Path::new("root") {
                    vec!["/r".into()]
                } else {
                    vec!["/r/a".into(), "/r/b".into()]
                }
            },
            "p",
            &json!({}),
            "",
        );
        let mut t = Table::new("p".into(), symbols, parts, &json!({"filter_string":"U1B"}));
        assert_eq!(t.rows.len(), 1);
        assert!(t.parts[0].inherited.value(DNP).is_some());
        assert!(t.csv().contains("U1"));
        t.views.exclude_dnp = true;
        t.arrange();
        assert!(t.rows.is_empty());
        t.filter.clear();
        t.arrange();
        assert_eq!(t.rows.len(), 1);
        assert!(!t.csv().contains("U1"));
        t.listed = true;
        t.arrange();
        assert!(t.rows.is_empty());
        t.views.exclude_dnp = false;
        t.arrange();
        assert_eq!(t.rows.len(), 1);
        assert!(t.parts[0].inherited.value(DNP).is_some());
        t.listed = false;
        t.arrange();
        assert!(t.parts[0].inherited.value(DNP).is_none());
    }

    #[test]
    fn ancestors_and_repeated_sheets_do_not_stamp_symbol_values() {
        let root = sexpr::parse(
            r#"(kicad_sch (version 20260722)
            (sheet (uuid "a") (dnp yes) (exclude_from_sim yes) (on_board no)
             (instances (project "p" (path "/r" (variant (name "Alt") (dnp no))))))
            (sheet (uuid "b")))"#,
        )
        .unwrap();
        let middle = sexpr::parse(
            r#"(kicad_sch (version 20260722)
            (sheet (uuid "c") (instances (project "p"
               (path "/r/a" (variant (name "Alt") (in_bom no)))
               (path "/r/b" (variant (name "Alt") (dnp yes)))))))"#,
        )
        .unwrap();
        let child=sexpr::parse(r#"(kicad_sch (version 20260722)
            (symbol (uuid "x") (property "Reference" "R1") (property "Value" "1K")
                (instances (project "p" (path "/r/a/c" (reference "R1")) (path "/r/b/c" (reference "R2"))))))"#).unwrap();
        let sheets = vec![
            ("leaf".into(), child),
            ("parent".into(), middle),
            ("root".into(), root),
        ];
        let copies = |file: &Path| match file.to_str().unwrap() {
            "root" => vec!["/r".into()],
            "parent" => vec!["/r/a".into(), "/r/b".into()],
            _ => vec!["/r/a/c".into(), "/r/b/c".into()],
        };
        let build = |variant: &str| {
            let (symbols, parts) = collect_variant(&sheets, copies, "p", &json!({}), variant);
            let mut t = Table::new("p".into(), symbols, parts, &json!({"group_symbols":false}));
            t.variant = variant.into();
            t
        };
        let mut t = build("");
        let dnp = t.columns.iter().position(|c| c.name == DNP).unwrap();
        assert_eq!(t.of_part(0, dnp), "DNP");
        assert_eq!(t.of_part(1, dnp), "");
        t.put(0, dnp, "");
        assert!(t.written(&sheets).unwrap().is_empty());
        assert!(t.parts[0].inherited.value("${EXCLUDE_FROM_SIM}").is_some());
        assert!(
            t.parts[0]
                .inherited
                .value("${EXCLUDE_FROM_BOARD}")
                .is_some()
        );
        let t = build("Alt");
        assert_eq!(t.of_part(0, dnp), "");
        assert_eq!(t.of_part(1, dnp), "DNP");
        assert!(t.parts[0].inherited.value(BOM).is_some());
        assert!(!t.csv().contains("R1"));
        assert!(t.csv().contains("R2"));
    }

    #[test]
    #[ignore = "KICAD_TEST_SHEET is KiCad test_issue24663_sheet_dnp.kicad_sch"]
    fn parent_dnp_in_bom() {
        let file = PathBuf::from(std::env::var_os("KICAD_TEST_SHEET").unwrap());
        let tree = schematic_hierarchy::HierarchyTree::from_root(&file).unwrap();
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
        let (symbols, parts) = collect_variant(
            &sheets,
            |f| {
                tree.find_by_file(f)
                    .into_iter()
                    .map(|n| tree.kicad_instance_path(n))
                    .collect()
            },
            file.file_stem().unwrap().to_str().unwrap(),
            &json!({}),
            "",
        );
        let mut t = Table::new(
            file,
            symbols,
            parts,
            &json!({"fields_ordered":[{"name":"Reference"},{"name":"Value"},{"name":DNP}]}),
        );
        assert_eq!(
            t.csv(),
            "\"Reference\",\"Value\",\"DNP\"\n\"R1\",\"R\",\"DNP\"\n"
        );
        t.views.exclude_dnp = true;
        t.arrange();
        assert_eq!(t.csv(), "\"Reference\",\"Value\",\"DNP\"\n");
    }
}
