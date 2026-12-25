//! Multi-sheet hierarchical schematic navigation: tree model, multi-instance sheet paths,
//! breadcrumb bar, and collapsible sheet-tree sidebar.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::{App, MouseButton, SharedString, Window, div, prelude::*, px};

use super::sexpr::{self, Sexpr};
use crate::theme::Theme;
use crate::ui::icons::{Icon, icon};

/// A hierarchical sheet pin declared on a `(sheet ...)` block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetPinSummary {
    pub name: String,
    pub direction: String,
}

/// One sheet instance in a KiCad schematic hierarchy.
///
/// Multi-instance sheets (for example `Quad_Power_Profiler`'s 4x `channel.kicad_sch`)
/// produce distinct `SheetNode`s with unique `instance_path`s pointing to the same `file`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetNode {
    /// Tree key relative to the primary sheet, or /@<uuid> followed by a secondary sheet path.
    pub instance_path: String,
    /// Sheet UUID from the parent `(sheet (uuid ...))` block, or root schematic UUID.
    pub sheet_uuid: String,
    /// Display name (Sheetname property, or file stem for root).
    pub name: String,
    /// Text variables can differ from navigation names and resolved paths.
    pub variable_name: String,
    pub variable_file: String,
    /// Absolute or project-relative path to the `.kicad_sch` file.
    pub file: PathBuf,
    /// Canonicalized file path cached at tree construction for alias-safe matching.
    canonical_file: PathBuf,
    /// The page as KiCad has it, which need not be a number. Can be empty.
    pub page: String,
    /// Nesting depth (`0` for root).
    pub depth: usize,
    /// Number of placed component symbols in this sheet file.
    pub symbol_count: usize,
    /// Number of wire segments in this sheet file.
    pub wire_count: usize,
    /// Hierarchical pins declared on this sheet block.
    pub pins: Vec<SheetPinSummary>,
    /// True when the referenced `.kicad_sch` file does not exist on disk.
    pub missing: bool,
    /// True when traversing this sheet would create a cycle.
    pub looped: bool,
}

impl SheetNode {
    /// PCB footprint links omit the top sheet UUID, including for secondary roots.
    pub(crate) fn board_path(&self) -> &str {
        match self.instance_path.strip_prefix("/@") {
            Some(path) => path.find('/').map_or("", |i| &path[i..]),
            None => self.instance_path.trim_end_matches('/'),
        }
    }

    /// The page as KiCad prints it.
    pub fn printed_page(&self) -> &str {
        if self.page.is_empty() { "#" } else { &self.page }
    }
}

/// Complete hierarchical tree of a KiCad schematic project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HierarchyTree {
    pub root_file: PathBuf,
    pub projectless: bool,
    pub root_uuid: String,
    pub nodes: Vec<SheetNode>,
}

/// Resolved location of a symbol reference (including per-instance refs in multi-instance sheets).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolInstanceLocation {
    pub reference: String,
    pub symbol_uuid: String,
    pub sheet_file: PathBuf,
    pub instance_path: String,
    pub sheet_name: String,
    pub unit: u32,
}

fn projectless_path(file: &Path) -> PathBuf {
    if file.is_absolute() && let Ok(here) = std::env::current_dir() {
        for (levels, base) in here.ancestors().enumerate() {
            if let Ok(rest) = file.strip_prefix(base) {
                return PathBuf::from("../".repeat(levels)).join(rest);
            }
        }
    }
    file.to_owned()
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn parse_sch_file(path: &Path) -> Result<Sexpr, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    sexpr::parse(&text).map_err(|e| format!("{}: {e}", path.display()))
}

fn sheet_prop(sheet: &Sexpr, a: &str, b: &str) -> String {
    sheet
        .all("property")
        .find(|p| {
            let k = p.arg(0);
            k == a || k == b
        })
        .map(|p| p.arg(1))
        .unwrap_or_default()
}

/// The page of a sheet block in the copy of its parent at `path`, KiCad's full path of it.
fn sheet_page(sheet: &Sexpr, path: &str) -> Option<String> {
    let projects = sheet.get("instances")?.all("project");
    let page = projects.flat_map(|p| p.all("path")).find(|p| p.arg(0) == path)?.get("page")?.arg(0);
    (!page.is_empty()).then_some(page)
}

/// The sheet block with this page in that copy of its parent.
pub(crate) fn with_page(sheet: &Sexpr, project: &str, path: &str, page: &str) -> Sexpr {
    use sexpr::{list, quote};
    let mut sheet = sheet.clone();
    let said = || list("page", [quote(page)]);
    let new = || list("path", [quote(path), said()]);
    let Some(all) = sheet.items_mut().iter_mut().find(|n| n.key() == "instances") else {
        sheet.items_mut().push(list("instances", [list("project", [quote(project), new()])]));
        return sheet;
    };
    for project in all.items_mut().iter_mut().filter(|n| n.key() == "project") {
        if let Some(copy) = project.items_mut().iter_mut().find(|n| n.key() == "path" && n.arg(0) == path) {
            match copy.items_mut().iter_mut().find(|n| n.key() == "page") {
                Some(old) => *old = said(),
                None => copy.items_mut().push(said()),
            }
            return sheet;
        }
    }
    match all.items_mut().iter_mut().find(|n| n.key() == "project" && n.arg(0) == project) {
        Some(own) => own.items_mut().push(new()),
        None => all.items_mut().push(list("project", [quote(project), new()])),
    }
    sheet
}

/// As KiCad does on opening: a page belongs to the first sheet that has it, parents first and then
/// by place, and each later one gets the lowest number that is free, those of low pages first.
fn repair_pages(nodes: &mut [SheetNode]) {
    let reserved: BTreeSet<String> = nodes.iter().map(|n| n.page.clone()).filter(|p| !p.is_empty()).collect();
    let (mut taken, mut next) = (BTreeSet::new(), 1u32);
    let mut order: Vec<usize> = (0..nodes.len()).filter(|&i| !nodes[i].looped).collect();
    order.sort_by(|&a, &b| page_order(&nodes[a].page, &nodes[b].page));
    for i in order {
        let node = &mut nodes[i];
        if taken.insert(node.page.clone()) {
            continue;
        }
        while reserved.contains(&next.to_string()) || taken.contains(&next.to_string()) {
            next += 1;
        }
        node.page = next.to_string();
        taken.insert(node.page.clone());
    }
}

/// Pages in KiCad's order: numbers, then the others, those without one last.
fn page_order(a: &str, b: &str) -> std::cmp::Ordering {
    let key = |p: &str| (p.is_empty(), p.parse::<i64>().map_or((true, 0), |n| (false, n)), super::library::natural(p));
    key(a).cmp(&key(b))
}

/// Each sheet followed by those inside it, siblings by page.
fn by_page(nodes: Vec<SheetNode>) -> Vec<SheetNode> {
    fn add(parent: usize, nodes: &[SheetNode], out: &mut Vec<SheetNode>) {
        out.push(nodes[parent].clone());
        let deep = nodes[parent].depth;
        let inside = (parent + 1..nodes.len()).take_while(|&i| nodes[i].depth > deep);
        let mut children: Vec<usize> = inside.filter(|&i| nodes[i].depth == deep + 1).collect();
        children.sort_by(|&a, &b| page_order(&nodes[a].page, &nodes[b].page));
        for child in children {
            add(child, nodes, out);
        }
    }
    let mut out = Vec::with_capacity(nodes.len());
    for (i, node) in nodes.iter().enumerate() {
        if node.depth == 0 { add(i, &nodes, &mut out); }
    }
    out
}

fn sheet_pins(sheet: &Sexpr) -> Vec<SheetPinSummary> {
    sheet
        .all("pin")
        .map(|p| SheetPinSummary {
            name: p.arg(0),
            direction: p.arg(1),
        })
        .collect()
}

fn count_symbols_and_wires(root: &Sexpr) -> (usize, usize) {
    let symbols = root.all("symbol").count();
    let wires = root.all("wire").count();
    (symbols, wires)
}

/// What a walk down the sheets needs: each file once, and what the root says of all.
struct Walk<'a> {
    read: &'a mut dyn FnMut(&Path) -> Result<Sexpr, String>,
    files: HashMap<PathBuf, Option<Rc<Sexpr>>>,
    root_uuid: String,
    /// Pages by path without the root, as KiCad 6 had them.
    old: HashMap<String, String>,
    out: Vec<SheetNode>,
}

impl Walk<'_> {
    fn file(&mut self, file: &Path) -> Option<Rc<Sexpr>> {
        if !self.files.contains_key(file) {
            let read = if file.is_file() { (self.read)(file).ok().map(Rc::new) } else { None };
            self.files.insert(file.to_owned(), read);
        }
        self.files[file].clone()
    }
    fn children(&mut self, file: &Path, parent_path: &str, depth: usize, trail: &mut Vec<PathBuf>) {
        let Some(root) = self.file(file) else { return };
        let dir = file.parent().unwrap_or(Path::new("."));
        let mut children: Vec<&Sexpr> = root.all("sheet").collect();
        let place = |s: &Sexpr, i| s.get("at").and_then(|a| a.num(i)).unwrap_or_default();
        let uuid = |s: &Sexpr| s.get("uuid").map(|u| u.arg(0)).unwrap_or_default();
        children.sort_by(|a, b| {
            place(a, 0).total_cmp(&place(b, 0)).then(place(a, 1).total_cmp(&place(b, 1))).then_with(|| uuid(a).cmp(&uuid(b)))
        });
        let parent_path = parent_path.trim_end_matches('/');
        let parent_full = format!("/{}{parent_path}", self.root_uuid);
        for (idx, sheet) in children.into_iter().enumerate() {
            let name = Some(sheet_prop(sheet, "Sheetname", "Sheet name")).filter(|n| !n.is_empty()).unwrap_or_else(|| format!("Sheet {}", idx + 1));
            let variable_file = sheet_prop(sheet, "Sheetfile", "Sheet file");
            let child_file = dir.join(&variable_file);
            let uuid = Some(uuid(sheet)).filter(|u| !u.is_empty()).unwrap_or_else(|| format!("sheet-{}", idx + 1));
            let instance_path = format!("{parent_path}/{uuid}");
            let looped = trail.contains(&child_file);
            let missing = !child_file.is_file();
            let inside = if missing || looped { None } else { self.file(&child_file) };
            let (symbol_count, wire_count) = inside.map(|s| count_symbols_and_wires(&s)).unwrap_or_default();
            let page = sheet_page(sheet, &parent_full).or_else(|| self.old.get(&instance_path).cloned()).unwrap_or_default();
            let canonical_file = std::fs::canonicalize(&child_file).unwrap_or_else(|_| child_file.clone());
            self.out.push(SheetNode {
                instance_path: instance_path.clone(),
                sheet_uuid: uuid,
                variable_name: name.clone(),
                variable_file,
                name,
                file: child_file.clone(),
                canonical_file,
                page,
                depth,
                symbol_count,
                wire_count,
                pins: sheet_pins(sheet),
                missing,
                looped,
            });
            if !missing && !looped && depth < 32 {
                trail.push(child_file.clone());
                self.children(&child_file, &instance_path, depth + 1, trail);
                trail.pop();
            }
        }
    }
}

impl HierarchyTree {
    /// Parse a root `.kicad_sch` file and build its complete multi-sheet hierarchy tree.
    pub fn from_root(root_sch: &Path) -> Result<Self, String> {
        Self::read(root_sch, &mut |file| parse_sch_file(file))
    }

    /// The tree of files as `read` has them, which can be newer than on disk.
    pub(crate) fn read(root_sch: &Path, read: &mut dyn FnMut(&Path) -> Result<Sexpr, String>) -> Result<Self, String> {
        let root = Rc::new(read(root_sch)?);
        let bytes = std::fs::read(root_sch.with_extension("kicad_pro")).ok();
        let settings = bytes.map(|bytes| serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null));
        Self::read_tops(root_sch, root, settings.as_ref(), read)
    }

    fn read_tops(root_sch: &Path, root: Rc<Sexpr>, project: Option<&serde_json::Value>,
        read: &mut dyn FnMut(&Path) -> Result<Sexpr, String>) -> Result<Self, String> {
        let dir = root_sch.parent().unwrap_or(Path::new("."));
        let settings = project.unwrap_or(&serde_json::Value::Null);
        let tops = settings["schematic"]["top_level_sheets"].as_array().map(Vec::as_slice).unwrap_or_default();
        let fallback = (settings.is_null() || settings.get("meta").is_some()) && project.is_some()
            && (tops.is_empty() || tops.iter().any(|t| t["filename"].as_str().is_some_and(|f| !dir.join(f).exists())));
        // Keep the open file's spelling (and its unsaved contents) when a top
        // sheet entry reaches it through a symlink or a relative directory alias.
        let primary = root_sch.canonicalize().ok();
        let mut main = &serde_json::Value::Null;
        let mut extra = Vec::new();
        for entry in tops {
            let Some(name) = entry["filename"].as_str().filter(|s| !s.is_empty()) else { continue };
            let file = dir.join(name);
            if file == root_sch {
                main = entry;
            } else if primary.as_ref().is_some_and(|p| file.canonicalize().as_ref().ok() == Some(p)) {
                if main.is_null() { main = entry; }
            } else {
                extra.push((file, entry));
            }
        }
        let files = HashMap::from([(root_sch.to_path_buf(), Some(root))]);
        let mut walk = Walk { read, files, root_uuid: String::new(), old: HashMap::new(), out: vec![] };
        let mut seen = BTreeSet::new();
        for (file, entry) in std::iter::once((root_sch.to_owned(), main)).chain(extra) {
            let root = walk.file(&file);
            // A top-level instance UUID can differ from the screen UUID stored in its file.
            let uuid = entry["uuid"].as_str().filter(|s| !s.is_empty() && *s != "00000000-0000-0000-0000-000000000000")
                .map(str::to_owned).or_else(|| root.as_ref()?.get("uuid").map(|u| u.arg(0)).filter(|s| !s.is_empty()))
                .unwrap_or_else(|| "root".into());
            if !seen.insert(uuid.clone()) { continue; }
            let first = walk.out.is_empty();
            let name = entry["name"].as_str().filter(|s| !s.is_empty() && tops.len() > 1)
                .map(str::to_owned).unwrap_or_else(|| stem(&file));
            // Match eeschema.root_sheet without changing the breadcrumb or sheet paths.
            let variable_name = match entry["name"].as_str().filter(|s| !s.is_empty()) {
                Some(n) => crate::engine::net_shown(n),
                None if !entry.is_null() && tops.len() > 1 => String::new(),
                None if entry.is_null() && fallback => stem(&file),
                None => "Root".into(),
            };
            let variable_file = if project.is_none() {
                projectless_path(&file).to_string_lossy().into_owned()
            } else {
                file.file_name().unwrap_or_default().to_string_lossy().into_owned()
            };
            walk.root_uuid = uuid.clone();
            walk.old.clear();
            if let Some(all) = root.as_ref().and_then(|r| r.get("sheet_instances")) {
                walk.old.extend(all.all("path").filter_map(|p| Some((p.arg(0).trim_end_matches('/').to_owned(), p.get("page")?.arg(0)))));
            }
            let page = walk.old.get("").cloned().unwrap_or_else(|| (walk.out.len() + 1).to_string());
            let (symbol_count, wire_count) = root.as_ref().map(|r| count_symbols_and_wires(r)).unwrap_or_default();
            let start = walk.out.len();
            let canonical_file = std::fs::canonicalize(&file).unwrap_or_else(|_| file.clone());
            walk.out.push(SheetNode {
                instance_path: "/".into(), sheet_uuid: uuid.clone(), name, variable_name, variable_file, file: file.clone(), canonical_file, page, depth: 0,
                symbol_count, wire_count, pins: vec![], missing: root.is_none(), looped: false,
            });
            walk.children(&file, "/", 1, &mut vec![file.clone()]);
            // Keep primary paths compatible. A separate prefix distinguishes another root
            // from a sheet block of the same UUID, without adding a synthetic parent.
            if !first {
                for node in &mut walk.out[start..] {
                    node.instance_path = format!("/@{uuid}{}", node.instance_path.trim_end_matches('/'));
                }
            }
        }
        repair_pages(&mut walk.out);
        Ok(Self { projectless: project.is_none(), root_file: root_sch.to_path_buf(), root_uuid: walk.out[0].sheet_uuid.clone(), nodes: by_page(walk.out) })
    }

    /// How many sheets the schematic has, each copy counted.
    pub fn count(&self) -> usize {
        self.nodes.iter().filter(|n| !n.looped).count()
    }

    /// KiCad includes the root name in human-readable paths only for multi-root projects.
    pub fn name_path(&self, instance_path: &str) -> String {
        let single = !self.nodes.iter().any(|n| n.depth == 0 && n.instance_path != "/");
        self.breadcrumbs(instance_path).iter().skip(usize::from(single)).fold("/".to_owned(), |path, n| path + &n.name + "/")
    }

    pub fn find_by_path(&self, instance_path: &str) -> Option<&SheetNode> {
        self.nodes.iter().find(|n| n.instance_path == instance_path)
    }

    pub fn find_by_file(&self, file: &Path) -> Vec<&SheetNode> {
        self.nodes.iter().filter(|n| n.file == file).collect()
    }

    /// Update live in-memory symbol and wire counts for every sheet instance referencing `file`.
    pub fn update_counts(&mut self, file: &Path, symbol_count: usize, wire_count: usize) {
        let mut canon = None;
        for node in &mut self.nodes {
            let same = if node.file == file || node.canonical_file == file {
                true
            } else {
                let target = canon.get_or_insert_with(|| std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf()));
                node.canonical_file == *target
            };
            if same {
                node.symbol_count = symbol_count;
                node.wire_count = wire_count;
            }
        }
    }

    /// Return all unique `.kicad_sch` files referenced by the hierarchy (in traversal order).
    pub fn unique_files(&self) -> Vec<PathBuf> {
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for node in &self.nodes {
            if !node.missing && seen.insert(node.file.clone()) {
                out.push(node.file.clone());
            }
        }
        out
    }

    /// Return the parent `SheetNode` of `instance_path`, if not already at root `"/"`.
    pub fn parent_of(&self, instance_path: &str) -> Option<&SheetNode> {
        if self.find_by_path(instance_path)?.depth == 0 {
            return None;
        }
        let parent_path = match instance_path.rfind('/') {
            Some(0) | None => "/",
            Some(idx) => &instance_path[..idx],
        };
        self.find_by_path(parent_path)
    }

    /// Return the direct children of `parent_instance_path`.
    pub fn children_of(&self, parent_instance_path: &str) -> Vec<&SheetNode> {
        let parent_depth = self
            .find_by_path(parent_instance_path)
            .map(|n| n.depth)
            .unwrap_or(0);
        let prefix = if parent_instance_path == "/" {
            "/".to_string()
        } else {
            format!("{parent_instance_path}/")
        };
        self.nodes
            .iter()
            .filter(|n| n.depth == parent_depth + 1 && n.instance_path.starts_with(&prefix)
                && (parent_instance_path != "/" || !n.instance_path.starts_with("/@")))
            .collect()
    }

    /// Return the breadcrumb chain from root (`"/"`) down to `instance_path`.
    pub fn breadcrumbs(&self, instance_path: &str) -> Vec<&SheetNode> {
        let mut chain = Vec::new();
        if !instance_path.starts_with("/@") && let Some(root) = self.find_by_path("/") {
            chain.push(root);
        }
        if instance_path == "/" {
            return chain;
        }
        let mut accum = String::new();
        for seg in instance_path.trim_start_matches('/').split('/') {
            if seg.is_empty() {
                continue;
            }
            accum.push('/');
            accum.push_str(seg);
            if let Some(node) = self.find_by_path(&accum) {
                chain.push(node);
            }
        }
        chain
    }

    /// Return the full KiCad `(instances (project ... (path ...)))` string for a `SheetNode`.
    pub fn kicad_instance_path(&self, node: &SheetNode) -> String {
        if let Some(path) = node.instance_path.strip_prefix("/@") {
            format!("/{path}")
        } else if node.instance_path == "/" {
            format!("/{}", self.root_uuid)
        } else {
            format!("/{}{}", self.root_uuid, node.instance_path)
        }
    }

    /// All sheets as KiCad counts them.
    pub fn in_page_order(&self) -> Vec<&SheetNode> {
        let mut all: Vec<&SheetNode> = self.nodes.iter().collect();
        all.sort_by(|a, b| page_order(&a.page, &b.page));
        all
    }

    /// Match a KiCad `(path "...")` string from a symbol's `(instances ...)` block to a `SheetNode`.
    fn match_kicad_path(&self, kicad_path: &str, file: &Path) -> Option<&SheetNode> {
        let trimmed = kicad_path.trim_end_matches('/');
        if let Some(node) = self.nodes.iter().find(|n| n.file == file && self.kicad_instance_path(n) == trimmed) {
            return Some(node);
        }
        // A matching suffix alone cannot distinguish copies under different top sheets.
        let single = !self.nodes.iter().any(|n| n.depth == 0 && n.instance_path != "/");
        self.nodes.iter().find(|node| node.file == file && (trimmed == node.instance_path
            || (single && node.instance_path != "/" && trimmed.ends_with(&node.instance_path))))
    }

    /// Resolve a component reference (e.g. `"U201"`, `"U301"`, `"R14"`) across the entire
    /// schematic hierarchy, honoring per-instance `(instances ...)` blocks on multi-instance sheets.
    pub fn resolve_reference(&self, reference: &str) -> Vec<SymbolInstanceLocation> {
        let mut out = Vec::new();
        for file in self.unique_files() {
            let Ok(root) = parse_sch_file(&file) else {
                continue;
            };
            let file_nodes: Vec<&SheetNode> = self.find_by_file(&file);
            for sym in root.all("symbol") {
                let sym_uuid = sym.get("uuid").map(|u| u.arg(0)).unwrap_or_default();
                let default_unit = sym
                    .get("unit")
                    .and_then(|u| u.arg(0).parse::<u32>().ok())
                    .unwrap_or(1);

                let mut matched_from_instances = false;
                if let Some(instances) = sym.get("instances") {
                    for proj in instances.all("project") {
                        for p in proj.all("path") {
                            let p_str = p.arg(0);
                            let inst_ref = p.get("reference").map(|r| r.arg(0)).unwrap_or_default();
                            if inst_ref == reference {
                                let unit = p
                                    .get("unit")
                                    .and_then(|u| u.arg(0).parse::<u32>().ok())
                                    .unwrap_or(default_unit);
                                if let Some(node) = self.match_kicad_path(&p_str, &file) {
                                    out.push(SymbolInstanceLocation {
                                        reference: inst_ref,
                                        symbol_uuid: sym_uuid.clone(),
                                        sheet_file: file.clone(),
                                        instance_path: node.instance_path.clone(),
                                        sheet_name: node.name.clone(),
                                        unit,
                                    });
                                    matched_from_instances = true;
                                }
                            }
                        }
                    }
                }

                if !matched_from_instances {
                    let prop_ref = sheet_prop(sym, "Reference", "Reference");
                    if prop_ref == reference {
                        if let Some(node) = file_nodes.first() {
                            out.push(SymbolInstanceLocation {
                                reference: prop_ref,
                                symbol_uuid: sym_uuid,
                                sheet_file: file.clone(),
                                instance_path: node.instance_path.clone(),
                                sheet_name: node.name.clone(),
                                unit: default_unit,
                            });
                        }
                    }
                }
            }
        }
        out
    }

    /// Map every symbol UUID in `instance_path`'s `.kicad_sch` to its per-instance reference.
    pub fn refs_for_instance(&self, instance_path: &str) -> HashMap<String, String> {
        let mut map = HashMap::new();
        let Some(node) = self.find_by_path(instance_path) else {
            return map;
        };
        let Ok(root) = parse_sch_file(&node.file) else {
            return map;
        };
        let target_full = self.kicad_instance_path(node);
        let single = !self.nodes.iter().any(|n| n.depth == 0 && n.instance_path != "/");
        for sym in root.all("symbol") {
            let sym_uuid = sym.get("uuid").map(|u| u.arg(0)).unwrap_or_default();
            if sym_uuid.is_empty() {
                continue;
            }
            let mut found = None;
            if let Some(instances) = sym.get("instances") {
                'outer: for proj in instances.all("project") {
                    for p in proj.all("path") {
                        let p_str = p.arg(0);
                        if p_str == target_full
                            || p_str == node.instance_path
                            || (single && node.instance_path != "/" && p_str.ends_with(&node.instance_path))
                        {
                            if let Some(r) = p.get("reference").map(|r| r.arg(0)) {
                                found = Some(r);
                                break 'outer;
                            }
                        }
                    }
                }
            }
            let reference = found.unwrap_or_else(|| sheet_prop(sym, "Reference", "Reference"));
            if !reference.is_empty() {
                map.insert(sym_uuid, reference);
            }
        }
        map
    }
}

/// Interactive schematic hierarchy navigation state.
#[derive(Debug, Clone)]
pub struct HierarchyNavState {
    pub tree: Option<HierarchyTree>,
    pub active_path: String,
    pub back_stack: Vec<String>,
    pub forward_stack: Vec<String>,
    pub sidebar_open: bool,
    pub filter: String,
    /// Files of sheets drawn here, which are made when the schematic is saved.
    pub new_files: Vec<PathBuf>,
}

impl Default for HierarchyNavState {
    fn default() -> Self {
        Self {
            tree: None,
            active_path: "/".to_string(),
            back_stack: Vec::new(),
            forward_stack: Vec::new(),
            sidebar_open: true,
            filter: String::new(),
            new_files: Vec::new(),
        }
    }
}

impl HierarchyNavState {
    pub fn load_root(&mut self, root_sch: &Path) -> Result<(), String> {
        let tree = HierarchyTree::from_root(root_sch)?;
        self.tree = Some(tree);
        self.active_path = "/".to_string();
        self.back_stack.clear();
        self.forward_stack.clear();
        Ok(())
    }

    /// Sync active path when the user opens a `.kicad_sch` file directly (e.g. from project tree).
    pub fn sync_open_file(&mut self, file: &Path) {
        let Some(tree) = &self.tree else {
            return;
        };
        if tree
            .find_by_path(&self.active_path)
            .is_some_and(|n| n.file == file)
        {
            return;
        }
        if let Some(first) = tree.find_by_file(file).first() {
            self.active_path = first.instance_path.clone();
        }
    }

    pub fn active_node(&self) -> Option<&SheetNode> {
        self.tree.as_ref()?.find_by_path(&self.active_path)
    }

    /// The project of the sheet copy on screen, and KiCad's full path of it.
    pub fn active_instance(&self) -> Option<(String, String)> {
        let tree = self.tree.as_ref()?;
        let project = tree.root_file.file_stem()?.to_string_lossy().into_owned();
        Some((project, tree.kicad_instance_path(tree.find_by_path(&self.active_path)?)))
    }

    pub fn can_leave(&self) -> bool {
        self.active_node().is_some_and(|n| n.depth > 0)
    }

    pub fn can_go_back(&self) -> bool {
        !self.back_stack.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.forward_stack.is_empty()
    }

    /// Navigate to a specific sheet instance path, returning the `.kicad_sch` file to open.
    pub fn enter_sheet(&mut self, instance_path: &str) -> Option<PathBuf> {
        let file = self.tree.as_ref()?.find_by_path(instance_path)?.file.clone();
        if self.active_path != instance_path {
            self.back_stack.push(self.active_path.clone());
            self.forward_stack.clear();
            self.active_path = instance_path.to_string();
        }
        Some(file)
    }

    /// Leave the current sub-sheet and return to its parent sheet (`Alt+Backspace`).
    pub fn leave_sheet(&mut self) -> Option<PathBuf> {
        let parent = self
            .tree
            .as_ref()?
            .parent_of(&self.active_path)?
            .instance_path
            .clone();
        self.enter_sheet(&parent)
    }

    pub fn go_back(&mut self) -> Option<PathBuf> {
        let prev = self.back_stack.pop()?;
        let file = self.tree.as_ref()?.find_by_path(&prev)?.file.clone();
        self.forward_stack.push(self.active_path.clone());
        self.active_path = prev;
        Some(file)
    }

    pub fn go_forward(&mut self) -> Option<PathBuf> {
        let next = self.forward_stack.pop()?;
        let file = self.tree.as_ref()?.find_by_path(&next)?.file.clone();
        self.back_stack.push(self.active_path.clone());
        self.active_path = next;
        Some(file)
    }
}

/// User actions emitted by the hierarchy breadcrumb bar and sheet tree sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HierarchyAction {
    NavigateTo {
        instance_path: String,
        file: PathBuf,
    },
    /// Ask for the page of a sheet.
    EditPage {
        instance_path: String,
    },
    LeaveSheet,
    GoBack,
    GoForward,
    ToggleSidebar,
    PlaceSheet,
    PlaceSheetPin,
}

pub type HierarchyCallback = Rc<dyn Fn(HierarchyAction, &mut Window, &mut App)>;

/// Render the compact 26px hierarchical breadcrumb bar above the schematic canvas.
pub fn render_breadcrumb_bar(
    state: &HierarchyNavState,
    theme: &Theme,
    on_action: &HierarchyCallback,
) -> impl IntoElement {
    breadcrumb_bar(state, theme, on_action, f32::INFINITY)
}

pub(crate) fn breadcrumb_bar(
    state: &HierarchyNavState,
    theme: &Theme,
    on_action: &HierarchyCallback,
    width: f32,
) -> impl IntoElement {
    let compact = width < 600.;
    let nav_btn = |img: Icon, label: &'static str, enabled: bool, action: HierarchyAction| {
        let cb = on_action.clone();
        let tint = if enabled { theme.text() } else { theme.faint() };
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(3.0))
            .px(px(6.0))
            .py(px(2.0))
            .bg(if enabled { theme.raise() } else { theme.panel() })
            .border_1()
            .border_color(theme.line())
            .text_size(px(10.0))
            .text_color(tint)
            .when(enabled, |el| {
                el.cursor_pointer()
                    .hover(|s| s.bg(theme.hover()))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cb(action.clone(), window, cx);
                    })
            })
            .flex_shrink_0()
            .child(icon(img).size(px(12.0)).text_color(tint))
            .when(!label.is_empty(), |el| el.child(label))
    };

    let mut crumbs = div().min_w_0().overflow_hidden().flex().flex_row().items_center().gap_1();
    if let Some(tree) = &state.tree {
        let chain = tree.breadcrumbs(&state.active_path);
        for (idx, node) in chain.iter().enumerate() {
            if compact && idx + 1 < chain.len() { continue; }
            if idx > 0 && !compact {
                crumbs = crumbs.child(
                    div()
                        .text_size(px(10.0))
                        .text_color(theme.faint())
                        .child("/"),
                );
            }
            let is_current = idx + 1 == chain.len();
            let instance_path = node.instance_path.clone();
            let file = node.file.clone();
            let cb = on_action.clone();
            let label = if node.page.is_empty() { node.name.clone() } else { format!("{} (p.{})", node.name, node.page) };
            crumbs = crumbs.child(
                div()
                    .id(("sheet-crumb", idx))
                    .min_w_0()
                    .truncate()
                    .tooltip(crate::ui::tooltip(label.clone(), None, *theme))
                    .px(px(5.0))
                    .py(px(1.0))
                    .cursor_pointer()
                    .bg(if is_current {
                        theme.active()
                    } else {
                        theme.panel()
                    })
                    .border_1()
                    .border_color(if is_current {
                        theme.accent()
                    } else {
                        theme.panel()
                    })
                    .text_size(px(11.0))
                    .text_color(if is_current {
                        theme.text()
                    } else {
                        theme.dim()
                    })
                    .hover(|s| s.bg(theme.hover()))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cb(
                            HierarchyAction::NavigateTo {
                                instance_path: instance_path.clone(),
                                file: file.clone(),
                            },
                            window,
                            cx,
                        );
                    })
                    .child(SharedString::from(label)),
            );
        }
    } else {
        crumbs = crumbs.child(
            div()
                .text_size(px(11.0))
                .text_color(theme.dim())
                .child("Root Schematic"),
        );
    }

    let sheet_count = state.tree.as_ref().map(|t| t.nodes.len()).unwrap_or(1);
    let pin_count = state.active_node().map(|n| n.pins.len()).unwrap_or(0);
    let cb_sheet = on_action.clone();
    let cb_pin = on_action.clone();

    div()
        .h(px(26.0))
        .flex_shrink_0()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .px_2()
        .bg(theme.panel())
        .border_b_1()
        .border_color(theme.line())
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .min_w_0()
                .gap_1()
                .child(nav_btn(
                    Icon::Hierarchy,
                    "Sheets",
                    true,
                    HierarchyAction::ToggleSidebar,
                ))
                .child(nav_btn(
                    Icon::ChevronLeft,
                    "",
                    state.can_go_back(),
                    HierarchyAction::GoBack,
                ))
                .child(nav_btn(
                    Icon::ChevronRight,
                    "",
                    state.can_go_forward(),
                    HierarchyAction::GoForward,
                ))
                .child(nav_btn(
                    Icon::SheetLeave,
                    "Up",
                    state.can_leave(),
                    HierarchyAction::LeaveSheet,
                ))
                .child(div().w(px(6.0)))
                .child(crumbs),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .flex_shrink_0()
                .gap_2()
                .when(width >= 720., |row| row.child(
                    div()
                        .text_size(px(10.0))
                        .text_color(theme.faint())
                        .child(SharedString::from(format!(
                            "{sheet_count} sheet{}",
                            if sheet_count == 1 { "" } else { "s" }
                        ))),
                ))
                .when(width >= 720. && pin_count > 0, |el| {
                    el.child(
                        div()
                            .text_size(px(10.0))
                            .text_color(theme.info())
                            .child(SharedString::from(format!("{pin_count} pins"))),
                    )
                })
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .px(px(6.0))
                        .py(px(1.0))
                        .bg(theme.raise())
                        .border_1()
                        .border_color(theme.line())
                        .cursor_pointer()
                        .text_size(px(10.0))
                        .text_color(theme.dim())
                        .hover(|s| s.bg(theme.hover()).text_color(theme.text()))
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            cb_sheet(HierarchyAction::PlaceSheet, window, cx);
                        })
                        .id("hier-place-Sheet")
                        .tooltip(crate::ui::tooltip("Place Sheet", Some("S"), *theme))
                        .child(icon(Icon::Sheet).size(px(12.0)).text_color(theme.dim()))
                        .when(!compact, |d| d.child("Sheet (S)")),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .px(px(6.0))
                        .py(px(1.0))
                        .bg(theme.raise())
                        .border_1()
                        .border_color(theme.line())
                        .cursor_pointer()
                        .text_size(px(10.0))
                        .text_color(theme.dim())
                        .hover(|s| s.bg(theme.hover()).text_color(theme.text()))
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            cb_pin(HierarchyAction::PlaceSheetPin, window, cx);
                        })
                        .id("hier-place-SheetPin")
                        .tooltip(crate::ui::tooltip("Place Sheet Pin", None, *theme))
                        .child(icon(Icon::SheetPin).size(px(12.0)).text_color(theme.dim()))
                        .when(!compact, |d| d.child("Sheet Pin")),
                ),
        )
}

/// Render the collapsible left-side Sheet Hierarchy sidebar.
pub fn render_hierarchy_sidebar(
    state: &HierarchyNavState,
    theme: &Theme,
    on_action: &HierarchyCallback,
) -> impl IntoElement {
    let mut list = div()
        .id("schematic-hierarchy-tree-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .py_1();

    if let Some(tree) = &state.tree {
        let needle = state.filter.to_ascii_lowercase();
        for node in &tree.nodes {
            if !needle.is_empty()
                && !node.name.to_ascii_lowercase().contains(&needle)
                && !node
                    .file
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_ascii_lowercase()
                    .contains(&needle)
            {
                continue;
            }
            let active = node.instance_path == state.active_path;
            let indent = (node.depth.min(8) as f32) * 12.0;
            let instance_path = node.instance_path.clone();
            let file = node.file.clone();
            let cb = on_action.clone();

            let new = node.missing && state.new_files.contains(&node.file);
            let lost = node.missing && !new;
            let badge = if new {
                "new".to_string()
            } else if node.missing {
                "missing".to_string()
            } else if node.looped {
                "loop".to_string()
            } else {
                format!("{}sym", node.symbol_count)
            };
            let page = (!lost && !node.looped).then(|| {
                let cb = on_action.clone();
                let instance_path = node.instance_path.clone();
                div()
                    .id(SharedString::from(format!("page-{instance_path}")))
                    .px_1()
                    .rounded_sm()
                    .text_size(px(9.0))
                    .text_color(theme.dim())
                    .hover(|s| s.bg(theme.line()).text_color(theme.text()))
                    .tooltip(crate::ui::tooltip("Change the page number", None, *theme))
                    .child(if node.page.is_empty() { "p.–".to_owned() } else { format!("p.{}", node.page) })
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        cb(HierarchyAction::EditPage { instance_path: instance_path.clone() }, window, cx);
                    })
            });

            list = list.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .pl(px(8.0 + indent))
                    .pr_2()
                    .py(px(3.0))
                    .cursor_pointer()
                    .bg(if active { theme.active() } else { theme.panel() })
                    .border_l_2()
                    .border_color(if active { theme.accent() } else { theme.panel() })
                    .hover(|s| s.bg(theme.hover()))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cb(
                            HierarchyAction::NavigateTo {
                                instance_path: instance_path.clone(),
                                file: file.clone(),
                            },
                            window,
                            cx,
                        );
                    })
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .overflow_hidden()
                            .child(
                                icon(if node.depth == 0 {
                                    Icon::Schematic
                                } else {
                                    Icon::Sheet
                                })
                                .size(px(12.0))
                                .text_color(if active {
                                    theme.accent()
                                } else {
                                    theme.faint()
                                }),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(if lost || node.looped {
                                        theme.danger()
                                    } else if active {
                                        theme.text()
                                    } else {
                                        theme.dim()
                                    })
                                    .child(SharedString::from(node.name.clone())),
                            ),
                    )
                    .child(div().flex().flex_none().items_center().children(page).child(
                        div()
                            .text_size(px(9.0))
                            .text_color(if lost || node.looped {
                                theme.danger()
                            } else {
                                theme.faint()
                            })
                            .child(SharedString::from(badge)),
                    )),
            );
        }
    } else {
        list = list.child(
            div()
                .px_2()
                .py_2()
                .text_size(px(11.0))
                .text_color(theme.faint())
                .child("No schematic hierarchy loaded."),
        );
    }

    div()
        .w(px(216.0))
        .h_full()
        .flex()
        .flex_col()
        .bg(theme.panel())
        .border_r_1()
        .border_color(theme.line())
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_1()
                .px_2()
                .py(px(5.0))
                .bg(theme.raise())
                .border_b_1()
                .border_color(theme.line())
                .text_size(px(10.0))
                .text_color(theme.dim())
                .child(icon(Icon::Hierarchy).size(px(12.0)).text_color(theme.dim()))
                .child("SCHEMATIC HIERARCHY"),
        )
        .child(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinct_top_sheets_keep_their_own_paths_and_pages() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first");
        let second = dir.path().join("second");
        std::fs::File::create(&second).unwrap();
        std::fs::File::create(&first).unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        let tops = [
            serde_json::json!({"filename":"sub/../first", "uuid":"a", "name":"One"}),
            serde_json::json!({"filename":"second", "uuid":"b", "name":"Two"}),
        ];
        let screen = sexpr::parse("(kicad_sch (uuid screen) (sheet_instances (path \"/\" (page 1))))").unwrap();
        for (project, expected) in [
            (serde_json::json!({"meta":{"version":1}}), "first"),
            (serde_json::json!({}), "Root"),
            (serde_json::json!({"schematic":{"top_level_sheets":[{"filename":"first","name":"A{slash}B"}]}}), "A/B"),
        ] {
            let tree = HierarchyTree::read_tops(&first, Rc::new(screen.clone()), Some(&project), &mut |_| unreachable!()).unwrap();
            assert_eq!(tree.nodes[0].variable_name, expected);
            assert_eq!(tree.name_path("/"), "/");
        }
        let single = serde_json::json!({"schematic":{"top_level_sheets":[tops[0]]}});
        let one = HierarchyTree::read_tops(&first, Rc::new(screen.clone()), Some(&single), &mut |_| unreachable!()).unwrap();
        assert_eq!(one.nodes[0].name, "first");
        assert_eq!(one.nodes[0].variable_name, "One");
        assert_eq!(one.nodes[0].variable_file, "first");
        let project = serde_json::json!({"schematic":{"top_level_sheets":tops}});
        let tree = HierarchyTree::read_tops(&first, Rc::new(screen.clone()), Some(&project), &mut |f| {
            assert_eq!(f, second);
            Ok(screen.clone())
        }).unwrap();
        assert_eq!(tree.count(), 2);
        assert_eq!(tree.nodes[0].file, first);
        assert_eq!(tree.kicad_instance_path(&tree.nodes[0]), "/a");
        assert_eq!(tree.nodes[1].page, "2");
        assert_eq!(tree.nodes[1].name, "Two");
        assert_eq!(tree.kicad_instance_path(&tree.nodes[1]), "/b");
        for node in &tree.nodes {
            assert_eq!(node.board_path(), "");
            assert!(tree.parent_of(&node.instance_path).is_none());
            assert!(tree.children_of(&node.instance_path).is_empty());
        }
    }

    fn write_tmp(dir: &Path, name: &str, body: &str) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, body).unwrap();
        p
    }

    #[test]
    fn hierarchy_tree_tracks_multi_instance_sheets_and_navigation() {
        let dir = std::env::temp_dir().join(format!(
            "kicad_blood_hier_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let _child = write_tmp(
            &dir,
            "channel.kicad_sch",
            r#"(kicad_sch (version 20261130) (uuid "child-root")
  (symbol (lib_id "Device:R") (at 10 10 0) (uuid "r1"))
  (wire (pts (xy 0 0) (xy 10 0)) (uuid "w1"))
)"#,
        );
        let root = write_tmp(
            &dir,
            "top.kicad_sch",
            r#"(kicad_sch (version 20261130) (uuid "top-root")
  (sheet (at 20 20) (size 30 20) (uuid "ch1-uuid")
    (property "Sheetname" "Channel 1" (at 20 19 0))
    (property "Sheetfile" "channel.kicad_sch" (at 20 41 0))
    (pin "VIN" input (at 20 25 180) (uuid "p1"))
    (instances (project "demo" (path "/top-root" (page "2"))))
  )
  (sheet (at 60 20) (size 30 20) (uuid "ch2-uuid")
    (property "Sheetname" "Channel 2" (at 60 19 0))
    (property "Sheetfile" "channel.kicad_sch" (at 60 41 0))
    (pin "VIN" input (at 60 25 180) (uuid "p2"))
    (instances (project "demo" (path "/top-root" (page "3"))))
  )
)"#,
        );

        let mut nav = HierarchyNavState::default();
        nav.load_root(&root).unwrap();
        let tree = nav.tree.as_mut().unwrap();
        assert_eq!(tree.nodes.len(), 3);
        assert_eq!(tree.unique_files().len(), 2);
        assert_eq!(tree.children_of("/").len(), 2);
        assert_eq!(tree.name_path("/"), "/");
        assert_eq!(tree.nodes[1].name, "Channel 1");
        assert_eq!(tree.nodes[1].pins.len(), 1);
        assert_eq!(tree.nodes[1].symbol_count, 1);
        tree.update_counts(&dir.join("channel.kicad_sch"), 4, 7);
        assert_eq!((tree.nodes[0].symbol_count, tree.nodes[0].wire_count), (0, 0));
        assert_eq!((tree.nodes[1].symbol_count, tree.nodes[1].wire_count), (4, 7));
        assert_eq!((tree.nodes[2].symbol_count, tree.nodes[2].wire_count), (4, 7));

        // Mixed-path alias (`channel.kicad_sch` and `sub/../channel.kicad_sch`) updates both nodes.
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let alias_root = dir.join("alias.kicad_sch");
        std::fs::write(
            &alias_root,
            r#"(kicad_sch (version 20261130) (uuid "alias-root")
  (sheet (at 20 20) (size 30 20) (uuid "a1")
    (property "Sheetname" "Direct" (at 20 19 0))
    (property "Sheetfile" "channel.kicad_sch" (at 20 41 0))
    (instances (project "alias" (path "/alias-root" (page "2"))))
  )
  (sheet (at 60 20) (size 30 20) (uuid "a2")
    (property "Sheetname" "Aliased" (at 60 19 0))
    (property "Sheetfile" "sub/../channel.kicad_sch" (at 60 41 0))
    (instances (project "alias" (path "/alias-root" (page "3"))))
  )
)"#,
        ).unwrap();
        let mut alias_tree = HierarchyTree::from_root(&alias_root).unwrap();
        alias_tree.update_counts(&dir.join("channel.kicad_sch"), 9, 3);
        assert_eq!((alias_tree.nodes[1].symbol_count, alias_tree.nodes[1].wire_count), (9, 3));
        assert_eq!((alias_tree.nodes[2].symbol_count, alias_tree.nodes[2].wire_count), (9, 3));
        alias_tree.update_counts(&dir.join("sub/../channel.kicad_sch"), 5, 2);
        assert_eq!((alias_tree.nodes[1].symbol_count, alias_tree.nodes[1].wire_count), (5, 2));
        assert_eq!((alias_tree.nodes[2].symbol_count, alias_tree.nodes[2].wire_count), (5, 2));

        let ch1_file = nav.enter_sheet("/ch1-uuid").unwrap();
        assert_eq!(ch1_file, dir.join("channel.kicad_sch"));
        assert_eq!(nav.tree.as_ref().unwrap().breadcrumbs(&nav.active_path).len(), 2);
        assert!(nav.can_leave());
        assert!(nav.can_go_back());

        let back_root = nav.leave_sheet().unwrap();
        assert_eq!(back_root, root);
        assert!(!nav.can_leave());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn multi_instance_sheets_resolve_per_instance_references() {
        let dir = std::env::temp_dir().join(format!(
            "kicad_blood_hier_inst_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let _child = write_tmp(
            &dir,
            "channel.kicad_sch",
            r#"(kicad_sch (version 20261130) (uuid "child-root")
  (symbol (lib_id "Device:R") (at 10 10 0) (unit 1) (uuid "sym-r-ch")
    (property "Reference" "R201" (at 10 10 0))
    (instances
      (project "qpp"
        (path "/top-root/ch1-uuid" (reference "R201") (unit 1))
        (path "/top-root/ch2-uuid" (reference "R301") (unit 1))
      )
    )
  )
)"#,
        );
        let root = write_tmp(
            &dir,
            "top.kicad_sch",
            r#"(kicad_sch (version 20261130) (uuid "top-root")
  (sheet (at 20 20) (size 30 20) (uuid "ch1-uuid")
    (property "Sheetname" "Channel 1" (at 20 19 0))
    (property "Sheetfile" "channel.kicad_sch" (at 20 41 0))
  )
  (sheet (at 60 20) (size 30 20) (uuid "ch2-uuid")
    (property "Sheetname" "Channel 2" (at 60 19 0))
    (property "Sheetfile" "channel.kicad_sch" (at 60 41 0))
  )
)"#,
        );

        let tree = HierarchyTree::from_root(&root).unwrap();
        let r201 = tree.resolve_reference("R201");
        assert_eq!(r201.len(), 1);
        assert_eq!(r201[0].instance_path, "/ch1-uuid");
        assert_eq!(r201[0].sheet_name, "Channel 1");
        assert_eq!(r201[0].symbol_uuid, "sym-r-ch");

        let r301 = tree.resolve_reference("R301");
        assert_eq!(r301.len(), 1);
        assert_eq!(r301[0].instance_path, "/ch2-uuid");
        assert_eq!(r301[0].sheet_name, "Channel 2");

        let ch2_refs = tree.refs_for_instance("/ch2-uuid");
        assert_eq!(ch2_refs.get("sym-r-ch").map(String::as_str), Some("R301"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pages_follow_kicads_rule() {
        let dir = std::env::temp_dir().join(format!("kicad_blood_pages_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Two copies of a sheet that itself has one inside, which has a page in each copy.
        write_tmp(&dir, "inner.kicad_sch", "(kicad_sch)");
        write_tmp(
            &dir,
            "mid.kicad_sch",
            r#"(kicad_sch (sheet (at 1 1) (uuid "i") (property "Sheetname" "In") (property "Sheetfile" "inner.kicad_sch")
                (instances (project "t" (path "/r/b" (page "B2")) (path "/r/a" (page "4"))))))"#,
        );
        let sheet = |id: &str, x: f64, page: &str| {
            let page = if page.is_empty() { String::new() } else { format!(r#"(instances (project "t" (path "/r" (page "{page}"))))"#) };
            format!(r#"(sheet (at {x} 5) (uuid "{id}") (property "Sheetname" "{id}") (property "Sheetfile" "mid.kicad_sch") {page})"#)
        };
        let pages = |sheets: String, end: &str| {
            let root = write_tmp(&dir, "t.kicad_sch", &format!(r#"(kicad_sch (uuid "r") {sheets} {end})"#));
            let tree = HierarchyTree::from_root(&root).unwrap();
            tree.nodes.iter().map(|n| format!("{}={}", n.instance_path, n.page)).collect::<Vec<_>>().join(" ")
        };
        assert_eq!(pages(sheet("b", 9., "3") + &sheet("a", 1., "10"), ""), "/=1 /b=3 /b/i=B2 /a=10 /a/i=4");
        // The left one keeps the number they share. One empty page stays, and comes last.
        assert_eq!(pages(sheet("b", 9., "3") + &sheet("a", 1., "3"), ""), "/=1 /b=2 /b/i=B2 /a=3 /a/i=4");
        assert_eq!(pages(sheet("b", 9., "2") + &sheet("a", 1., ""), ""), "/=1 /b=2 /b/i=B2 /a= /a/i=4");
        // Of two pages that are there twice, the lower one is put right first.
        let twice = r#"(sheet (at 5 5) (uuid "c") (property "Sheetname" "c") (property "Sheetfile" "x.kicad_sch") (instances (project "t" (path "/r" (page "4")))))"#;
        assert_eq!(pages(sheet("b", 9., "2") + &sheet("a", 8., "2") + twice, ""), "/=1 /a=2 /a/i=5 /b=3 /b/i=B2 /c=4");
        let old = r#"(sheet_instances (path "/" (page "7")) (path "/a/" (page "8")))"#;
        assert_eq!(pages(sheet("b", 9., "2") + &sheet("a", 1., ""), old), "/=7 /b=2 /b/i=B2 /a=8 /a/i=4");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_page_is_written_for_one_copy() {
        let sheet = sexpr::parse(r#"(sheet (uuid "s") (instances (project "t" (path "/r/a" (page "2")) (path "/r/b" (page "3")))))"#).unwrap();
        let next = with_page(&sheet, "t", "/r/b", "9");
        assert_eq!([sheet_page(&next, "/r/a"), sheet_page(&next, "/r/b")].map(Option::unwrap), ["2", "9"]);
        let next = with_page(&next, "u", "/q", "C");
        assert_eq!([sheet_page(&next, "/r/b"), sheet_page(&next, "/q")].map(Option::unwrap), ["9", "C"]);
        assert_eq!(sheet_page(&with_page(&sexpr::parse("(sheet)").unwrap(), "t", "/r", "5"), "/r").unwrap(), "5");
    }

    /// Prints where each sheet of KICAD_TEST_FILE is, and its page.
    #[test]
    #[ignore = "KICAD_TEST_FILE"]
    fn pages_as_shown() {
        let tree = HierarchyTree::from_root(std::env::var_os("KICAD_TEST_FILE").unwrap().as_ref()).unwrap();
        for n in tree.nodes.iter().filter(|n| !n.looped) {
            println!("PAGE {}|{}/{}", tree.name_path(&n.instance_path), n.page, tree.count());
        }
    }
}

#[test]
#[ignore = "KICAD_TEST_FILE pointing to KiCad issue23403.kicad_sch"]
fn separate_project_roots_share_a_child() {
    let mut nav = HierarchyNavState::default();
    nav.load_root(Path::new(&std::env::var_os("KICAD_TEST_FILE").unwrap())).unwrap();
    let tree = nav.tree.as_ref().unwrap();
    assert_eq!(tree.count(), 4);
    assert_eq!(tree.unique_files().len(), 3);
    let roots = tree.nodes.iter().filter(|n| n.depth == 0).collect::<Vec<_>>();
    assert_eq!(roots.len(), 2);
    assert_eq!(tree.children_of("/").len(), 1);
    let second = roots[1].instance_path.clone();
    let children = tree.children_of(&second);
    assert_eq!(children.len(), 1);
    let child = children[0];
    assert_eq!(child.file, tree.children_of("/")[0].file);
    assert_eq!(tree.name_path("/"), "/Root/");
    assert_eq!(tree.name_path(&tree.children_of("/")[0].instance_path), "/Root/shared1/");
    assert_eq!(tree.name_path(&second), "/top_level_sheet_1/");
    assert_eq!(tree.name_path(&child.instance_path), "/top_level_sheet_1/shared1/");
    assert_eq!(tree.breadcrumbs(&child.instance_path).len(), 2);
    assert_eq!(tree.resolve_reference("C1")[0].instance_path, child.instance_path);
    assert_eq!(tree.kicad_instance_path(child), "/ccc7e5dc-77b6-4792-b9b6-8eaa039374d5/721e2e69-2870-4f3f-9d5a-3b28fa2c5f6b");
    assert_eq!(child.page, "4");
    assert_eq!(child.board_path(), "/721e2e69-2870-4f3f-9d5a-3b28fa2c5f6b");
    let path = child.instance_path.clone();
    nav.enter_sheet(&path).unwrap();
    nav.leave_sheet().unwrap();
    assert_eq!(nav.active_path, second);
    assert_eq!(nav.active_node().unwrap().page, "3");
    assert!(!nav.can_leave());
    nav.go_back().unwrap();
    assert_eq!(nav.active_path, path);
}
