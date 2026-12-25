//! Rule checks on the live document. Blood runs the ERC; KiCad 10's CLI runs the DRC, and the ERC
//! whenever Blood could not apply every rule, on a snapshot.
use super::*;
use crate::editors::symbol_browser::{HostPlatform, managed_cli, managed_runtimes};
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
    root_from_tree(path, &tree, None, None)
}

/// A part keeps its place in every project that its sheet was ever in, so the first of them may be
/// one that is no more. The root that has the sheet in it counts before one that only bears the name.
/// `shown` is the project and place of the copy that is open: two projects may share a sheet.
pub(super) fn root_from_tree(path: &Path, tree: &crate::editors::sexpr::Sexpr, shown: Option<(String, String)>, project_dir: Option<&Path>) -> Result<PathBuf, String> {
    let id = tree.get("uuid").map(|u| u.arg(0)).unwrap_or_default();
    let mut next_best = None;
    let mut roots: HashMap<PathBuf, Option<(String, HashSet<String>)>> = HashMap::new();
    let mut seen = HashSet::new();
    let mut any = false;
    let projects = tree.items().iter().filter_map(|n| n.get("instances")).flat_map(|i| i.all("project"));
    let places = projects.flat_map(|p| p.all("path").map(move |at| (p.arg(0), at.arg(0))));
    for (project, place) in shown.into_iter().chain(places) {
        any = true;
        let mut steps = place.split('/').skip(1).map(str::to_owned);
        let (root_id, inside) = (steps.next().unwrap_or_default(), steps.next().unwrap_or_default());
        if !seen.insert((project.clone(), root_id.clone(), inside.clone())) {
            continue;
        }
        if root_id.is_empty() || root_id == id {
            // It was opened on its own at least once. With a project beside it, it is one.
            if path.with_extension("kicad_pro").is_file() {
                return Ok(path.to_owned());
            }
            next_best.get_or_insert_with(|| path.to_owned());
            continue;
        }
        if project.is_empty() || project.contains(['/', '\\']) {
            continue;
        }
        // A shared child can be outside the project directory. Check the displayed
        // hierarchy first, still verifying its root and first sheet UUIDs.
        for base in project_dir.into_iter().chain(path.ancestors().skip(1).take(12)) {
            let root = base.join(format!("{project}.kicad_sch"));
            if root == path || !root.is_file() {
                continue;
            }
            if !roots.contains_key(&root) {
                let raw = fs::read_to_string(&root).map_err(|e| e.to_string())?;
                let word = |n: &crate::editors::sexpr::Sexpr| n.get("uuid").map(|u| u.arg(0));
                roots.insert(root.clone(), parse(&raw).ok().and_then(|n| Some((word(&n)?, n.all("sheet").filter_map(word).collect()))));
            }
            if let Some((_, sheets)) = roots[&root].as_ref().filter(|r| r.0 == root_id) {
                if sheets.contains(&inside) {
                    return Ok(root);
                }
                next_best.get_or_insert(root);
                break;
            }
        }
    }
    if !any {
        return Ok(path.to_owned());
    }
    next_best.ok_or_else(|| format!("Cannot locate root schematic for {}", path.display()))
}

#[test]
fn a_sheet_is_in_the_project_that_has_it() {
    let dir = std::env::temp_dir().join(format!("kb-roots-{}", std::process::id()));
    let _gone = Scratch(dir.clone());
    fs::create_dir_all(&dir).unwrap();
    let sheet = dir.join("sub.kicad_sch");
    let used = |all: &[(&str, &str)]| {
        let all: String = all.iter().map(|(name, at)| format!(r#"(project "{name}" (path "{at}" (reference "R1") (unit 1)))"#)).collect();
        root_sheet(&sheet, &format!(r#"(kicad_sch (uuid "s") (symbol (uuid "p") (instances {all})))"#))
    };
    fs::write(dir.join("main.kicad_sch"), r#"(kicad_sch (uuid "m") (sheet (uuid "in")))"#).unwrap();
    let main = Ok(dir.join("main.kicad_sch"));
    // What is left from other projects comes first.
    assert_eq!(used(&[("sub", "/s"), ("gone", "/g/x"), ("", "/"), ("main", "/m/in")]), main);
    // Of two projects that share it, the one it is shown in.
    fs::write(dir.join("other.kicad_sch"), r#"(kicad_sch (uuid "o") (sheet (uuid "in2")))"#).unwrap();
    let both = parse(r#"(kicad_sch (uuid "s") (symbol (instances (project "main" (path "/m/in")) (project "other" (path "/o/in2")))))"#).unwrap();
    assert_eq!(root_from_tree(&sheet, &both, None, None), main);
    assert_eq!(root_from_tree(&sheet, &both, Some(("other".into(), "/o/in2".into())), None), Ok(dir.join("other.kicad_sch")));
    let sibling = dir.with_file_name(format!("kb-shared-{}", std::process::id())).join("sub.kicad_sch");
    assert_eq!(root_from_tree(&sibling, &both, Some(("other".into(), "/o/in2".into())), Some(&dir)), Ok(dir.join("other.kicad_sch")));
    let whose = |name: &str, place: &str| project_of(Some((name.into(), place.into())));
    assert_eq!(whose("main", "/m/in"), whose("main", "/m/again"));
    assert_ne!(whose("main", "/m/in"), whose("other", "/o/in2"));
    // Nothing better is known.
    assert_eq!(used(&[("main", "/m/old")]), main);
    assert_eq!(used(&[("sub", "/s"), ("main", "/m/old")]), Ok(sheet.clone()));
    assert_eq!(used(&[]), Ok(sheet.clone()));
    assert!(used(&[("gone", "/g/x")]).is_err());
    fs::write(dir.join("sub.kicad_pro"), "{}").unwrap();
    assert_eq!(used(&[("sub", "/s"), ("main", "/m/in")]), Ok(sheet.clone()));
}

// Mirror the volume-relative path under scratch. Every referenced sheet keeps
// its relative location, including siblings reached via one or more parent steps.
fn snapshot_path(scratch: &Path, source: &Path) -> Result<PathBuf, String> {
    let mut relative = PathBuf::new();
    for component in source.components() {
        match component {
            Component::Normal(part) => relative.push(part),
            Component::ParentDir => {
                if !relative.pop() {
                    return Err("Sheet path climbs above the volume root".into());
                }
            }
            Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
        }
    }
    if !relative.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err("Invalid relative sheet path".into());
    }
    Ok(scratch.join(relative))
}

#[test]
fn snapshot_preserves_sibling_paths_inside_scratch() {
    let dst = Path::new("snapshot");
    let root = snapshot_path(dst, Path::new("work/design/project")).unwrap();
    let child = snapshot_path(dst, Path::new("work/design/project/../../shared/sub.kicad_sch")).unwrap();
    assert_eq!(root.parent().unwrap().parent().unwrap().join("shared/sub.kicad_sch"), child);
    assert!(snapshot_path(dst, Path::new("work/../../outside")).is_err());
}

#[test]
fn sibling_snapshot_uses_the_live_copy() {
    let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/multiboard_sample");
    let base = super::agents::canonical_path(&sample.join("carrier")).unwrap();
    let live = super::agents::canonical_path(&sample.join("daughter/daughter.kicad_sch")).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let root = r#"(kicad_sch (sheet (property "Sheetfile" "../daughter/daughter.kicad_sch")))"#;
    let mut seen = HashSet::new();
    let text = fs::read_to_string(&live).unwrap() + "\n";
    sheets((&live, &text), &base, temp.path(), root, &mut seen).unwrap();
    assert!(seen.contains(&live));
    let staged = snapshot_path(temp.path(), &live).unwrap();
    assert_eq!(fs::read_to_string(staged).unwrap(), text);
}

#[test]
#[ignore = "requires KICAD_TEST_SHARED pointing to KiCad shared_by_multiple_projects and KiCad CLI"]
fn erc_on_a_shared_project() {
    let sample = PathBuf::from(std::env::var_os("KICAD_TEST_SHARED").unwrap());
    let path = sample.join("project_a/project_a.kicad_sch");
    let report = Check {
        text: fs::read_to_string(&path).unwrap(),
        path,
        revision: 0,
        shown: Some(("project_b".into(), "/b3f257ad-640c-4beb-bc70-dea79d3e6f3f/03fd8cff-6eb0-4392-9ef3-50dc68f78e90".into())),
        project_dir: Some(sample.join("project_b")),
    }.run().unwrap();
    assert!(!report.root);
    let sheets = report.data["sheets"].as_array().unwrap();
    assert!(sheets.iter().any(|s| s["path"] == "/shared_with_project_a/"));
    eprintln!("ERC findings by sheet: {:?}", sheets.iter().map(|s| (s["path"].as_str(), s["violations"].as_array().unwrap().len())).collect::<Vec<_>>());
}

fn sheets(
    live: (&Path, &str),
    src: &Path,
    scratch: &Path,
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
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir | Component::ParentDir))
            || name.extension().is_none_or(|e| e != "kicad_sch")
        {
            return Err(format!("Cannot snapshot external sheet {}", name.display()));
        }
        let source = src.join(name);
        let target = snapshot_path(scratch, &source)?;
        // Keep the logical directory for nested links, but match the live buffer
        // by canonical path. Never silently omit an alias at another location.
        let actual = super::agents::canonical_path(&source)
            .map_err(|e| format!("{}: {e}", source.display()))?;
        if !seen.insert(actual.clone()) {
            if !target.is_file() {
                return Err(format!("Cannot snapshot aliased sheet {}", source.display()));
            }
            continue;
        }
        let child = if actual == live.0 {
            live.1.to_owned()
        } else {
            fs::read_to_string(&source).map_err(|e| format!("{}: {e}", source.display()))?
        };
        fs::create_dir_all(target.parent().unwrap()).map_err(|e| e.to_string())?;
        persist(&target, child.as_bytes()).map_err(|e| e.to_string())?;
        sheets(
            live,
            source.parent().unwrap(),
            scratch,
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
    /// The project and place of the copy that was open.
    shown: Option<(String, String)>,
    project_dir: Option<PathBuf>,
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
    within: Option<(String, String)>,
    project_dir: Option<PathBuf>,
}

/// The project of a copy, by its name and the UUID of its root.
fn project_of(shown: Option<(String, String)>) -> Option<(String, String)> {
    shown.map(|(name, place)| (name, place.split('/').nth(1).unwrap_or_default().to_owned()))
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
            shown: self.shown_copy(),
            project_dir: self.engine.shown_project_dir().map(Path::to_owned),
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

#[derive(Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
enum HostOs {
    Linux,
    MacOs,
    Windows,
}

impl HostOs {
    fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOs
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else {
            Self::Linux
        }
    }
}

fn parse_kicad10_version(p: &Path) -> Option<(u32, u32)> {
    let (major, minor) = p.file_name()?.to_str()?.split_once('.')?;
    let version = (major.parse::<u32>().ok()?, minor.parse::<u32>().ok()?);
    (version.0 == 10 && p.join("sym-lib-table").is_file()).then_some(version)
}

fn parse_version_dir(p: &Path) -> Option<Vec<u32>> {
    let name = p.file_name()?.to_str()?;
    let parts: Option<Vec<u32>> = name.split('.').map(|s| s.parse::<u32>().ok()).collect();
    parts.filter(|v| !v.is_empty())
}

fn push_versioned_share_kicad(out: &mut Vec<PathBuf>, root: &Path) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let mut dirs: Vec<(Vec<u32>, PathBuf)> = entries
        .filter_map(|e| {
            let path = e.ok()?.path();
            let ver = parse_version_dir(&path)?;
            Some((ver, path.join("share").join("kicad")))
        })
        .collect();
    dirs.sort_by(|a, b| b.0.cmp(&a.0));
    out.extend(dirs.into_iter().map(|(_, p)| p));
}

/// KiCad's settings and data folders, which hold the library tables.
pub(super) fn home() -> Option<(PathBuf, PathBuf)> {
    home_for(HostOs::current(), &|name| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    })
}

fn home_for(os: HostOs, var: &dyn Fn(&str) -> Option<PathBuf>) -> Option<(PathBuf, PathBuf)> {
    let mut settings_roots: Vec<PathBuf> = Vec::new();
    if let Some(cfg) = var("KICAD_CONFIG_HOME") {
        settings_roots.push(cfg);
    } else {
        match os {
            HostOs::MacOs => {
                if let Some(h) = var("HOME") {
                    settings_roots.push(h.join("Library/Preferences/kicad"));
                }
                if let Some(base) = var("XDG_CONFIG_HOME").or_else(|| Some(var("HOME")?.join(".config"))) {
                    settings_roots.push(base.join("kicad"));
                }
            }
            HostOs::Windows => {
                if let Some(appdata) = var("APPDATA") {
                    settings_roots.push(appdata.join("kicad"));
                }
                if let Some(profile) = var("USERPROFILE") {
                    settings_roots.push(profile.join("AppData/Roaming/kicad"));
                }
            }
            HostOs::Linux => {
                if let Some(base) = var("XDG_CONFIG_HOME").or_else(|| Some(var("HOME")?.join(".config"))) {
                    settings_roots.push(base.join("kicad"));
                }
            }
        }
    }
    let settings = settings_roots
        .into_iter()
        .filter_map(|root| {
            fs::read_dir(root)
                .ok()?
                .filter_map(|e| Some(e.ok()?.path()))
                .filter(|p| parse_kicad10_version(p).is_some())
                .max_by_key(|p| parse_kicad10_version(p))
        })
        .next()?;

    let mut data_candidates: Vec<PathBuf> = Vec::new();
    if let Some(p) = var("KICAD10_SYMBOL_DIR").and_then(|p| p.parent().map(Path::to_path_buf)) {
        data_candidates.push(p);
    }
    for key in ["KICAD_CLI", "BACKPLANE_KICAD_CLI"] {
        if let Some(root) = var(key).and_then(|p| p.parent()?.parent().map(Path::to_path_buf)) {
            data_candidates.push(root.join("share/kicad"));
            data_candidates.push(root.join("SharedSupport"));
        }
    }
    for key in ["BACKPLANE_KICAD_DIR", "KICAD_DATA_DIR"] {
        if let Some(base) = var(key) {
            data_candidates.push(base.clone());
            data_candidates.push(base.join("share/kicad"));
        }
    }
    let platform = match os {
        HostOs::Linux => HostPlatform::Linux,
        HostOs::MacOs => HostPlatform::MacOs,
        HostOs::Windows => HostPlatform::Windows,
    };
    let own = managed_runtimes(platform, &|k| Some(var(k)?.to_string_lossy().into_owned()));
    data_candidates.extend(own.into_iter().map(|r| r.join("share/kicad")));
    match os {
        HostOs::Linux => {
            data_candidates.push(PathBuf::from("/usr/share/kicad"));
            data_candidates.push(PathBuf::from("/usr/local/share/kicad"));
        }
        HostOs::MacOs => {
            data_candidates.push(PathBuf::from("/Applications/KiCad/KiCad.app/Contents/SharedSupport"));
            if let Some(h) = var("HOME") {
                data_candidates.push(h.join("Applications/KiCad/KiCad.app/Contents/SharedSupport"));
            }
        }
        HostOs::Windows => {
            for key in ["ProgramFiles", "ProgramFiles(x86)"] {
                if let Some(pf) = var(key) {
                    push_versioned_share_kicad(&mut data_candidates, &pf.join("KiCad"));
                }
            }
        }
    }
    let data = data_candidates
        .into_iter()
        .find(|p| p.join("symbols").is_dir() && p.join("footprints").is_dir())?;
    Some((settings, data))
}

fn kiprjmod_dir(dir: &Path) -> String {
    let clean = super::agents::strip_verbatim_prefix(dir.to_path_buf());
    clean
        .to_string_lossy()
        .replace('\\', "/")
        .replace('"', "\\\"")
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
        shown,
        project_dir,
    } = check;
    let within = project_of(shown.clone());
    let live = super::agents::strip_verbatim_prefix(
        path.canonicalize().map_err(|e| e.to_string())?,
    );
    let root = if live.extension().is_some_and(|e| e == "kicad_sch") {
        root_from_tree(&live, &parse(&text).map_err(|e| e.to_string())?, shown, project_dir.as_deref())?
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
            within,
            project_dir,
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
    let scratch = dir;
    let dir = if schematic {
        let mirrored = snapshot_path(&scratch, path.parent().ok_or("Missing project directory")?)?;
        fs::create_dir_all(&mirrored).map_err(|e| e.to_string())?;
        mirrored
    } else {
        scratch.clone()
    };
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
            let parent = super::agents::strip_verbatim_prefix(
                path.canonicalize().map_err(|e| e.to_string())?,
            );
            let root = kiprjmod_dir(parent.parent().ok_or("Missing project directory")?);
            fs::write(dir.join(table), table_text.replace("${KIPRJMOD}", &root))
                .map_err(|e| e.to_string())?;
        }
    }
    if args[0] == "sch" {
        let mut seen = HashSet::from([root.clone()]);
        sheets((&live, &text), base, &scratch, source, &mut seen)?;
        if !seen.contains(&live) {
            return Err("Root does not reference the live sheet".into());
        }
    }
    let report = dir.join("report.json");
    let cli = std::env::var_os("KICAD_CLI")
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var_os("BACKPLANE_KICAD_CLI").filter(|v| !v.is_empty()))
        .or_else(|| managed_cli().map(Into::into))
        .unwrap_or_else(|| "kicad-cli".into());
    let mut cmd = Command::new(cli);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let output = cmd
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
        within,
        project_dir,
    })
}

// Copies of a project can have identical names and root UUIDs. If both
// locations are known, distinguish them while allowing aliases of one folder.
fn different_project_dirs(before: Option<&Path>, now: Option<&Path>) -> bool {
    let (Some(a), Some(b)) = (before, now) else { return false };
    a != b && !matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y)
}

#[test]
fn copied_project_directories_distinguish_in_flight_reports() {
    let temp = tempfile::tempdir().unwrap();
    let a = temp.path().join("main");
    let b = a.join("main");
    fs::create_dir_all(&b).unwrap();
    assert!(different_project_dirs(Some(&a), Some(&b)));
    assert!(!different_project_dirs(Some(&a), Some(&b.join(".."))));
    assert!(!different_project_dirs(None, Some(&b)));
    assert!(!different_project_dirs(Some(&a), None));
}

fn markers_filtered(doc: &mut Document, report: &Report, want_excluded: bool) -> Result<Vec<Marker>, String> {
    // A sheet has no copy until its hierarchy is read, which may be after the check began.
    if report.within.as_ref().zip(project_of(doc.shown_copy())).is_some_and(|(then, now)| *then != now)
        || different_project_dirs(report.project_dir.as_deref(), doc.engine.shown_project_dir())
    {
        return Err("The sheet was opened in another project during the check; run it again".into());
    }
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

#[test]
fn kiprjmod_dir_strips_windows_verbatim_prefixes() {
    assert_eq!(kiprjmod_dir(Path::new(r"\\?\C:\bp\proj")), "C:/bp/proj");
    assert_eq!(
        kiprjmod_dir(Path::new(r"\\?\UNC\server\share\proj")),
        "//server/share/proj"
    );
    assert_eq!(kiprjmod_dir(Path::new("/home/user/proj")), "/home/user/proj");
}

#[test]
fn home_for_discovers_macos_and_windows_kicad_folders() {
    let dir = std::env::temp_dir().join(format!("kicad-blood-home-test-{}", uuid().text()));
    let _scratch = Scratch(dir.clone());

    // macOS: ~/Library/Preferences/kicad/10.99 + KiCad.app/Contents/SharedSupport
    let mac_home = dir.join("mac_home");
    let mac_cfg = mac_home.join("Library/Preferences/kicad/10.99");
    let mac_cli = dir.join("KiCad.app/Contents/MacOS/kicad-cli");
    let mac_data = dir.join("KiCad.app/Contents/SharedSupport");
    fs::create_dir_all(&mac_cfg).unwrap();
    fs::write(mac_cfg.join("sym-lib-table"), "(sym_lib_table)").unwrap();
    fs::create_dir_all(mac_cli.parent().unwrap()).unwrap();
    fs::create_dir_all(mac_data.join("symbols")).unwrap();
    fs::create_dir_all(mac_data.join("footprints")).unwrap();

    let (cfg, data) = home_for(HostOs::MacOs, &|k| match k {
        "HOME" => Some(mac_home.clone()),
        "KICAD_CLI" => Some(mac_cli.clone()),
        _ => None,
    })
    .expect("macOS home_for should resolve Library/Preferences and SharedSupport");
    assert_eq!(cfg, mac_cfg);
    assert_eq!(data, mac_data);

    // Windows: %APPDATA%/kicad/10.99 + %ProgramFiles%/KiCad/10.99/share/kicad (preferred over 10.0)
    let win_appdata = dir.join("win_appdata");
    let win_cfg_old = win_appdata.join("kicad/10.0");
    let win_cfg_new = win_appdata.join("kicad/10.99");
    let win_pf = dir.join("win_pf");
    let win_data_old = win_pf.join("KiCad/10.0/share/kicad");
    let win_data_new = win_pf.join("KiCad/10.99/share/kicad");
    for c in [&win_cfg_old, &win_cfg_new] {
        fs::create_dir_all(c).unwrap();
        fs::write(c.join("sym-lib-table"), "(sym_lib_table)").unwrap();
    }
    for d in [&win_data_old, &win_data_new] {
        fs::create_dir_all(d.join("symbols")).unwrap();
        fs::create_dir_all(d.join("footprints")).unwrap();
    }

    let (cfg, data) = home_for(HostOs::Windows, &|k| match k {
        "APPDATA" => Some(win_appdata.clone()),
        "ProgramFiles" => Some(win_pf.clone()),
        _ => None,
    })
    .expect("Windows home_for should resolve APPDATA and highest ProgramFiles KiCad");
    assert_eq!(cfg, win_cfg_new);
    assert_eq!(data, win_data_new);
}
