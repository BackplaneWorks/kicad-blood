//! Rule checks on the live document. Blood runs the ERC; KiCad 10's CLI runs the DRC, and the ERC
//! whenever Blood could not apply every rule, on a snapshot.
use super::*;
use crate::editors::{library::uuid, sexpr::parse};
use serde_json::json;
use std::{collections::HashSet, path::Component, process::Command};

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// Preserve sheet-relative file names. A missing dependency must fail the
// check, rather than quietly reducing the number of sheets checked.
// KiCad 10.99 requires the hierarchy root. Resolve it from the sheet's
// instance path and verify that a dependency actually uses this live sheet.
pub(crate) fn root_sheet(path: &Path, text: &str) -> Result<PathBuf, String> {
    let tree = parse(text).map_err(|e| e.to_string())?;
    root_from_tree(path, &tree)
}

pub(super) fn root_from_tree(path: &Path, tree: &crate::editors::sexpr::Sexpr) -> Result<PathBuf, String> {
    let Some(project) = tree
        .items()
        .iter()
        .find_map(|n| n.at(&["instances", "project"]))
    else {
        return Ok(path.to_owned());
    };
    let name = project.arg(0);
    let id = tree.get("uuid").map(|u| u.arg(0)).unwrap_or_default();
    let owner = project.get("path").map(|p| p.arg(0)).unwrap_or_default();
    let Some(root_id) = owner
        .split('/')
        .nth(1)
        .filter(|s| !s.is_empty() && *s != id)
    else {
        return Ok(path.to_owned());
    };
    if !name.is_empty() && !name.contains(['/', '\\']) {
        for base in path.ancestors().skip(1).take(12) {
            let root = base.join(format!("{name}.kicad_sch"));
            if root.is_file() && root != path {
                let raw = fs::read_to_string(&root).map_err(|e| e.to_string())?;
                if parse(&raw)
                    .ok()
                    .and_then(|n| n.get("uuid").map(|v| v.arg(0)))
                    .as_deref()
                    == Some(root_id)
                {
                    return Ok(root);
                }
            }
        }
    }
    Err(format!(
        "Cannot locate root schematic for {}",
        path.display()
    ))
}

fn sheets(
    live: (&Path, &str),
    src: &Path,
    dst: &Path,
    text: &str,
    seen: &mut HashSet<PathBuf>,
) -> Result<(), String> {
    let tree = parse(text).map_err(|e| e.to_string())?;
    for sheet in tree.all("sheet") {
        let field = sheet
            .all("property")
            .find(|f| matches!(f.arg(0).as_str(), "Sheetfile" | "Sheet file" | "Sheet File"))
            .ok_or("Missing sheet filename")?;
        let name = field.arg(1);
        let name = Path::new(&name);
        if name
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
            || name.extension().is_none_or(|e| e != "kicad_sch")
        {
            return Err(format!("Cannot snapshot external sheet {}", name.display()));
        }
        let source = src.join(name);
        let target = dst.join(name);
        if !seen.insert(source.clone()) {
            continue;
        }
        let child = if source == live.0 {
            live.1.to_owned()
        } else {
            fs::read_to_string(&source).map_err(|e| format!("{}: {e}", source.display()))?
        };
        fs::create_dir_all(target.parent().unwrap()).map_err(|e| e.to_string())?;
        persist(&target, child.as_bytes()).map_err(|e| e.to_string())?;
        sheets(
            live,
            source.parent().unwrap(),
            target.parent().unwrap(),
            &child,
            seen,
        )?;
    }
    Ok(())
}

/// The document as it was when a check was asked for. `run` needs no document, so it belongs on
/// a worker; `Document::markers` then ties the report to the live items.
pub struct Check {
    text: String,
    path: PathBuf,
    revision: u64,
}

pub struct Report {
    data: Value,
    /// The checked text, which tells its own findings from another sheet's.
    text: String,
    /// Whether that text was the root sheet, or a board.
    root: bool,
    schematic: bool,
    exclusions: ProjectExclusions,
    pub revision: u64,
}

impl Report {
    /// Number of violations in this report suppressed by project DRC/ERC exclusions.
    pub fn excluded_count(&self) -> usize {
        let count_list = |list: &Value| -> usize {
            list.as_array()
                .map(|arr| {
                    arr.iter()
                        .filter(|v| self.exclusions.is_excluded(v, self.schematic))
                        .count()
                })
                .unwrap_or(0)
        };
        if self.schematic {
            self.data["sheets"]
                .as_array()
                .map(|sheets| {
                    sheets
                        .iter()
                        .map(|s| count_list(&s["violations"]))
                        .sum()
                })
                .unwrap_or(0)
        } else {
            count_list(&self.data["violations"])
                + count_list(&self.data["unconnected_items"])
                + self
                    .data
                    .get("schematic_parity")
                    .map(count_list)
                    .unwrap_or(0)
        }
    }
}

/// Normalized exclusion rule parsed from a KiCad `.kicad_pro` file.
#[derive(Debug, Clone, PartialEq)]
struct ExclusionRule {
    /// Normalized violation type (e.g. `"lib_footprint_mismatch"`).
    error_type: String,
    /// Item UUIDs targeted by this exclusion (empty means match by position).
    items: Vec<String>,
    /// Optional marker position in mm.
    pos_mm: Option<[f64; 2]>,
}

/// Project-level DRC and ERC exclusions loaded from `.kicad_pro`.
#[derive(Debug, Clone, Default)]
pub struct ProjectExclusions {
    drc: Vec<ExclusionRule>,
    erc: Vec<ExclusionRule>,
}

fn normalize_error_type(raw: &str) -> String {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix("DRCET_")
        .or_else(|| trimmed.strip_prefix("ERCE_"))
        .or_else(|| trimmed.strip_prefix("DRC_"))
        .or_else(|| trimmed.strip_prefix("ERC_"))
        .unwrap_or(trimmed);
    stripped.to_ascii_lowercase()
}

fn parse_nm_field(v: &Value) -> Option<f64> {
    if let Some(n) = v.as_f64() {
        Some(n / 1e6)
    } else if let Some(s) = v.as_str() {
        s.trim().parse::<f64>().ok().map(|n| n / 1e6)
    } else {
        None
    }
}

fn parse_exclusion_entry(entry: &Value) -> Option<ExclusionRule> {
    // KiCad 10 structured exclusion: {"marker": {"error_type": "DRCET_...", "items": [{"value": "..."}], "position": {"x_nm": "...", "y_nm": "..."}}}
    if let Some(marker) = entry.get("marker").or_else(|| entry.is_object().then_some(entry)) {
        let raw_type = marker
            .get("error_type")
            .or_else(|| marker.get("type"))
            .and_then(Value::as_str)?;
        let error_type = normalize_error_type(raw_type);
        let items: Vec<String> = marker
            .get("items")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|i| {
                        i.as_str()
                            .or_else(|| i.get("value").and_then(Value::as_str))
                            .or_else(|| i.get("uuid").and_then(Value::as_str))
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let pos_mm = marker.get("position").and_then(|p| {
            let x = p.get("x_nm").and_then(parse_nm_field)?;
            let y = p.get("y_nm").and_then(parse_nm_field)?;
            Some([x, y])
        });
        return Some(ExclusionRule {
            error_type,
            items,
            pos_mm,
        });
    }
    // Legacy KiCad 8/9 pipe-delimited exclusion string: "type|x_nm|y_nm|uuid1|uuid2"
    let s = entry.as_str()?;
    let mut parts = s.split('|');
    let error_type = normalize_error_type(parts.next()?);
    if error_type.is_empty() {
        return None;
    }
    let x_mm = parts.next().and_then(|p| p.trim().parse::<f64>().ok()).map(|n| n / 1e6);
    let y_mm = parts.next().and_then(|p| p.trim().parse::<f64>().ok()).map(|n| n / 1e6);
    let items: Vec<String> = parts
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect();
    Some(ExclusionRule {
        error_type,
        items,
        pos_mm: x_mm.zip(y_mm).map(|(x, y)| [x, y]),
    })
}

impl ProjectExclusions {
    /// Parse `board.design_settings.drc_exclusions` and `erc.erc_exclusions` from a `.kicad_pro` JSON value.
    pub fn from_project_json(project: &Value) -> Self {
        let parse_list = |arr: Option<&Vec<Value>>| -> Vec<ExclusionRule> {
            arr.into_iter()
                .flatten()
                .filter_map(parse_exclusion_entry)
                .collect()
        };
        let drc = parse_list(
            project
                .pointer("/board/design_settings/drc_exclusions")
                .and_then(Value::as_array),
        );
        let erc = parse_list(
            project
                .pointer("/erc/erc_exclusions")
                .or_else(|| project.pointer("/erc/exclusions"))
                .and_then(Value::as_array),
        );
        Self { drc, erc }
    }

    /// Load exclusions from the sibling `.kicad_pro` of `doc_path` (missing or malformed file yields empty exclusions).
    pub fn load_for(doc_path: &Path) -> Self {
        let pro = doc_path.with_extension("kicad_pro");
        let Ok(bytes) = fs::read(&pro) else {
            return Self::default();
        };
        let Ok(json) = serde_json::from_slice::<Value>(&bytes) else {
            return Self::default();
        };
        Self::from_project_json(&json)
    }

    /// Returns `true` if violation JSON `v` is explicitly marked excluded or matches a saved project exclusion.
    pub fn is_excluded(&self, v: &Value, schematic: bool) -> bool {
        if v["excluded"] == true || v["severity"].as_str() == Some("exclusion") {
            return true;
        }
        let rules = if schematic { &self.erc } else { &self.drc };
        if rules.is_empty() {
            return false;
        }
        let v_type = v
            .get("type")
            .or_else(|| v.get("rule"))
            .and_then(Value::as_str)
            .map(normalize_error_type)
            .unwrap_or_default();
        if v_type.is_empty() {
            return false;
        }
        let v_items: Vec<&str> = v
            .get("items")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|i| i.get("uuid").and_then(Value::as_str))
                    .collect()
            })
            .unwrap_or_default();
        let v_pos = v
            .get("pos")
            .and_then(|p| Some([p.get("x")?.as_f64()?, p.get("y")?.as_f64()?]))
            .or_else(|| {
                v.get("items")
                    .and_then(Value::as_array)?
                    .first()?
                    .get("pos")
                    .and_then(|p| Some([p.get("x")?.as_f64()?, p.get("y")?.as_f64()?]))
            });

        rules.iter().any(|rule| {
            if rule.error_type != v_type {
                return false;
            }
            if !rule.items.is_empty() {
                // Every excluded item UUID must appear in the violation's items (order-independent).
                rule.items
                    .iter()
                    .all(|uid| v_items.iter().any(|vu| vu == uid))
            } else if let (Some(rp), Some(vp)) = (rule.pos_mm, v_pos) {
                (rp[0] - vp[0]).hypot(rp[1] - vp[1]) <= 0.05
            } else {
                false
            }
        })
    }
}

impl Document {
    pub fn start_check(&mut self) -> Result<Check, String> {
        Ok(Check {
            text: self.text()?,
            path: self.path().to_owned(),
            revision: self.engine.revision(),
        })
    }
    /// Whether the document has changed since the check began.
    pub fn outdates(&self, report: &Report) -> bool {
        self.changed_since(report.revision)
    }
    pub fn changed_since(&self, revision: u64) -> bool {
        revision != self.engine.revision()
    }
    pub fn markers(&mut self, report: &Report) -> Result<Vec<Marker>, String> {
        markers_filtered(self, report, false)
    }
    /// Violations from `report` suppressed by `.kicad_pro` DRC/ERC exclusions.
    pub fn excluded_markers(&mut self, report: &Report) -> Result<Vec<Marker>, String> {
        markers_filtered(self, report, true)
    }
}

impl Check {
    pub fn run(self) -> Result<Report, String> {
        run(self)
    }
}

/// KiCad's settings and data folders, which hold the library tables.
pub(super) fn home() -> Option<(PathBuf, PathBuf)> {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let settings = var("KICAD_CONFIG_HOME").or_else(|| {
        let base = var("XDG_CONFIG_HOME").or_else(|| Some(var("HOME")?.join(".config")))?;
        Some(base.join("kicad"))
    })?;
    let version = |p: &PathBuf| {
        let (major, minor) = p.file_name()?.to_str()?.split_once('.')?;
        let version = (major.parse::<u32>().ok()?, minor.parse::<u32>().ok()?);
        (version.0 == 10 && p.join("sym-lib-table").is_file()).then_some(version)
    };
    let settings = fs::read_dir(settings)
        .ok()?
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| version(p).is_some())
        .max_by_key(version)?;
    let data = [
        var("KICAD10_SYMBOL_DIR").and_then(|p| Some(p.parent()?.to_owned())),
        ["KICAD_CLI", "BACKPLANE_KICAD_CLI"]
            .into_iter()
            .find_map(var)
            .and_then(|p| Some(p.parent()?.parent()?.join("share/kicad"))),
        Some("/usr/share/kicad".into()),
    ]
    .into_iter()
    .flatten()
    .find(|p| p.join("symbols").is_dir() && p.join("footprints").is_dir())?;
    Some((settings, data))
}

/// Blood's ERC, in the shape of the CLI's report. `None` when it cannot check all the CLI would.
fn blood_erc(root: &Path, text: &str) -> Option<Value> {
    let (config, data) = home()?;
    let reply = blood::dispatch(
        "SchRunErc",
        &json!({
            "path": root,
            "texts": { root.to_str()?: text },
            "libraries": { "config": config, "data": data },
        }),
    )
    .ok()?;
    if reply["ok"] != true {
        return None;
    }
    let mut sheets = vec![json!({ "path": "/", "violations": [] })];
    for v in reply["violations"].as_array()? {
        let mut items = Vec::new();
        for i in v["items"].as_array()? {
            let mm = |axis: usize| Some(i["at_nm"][axis].as_f64()? / 1e6);
            items.push(json!({ "uuid": i["uuid"], "pos": { "x": mm(0)?, "y": mm(1)? } }));
        }
        let found = json!({
            "type": v.get("type").or_else(|| v.get("rule")).cloned().unwrap_or(Value::Null),
            "severity": v["severity"],
            "description": v["message"],
            "excluded": v["excluded"],
            "items": items
        });
        let at = sheets.iter().position(|s| s["path"] == v["sheet_path"]);
        let at = at.unwrap_or_else(|| {
            sheets.push(json!({ "path": v["sheet_path"], "violations": [] }));
            sheets.len() - 1
        });
        sheets[at]["violations"].as_array_mut()?.push(found);
    }
    Some(json!({ "sheets": sheets }))
}

fn run(check: Check) -> Result<Report, String> {
    let Check {
        text,
        path,
        revision,
    } = check;
    let live = path.canonicalize().map_err(|e| e.to_string())?;
    let root = if live.extension().is_some_and(|e| e == "kicad_sch") {
        root_sheet(&live, &text)?
    } else {
        live.clone()
    };
    let path = root.as_path();
    // Unsaved text of a sub-sheet goes to the CLI, whose snapshot proves that the root uses it.
    let schematic = path.extension().is_some_and(|e| e == "kicad_sch");
    let exclusions = ProjectExclusions::load_for(path);
    if schematic
        && root == live
        && let Some(data) = blood_erc(path, &text)
    {
        return Ok(Report {
            data,
            text,
            root: true,
            schematic,
            exclusions,
            revision,
        });
    }
    let root_text = if root == live {
        None
    } else {
        Some(fs::read_to_string(path).map_err(|e| e.to_string())?)
    };
    let source = root_text.as_deref().unwrap_or(&text);
    let args = match path.extension().and_then(|s| s.to_str()) {
        Some("kicad_pcb") => ["pcb", "drc"],
        Some("kicad_sch") => ["sch", "erc"],
        _ => return Err("Checks require a board or schematic".into()),
    };
    let dir = std::env::temp_dir().join(format!("kicad-blood-check-{}", uuid().text()));
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&dir).map_err(|e| e.to_string())?;
    let _scratch = Scratch(dir.clone());
    let input = dir.join(path.file_name().ok_or("Missing filename")?);
    persist(&input, source.as_bytes()).map_err(|e| e.to_string())?;
    let base = path.parent().unwrap();
    for ext in ["kicad_pro", "kicad_dru"] {
        let from = path.with_extension(ext);
        if from.try_exists().map_err(|e| e.to_string())? {
            fs::copy(from, input.with_extension(ext)).map_err(|e| e.to_string())?;
        }
    }
    for table in ["fp-lib-table", "sym-lib-table"] {
        let from = base.join(table);
        if from.try_exists().map_err(|e| e.to_string())? {
            let table_text = fs::read_to_string(from).map_err(|e| e.to_string())?;
            let parent = path.canonicalize().map_err(|e| e.to_string())?;
            let root = parent
                .parent()
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/")
                .replace('"', "\\\"");
            fs::write(dir.join(table), table_text.replace("${KIPRJMOD}", &root))
                .map_err(|e| e.to_string())?;
        }
    }
    if args[0] == "sch" {
        let mut seen = HashSet::from([root.clone()]);
        sheets((&live, &text), base, &dir, source, &mut seen)?;
        if !seen.contains(&live) {
            return Err("Root does not reference the live sheet".into());
        }
    }
    let report = dir.join("report.json");
    let cli = std::env::var_os("KICAD_CLI").unwrap_or_else(|| "kicad-cli".into());
    let output = Command::new(cli)
        .args(args)
        .args(["--severity-all", "--format", "json", "--units", "mm", "--output"])
        .arg(&report)
        .arg(&input)
        .output()
        .map_err(|e| format!("Cannot run kicad-cli (set KICAD_CLI): {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "KiCad {} {}: {} {}",
            args[1],
            output.status,
            String::from_utf8_lossy(&output.stderr),
            String::from_utf8_lossy(&output.stdout)
        ));
    }
    let data: Value = serde_json::from_slice(&fs::read(report).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    if data["coordinate_units"] != "mm" {
        return Err("Expected KiCad report coordinates in mm".into());
    }
    Ok(Report {
        data,
        root: root == live,
        text,
        schematic,
        exclusions,
        revision,
    })
}

fn markers_filtered(doc: &mut Document, report: &Report, want_excluded: bool) -> Result<Vec<Marker>, String> {
    let data = &report.data;
    let mut markers = Vec::new();
    let mut append = |list: &Value, group: &str| -> Result<(), String> {
        for v in list.as_array().ok_or("Invalid KiCad violation list")? {
            let is_excl = report.exclusions.is_excluded(v, report.schematic);
            if is_excl != want_excluded {
                continue;
            }
            let mut ids = Vec::new();
            let mut at = None;
            let mut here = !group.starts_with('/') || (group == "/" && report.root);
            for i in v["items"].as_array().into_iter().flatten() {
                if let Some(uid) = i["uuid"].as_str()
                    && let Ok(id) = doc.find(uid)
                {
                    ids.push(id)
                }
                if let (Some(x), Some(y)) = (i["pos"]["x"].as_f64(), i["pos"]["y"].as_f64()) {
                    at.get_or_insert([x, y]);
                    // The first item on this sheet gives the place, if any is.
                    if !here && i["uuid"].as_str().is_some_and(|u| report.text.contains(u)) {
                        here = true;
                        at = Some([x, y]);
                    }
                }
            }
            let severity = if want_excluded {
                "excluded"
            } else if group == "unconnected" {
                "unconnected"
            } else {
                v["severity"].as_str().unwrap_or("warning")
            };
            let desc = v["description"]
                .as_str()
                .ok_or("Missing check description")?;
            let sheet = (!here).then(|| group.to_string());
            let message = if group.starts_with('/') && group != "/" {
                format!("{group} {desc}")
            } else {
                desc.to_string()
            };
            markers.push(Marker {
                at: at.unwrap_or_default(),
                severity: severity.into(),
                ids,
                message,
                sheet,
            });
        }
        Ok(())
    };
    if report.schematic {
        for sheet in data["sheets"]
            .as_array()
            .filter(|a| !a.is_empty())
            .ok_or("No sheets in ERC report")?
        {
            append(&sheet["violations"], sheet["path"].as_str().unwrap_or("/"))?;
        }
    } else {
        append(&data["violations"], "drc")?;
        append(&data["unconnected_items"], "unconnected")?;
        if let Some(parity) = data.get("schematic_parity") {
            append(parity, "parity")?;
        }
    }
    Ok(markers)
}

#[test]
#[ignore = "requires KICAD_TEST_BOARD, matching schematic, KiCad CLI and real Blood"]
fn cli_reports() {
    let board = PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap());
    for ext in ["kicad_pcb", "kicad_sch"] {
        let mut doc = Document::open(&board.with_extension(ext)).unwrap();
        let markers = doc.check().unwrap();
        eprintln!("{ext}: {} markers", markers.len());
        assert!(!doc.dirty());
    }
}

#[test]
#[ignore = "requires KICAD_TEST_BOARD's schematic, KiCad CLI, its libraries and real Blood"]
fn blood_erc_equals_the_cli() {
    let path = PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap()).with_extension("kicad_sch");
    let root = path.canonicalize().unwrap();
    let text = fs::read_to_string(&root).unwrap();
    let ours = blood_erc(&root, &text).expect("Blood could not run the ERC");
    compare_erc(&root, &ours);
}

#[test]
#[ignore = "requires KICAD_TEST_BOARD's schematic, matching KiCad CLI and real Blood"]
fn editor_erc_equals_the_cli() {
    let path = PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap()).with_extension("kicad_sch");
    let root = path.canonicalize().unwrap();
    // A child sheet exercises the CLI snapshot path against the same project oracle.
    let live = std::env::var_os("KICAD_TEST_SHEET")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.clone())
        .canonicalize()
        .unwrap();
    let mut doc = Document::open(&live).unwrap();
    let report = doc.start_check().unwrap().run().unwrap();
    let markers = doc.markers(&report).unwrap();
    assert!(!doc.dirty());
    assert!(!doc.outdates(&report));
    assert_eq!(report.root, live == root);
    assert_eq!(markers.len(), compare_erc(&root, &report.data));
    let mut rows = report.data["sheets"].as_array().unwrap().iter().flat_map(|s| {
        s["violations"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|v| !report.exclusions.is_excluded(v, true))
            .map(move |v| (s, v))
    });
    for marker in markers {
        let (sheet, violation) = rows.next().unwrap();
        assert_eq!(marker.severity, violation["severity"]);
        assert!(marker.message.ends_with(violation["description"].as_str().unwrap()));
        if let Some(remote) = marker.sheet {
            assert_eq!(remote, sheet["path"]);
        }
    }
}

#[cfg(test)]
fn compare_erc(root: &Path, ours: &Value) -> usize {
    let out = std::env::temp_dir().join(format!("erc-{}.json", uuid().text()));
    let cli = std::env::var_os("KICAD_CLI").unwrap();
    let ran = Command::new(cli)
        .args(["sch", "erc", "--format", "json", "--units", "mm", "--output"])
        .args([out.as_path(), root])
        .output()
        .unwrap();
    assert!(ran.status.success());
    let theirs: Value = serde_json::from_slice(&fs::read(&out).unwrap()).unwrap();
    fs::remove_file(out).unwrap();
    let list = |report: &Value| {
        let mut all = Vec::new();
        for s in report["sheets"].as_array().unwrap() {
            for v in s["violations"].as_array().unwrap() {
                if v["excluded"] == true || v["severity"].as_str() == Some("exclusion") {
                    continue;
                }
                let items: Vec<_> = v["items"].as_array().unwrap().iter().map(|i| (&i["uuid"], &i["pos"])).collect();
                all.push(format!("{} {} {} {items:?}", s["path"], v["severity"], v["description"]));
            }
        }
        all.sort();
        all
    };
    let actual = list(ours);
    let expected = list(&theirs);
    eprintln!("ERC: {} reported, {} expected", actual.len(), expected.len());
    assert_eq!(actual, expected);
    expected.len()
}

#[test]
fn project_exclusions_match_kicad10_structured_and_legacy_entries() {
    let project = json!({
        "board": {
            "design_settings": {
                "drc_exclusions": [
                    {
                        "marker": {
                            "error_type": "DRCET_LIB_FOOTPRINT_MISMATCH",
                            "items": [{ "value": "11111111-1111-4111-8111-111111111111" }],
                            "position": { "x_nm": "185840000", "y_nm": "97000000" }
                        }
                    },
                    "silk_over_copper|50000000|25000000|22222222-2222-4222-8222-222222222222"
                ]
            }
        },
        "erc": {
            "erc_exclusions": [
                {
                    "marker": {
                        "error_type": "ERCE_PIN_NOT_CONNECTED",
                        "items": [],
                        "position": { "x_nm": "10000000", "y_nm": "20000000" }
                    }
                }
            ]
        }
    });
    let excl = ProjectExclusions::from_project_json(&project);

    let drc_hit = json!({
        "type": "lib_footprint_mismatch",
        "severity": "warning",
        "items": [{ "uuid": "11111111-1111-4111-8111-111111111111", "pos": { "x": 185.84, "y": 97.0 } }]
    });
    assert!(excl.is_excluded(&drc_hit, false));

    let drc_other_uuid = json!({
        "type": "lib_footprint_mismatch",
        "severity": "warning",
        "items": [{ "uuid": "99999999-9999-4999-8999-999999999999", "pos": { "x": 185.84, "y": 97.0 } }]
    });
    assert!(!excl.is_excluded(&drc_other_uuid, false));

    let drc_legacy_hit = json!({
        "type": "silk_over_copper",
        "severity": "warning",
        "items": [{ "uuid": "22222222-2222-4222-8222-222222222222" }]
    });
    assert!(excl.is_excluded(&drc_legacy_hit, false));

    let erc_pos_hit = json!({
        "type": "pin_not_connected",
        "severity": "error",
        "pos": { "x": 10.01, "y": 20.0 },
        "items": []
    });
    assert!(excl.is_excluded(&erc_pos_hit, true));
    assert!(!excl.is_excluded(&erc_pos_hit, false));

    let explicit_flag = json!({
        "type": "clearance",
        "severity": "error",
        "excluded": true,
        "items": []
    });
    assert!(excl.is_excluded(&explicit_flag, false));
}
