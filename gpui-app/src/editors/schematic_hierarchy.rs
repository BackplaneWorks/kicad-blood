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
    /// KiCad hierarchical path, e.g. `"/"` or `"/a1b2c3d4"` or `"/a1b2c3d4/e5f6a7b8"`.
    pub instance_path: String,
    /// Sheet UUID from the parent `(sheet (uuid ...))` block, or root schematic UUID.
    pub sheet_uuid: String,
    /// Display name (Sheetname property, or file stem for root).
    pub name: String,
    /// Absolute or project-relative path to the `.kicad_sch` file.
    pub file: PathBuf,
    /// Optional KiCad page number from `(instances ...)`.
    pub page: Option<u32>,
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

/// Complete hierarchical tree of a KiCad schematic project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HierarchyTree {
    pub root_file: PathBuf,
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

fn sheet_page(sheet: &Sexpr) -> Option<u32> {
    sheet
        .at(&["instances", "project", "path", "page"])
        .and_then(|p| p.arg(0).parse::<u32>().ok())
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

fn walk_children(
    file: &Path,
    parent_path: &str,
    depth: usize,
    trail: &mut Vec<PathBuf>,
    out: &mut Vec<SheetNode>,
) {
    let Ok(root) = parse_sch_file(file) else {
        return;
    };
    let dir = file.parent().unwrap_or(Path::new("."));
    let mut children: Vec<&Sexpr> = root.all("sheet").collect();
    children.sort_by_key(|s| sheet_page(s).unwrap_or(u32::MAX));

    for (idx, sheet) in children.into_iter().enumerate() {
        let name = {
            let raw = sheet_prop(sheet, "Sheetname", "Sheet name");
            if raw.is_empty() {
                format!("Sheet {}", idx + 1)
            } else {
                raw
            }
        };
        let file_rel = sheet_prop(sheet, "Sheetfile", "Sheet file");
        let child_file = dir.join(&file_rel);
        let uuid = sheet
            .get("uuid")
            .map(|u| u.arg(0))
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| format!("sheet-{}", idx + 1));

        let instance_path = if parent_path == "/" {
            format!("/{uuid}")
        } else {
            format!("{parent_path}/{uuid}")
        };

        let looped = trail.contains(&child_file);
        let missing = !child_file.is_file();
        let (symbol_count, wire_count) = if !missing && !looped {
            parse_sch_file(&child_file)
                .map(|s| count_symbols_and_wires(&s))
                .unwrap_or((0, 0))
        } else {
            (0, 0)
        };

        out.push(SheetNode {
            instance_path: instance_path.clone(),
            sheet_uuid: uuid,
            name,
            file: child_file.clone(),
            page: sheet_page(sheet),
            depth,
            symbol_count,
            wire_count,
            pins: sheet_pins(sheet),
            missing,
            looped,
        });

        if !missing && !looped && depth < 32 {
            trail.push(child_file.clone());
            walk_children(&child_file, &instance_path, depth + 1, trail, out);
            trail.pop();
        }
    }
}

impl HierarchyTree {
    /// Parse a root `.kicad_sch` file and build its complete multi-sheet hierarchy tree.
    pub fn from_root(root_sch: &Path) -> Result<Self, String> {
        let root_sexpr = parse_sch_file(root_sch)?;
        let root_uuid = root_sexpr
            .get("uuid")
            .map(|u| u.arg(0))
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| "root".to_string());
        let (symbol_count, wire_count) = count_symbols_and_wires(&root_sexpr);

        let mut nodes = vec![SheetNode {
            instance_path: "/".to_string(),
            sheet_uuid: root_uuid.clone(),
            name: stem(root_sch),
            file: root_sch.to_path_buf(),
            page: Some(1),
            depth: 0,
            symbol_count,
            wire_count,
            pins: Vec::new(),
            missing: false,
            looped: false,
        }];

        let mut trail = vec![root_sch.to_path_buf()];
        walk_children(root_sch, "/", 1, &mut trail, &mut nodes);

        Ok(Self {
            root_file: root_sch.to_path_buf(),
            root_uuid,
            nodes,
        })
    }

    pub fn find_by_path(&self, instance_path: &str) -> Option<&SheetNode> {
        self.nodes.iter().find(|n| n.instance_path == instance_path)
    }

    pub fn find_by_file(&self, file: &Path) -> Vec<&SheetNode> {
        self.nodes.iter().filter(|n| n.file == file).collect()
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
        if instance_path == "/" {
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
            .filter(|n| n.depth == parent_depth + 1 && n.instance_path.starts_with(&prefix))
            .collect()
    }

    /// Return the breadcrumb chain from root (`"/"`) down to `instance_path`.
    pub fn breadcrumbs(&self, instance_path: &str) -> Vec<&SheetNode> {
        let mut chain = Vec::new();
        if let Some(root) = self.find_by_path("/") {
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
        if node.instance_path == "/" {
            format!("/{}", self.root_uuid)
        } else {
            format!("/{}{}", self.root_uuid, node.instance_path)
        }
    }

    /// Match a KiCad `(path "...")` string from a symbol's `(instances ...)` block to a `SheetNode`.
    fn match_kicad_path(&self, kicad_path: &str, file: &Path) -> Option<&SheetNode> {
        let trimmed = kicad_path.trim_end_matches('/');
        for node in &self.nodes {
            if node.file != file {
                continue;
            }
            let full = self.kicad_instance_path(node);
            if trimmed == full || trimmed == node.instance_path {
                return Some(node);
            }
            if node.instance_path != "/" && trimmed.ends_with(&node.instance_path) {
                return Some(node);
            }
        }
        None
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
                            || (node.instance_path != "/" && p_str.ends_with(&node.instance_path))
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
        self.active_path != "/"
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
            let label = match node.page {
                Some(p) => format!("{} (p.{p})", node.name),
                None => node.name.clone(),
            };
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

            let badge = if node.missing {
                "missing".to_string()
            } else if node.looped {
                "loop".to_string()
            } else if let Some(p) = node.page {
                format!("p.{p} · {}sym", node.symbol_count)
            } else {
                format!("{}sym", node.symbol_count)
            };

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
                                    .text_color(if node.missing || node.looped {
                                        theme.danger()
                                    } else if active {
                                        theme.text()
                                    } else {
                                        theme.dim()
                                    })
                                    .child(SharedString::from(node.name.clone())),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(9.0))
                            .text_color(if node.missing || node.looped {
                                theme.danger()
                            } else {
                                theme.faint()
                            })
                            .child(SharedString::from(badge)),
                    ),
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
        let tree = nav.tree.as_ref().unwrap();
        assert_eq!(tree.nodes.len(), 3);
        assert_eq!(tree.unique_files().len(), 2);
        assert_eq!(tree.children_of("/").len(), 2);
        assert_eq!(tree.nodes[1].name, "Channel 1");
        assert_eq!(tree.nodes[1].pins.len(), 1);
        assert_eq!(tree.nodes[1].symbol_count, 1);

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
}
