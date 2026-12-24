//! Schematic Editor dialogs & tools:
//! - Annotate Schematic dialog (scope, sort order, numbering strategy, live preview)
//! - Interactive BOM Editor (hierarchical extraction, natural ref sorting, DNP toggle, CSV export)
//! - Update PCB from Schematic (`F8`) & Back-Annotation dialog (live schematic↔PCB diff preview)
//! - SPICE Simulation Runner & GPUI Waveform Viewer (`ngspice -b` integration)

use std::collections::{BTreeMap};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;

use gpui::{
    App, Bounds, ContentMask, MouseButton, PathBuilder, Pixels, SharedString, Window, canvas, div,
    point, prelude::*, px, rgb,
};

use super::schematic_hierarchy::HierarchyTree;
use super::sexpr::{self, Sexpr};
use crate::engine::{Annotation, Numbering, UpdateKind, UpdateLine, UpdateOptions};
use crate::theme::Theme;
use crate::ui::icons::{Icon, icon};

// ============================================================================
// 1. Annotate Schematic Dialog
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AnnotateScope {
    #[default]
    EntireSchematic,
    CurrentSheetOnly,
}

impl AnnotateScope {
    pub fn label(self) -> &'static str {
        match self {
            Self::EntireSchematic => "Entire schematic",
            Self::CurrentSheetOnly => "Current sheet only",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AnnotateOrder {
    #[default]
    LeftToRight,
    TopToBottom,
}

impl AnnotateOrder {
    pub fn label(self) -> &'static str {
        match self {
            Self::LeftToRight => "Sort by X (left → right)",
            Self::TopToBottom => "Sort by Y (top → bottom)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AnnotateNumbering {
    #[default]
    KeepExisting,
    ResetAll,
    SheetBased100,
}

impl AnnotateNumbering {
    pub fn label(self) -> &'static str {
        match self {
            Self::KeepExisting => "Keep existing annotations",
            Self::ResetAll => "Reset existing annotations",
            Self::SheetBased100 => "Reset, start at sheet × 100",
        }
    }
}

#[derive(Debug, Clone)]
pub struct AnnotateDialogState {
    pub is_open: bool,
    pub scope: AnnotateScope,
    pub order: AnnotateOrder,
    pub numbering: AnnotateNumbering,
    pub start_index: u32,
    /// What the engine would do with these choices.
    pub plan: Annotation,
    /// Other sheets that Annotate writes to disk, by file name.
    pub elsewhere: Vec<String>,
    pub status_message: Option<String>,
}

impl Default for AnnotateDialogState {
    fn default() -> Self {
        Self {
            is_open: false,
            scope: AnnotateScope::EntireSchematic,
            order: AnnotateOrder::LeftToRight,
            numbering: AnnotateNumbering::KeepExisting,
            start_index: 1,
            plan: Annotation::default(),
            elsewhere: Vec::new(),
            status_message: None,
        }
    }
}

/// The list shows this many changes; the count under it tells of all.
const SHOWN: usize = 400;

impl AnnotateDialogState {
    /// The choices as the engine takes them. `sheet` is the path of uuids of the sheet on screen.
    pub fn numbering(&self, sheet: Option<String>) -> Numbering {
        Numbering {
            sheet: if self.scope == AnnotateScope::CurrentSheetOnly { sheet } else { None },
            by_y: self.order == AnnotateOrder::TopToBottom,
            reset: self.numbering != AnnotateNumbering::KeepExisting,
            by_page: self.numbering == AnnotateNumbering::SheetBased100,
            start: self.start_index,
        }
    }

    /// What Annotate will do, for the line beside its button.
    pub fn summary(&self) -> String {
        let n = self.plan.changes.len();
        let mut out = format!("{n} of {} references change.", self.plan.checked);
        if n > SHOWN {
            out += &format!(" The first {SHOWN} are listed.");
        }
        if !self.elsewhere.is_empty() {
            out += &format!(" Saves now, and Undo does not cover: {}.", self.elsewhere.join(", "));
        }
        for w in &self.plan.warnings {
            out += &format!(" {w}.");
        }
        out
    }
}

fn sym_prop(sym: &Sexpr, key: &str) -> String {
    sym.all("property")
        .find(|p| p.arg(0) == key)
        .map(|p| p.arg(1))
        .unwrap_or_default()
}

fn split_ref_prefix(reference: &str) -> (&str, Option<u32>) {
    let split_at = reference
        .find(|c: char| c.is_ascii_digit() || c == '?')
        .unwrap_or(reference.len());
    let prefix = &reference[..split_at];
    let suffix = &reference[split_at..];
    let num = suffix.parse::<u32>().ok();
    (prefix, num)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnnotateAction {
    Close,
    SetScope(AnnotateScope),
    SetOrder(AnnotateOrder),
    SetNumbering(AnnotateNumbering),
    ApplyAnnotate,
}

pub type AnnotateCallback = Rc<dyn Fn(AnnotateAction, &mut Window, &mut App)>;

pub fn render_annotate_dialog(
    state: &AnnotateDialogState,
    theme: &Theme,
    on_action: &AnnotateCallback,
) -> impl IntoElement {
    let cb_close = on_action.clone();
    let cb_apply = on_action.clone();

    let chip = |label: &'static str, active: bool, action: AnnotateAction| {
        let cb = on_action.clone();
        div()
            .px_2()
            .py(px(3.0))
            .cursor_pointer()
            .bg(if active { theme.active() } else { theme.raise() })
            .border_1()
            .border_color(if active { theme.accent() } else { theme.line() })
            .text_size(px(10.0))
            .text_color(if active { theme.text() } else { theme.dim() })
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cb(action.clone(), window, cx);
            })
            .child(label)
    };

    let mut preview_list = div()
        .id("annotate-preview-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .bg(theme.bg())
        .border_1()
        .border_color(theme.line());

    if state.plan.changes.is_empty() {
        preview_list = preview_list.child(
            div()
                .px_3()
                .py_3()
                .text_size(px(11.0))
                .text_color(if state.status_message.is_some() { theme.warn() } else { theme.ok() })
                .child(if state.status_message.is_some() {
                    "Nothing to show."
                } else {
                    "Every symbol already has the number these choices give it."
                }),
        );
    } else {
        for row in state.plan.changes.iter().take(SHOWN) {
            preview_list = preview_list.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px_2()
                    .py(px(3.0))
                    .border_b_1()
                    .border_color(theme.panel())
                    .text_size(px(10.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap_2()
                            .child(
                                div()
                                    .text_color(theme.warn())
                                    .child(SharedString::from(format!(
                                        "{} → {}",
                                        row.old, row.new
                                    ))),
                            )
                            .child(
                                div()
                                    .text_color(theme.text())
                                    .child(SharedString::from(row.value.clone())),
                            ),
                    )
                    .child(
                        div()
                            .text_color(theme.faint())
                            .child(SharedString::from(row.sheet.clone())),
                    ),
            );
        }
    }

    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .occlude()
        .bg(theme.overlay_backdrop())
        .child(
            div()
                .w(px(540.0))
                .h(px(420.0))
                .flex()
                .flex_col()
                .bg(theme.panel())
                .border_1()
                .border_color(theme.rule())
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .px_3()
                        .py_2()
                        .bg(theme.raise())
                        .border_b_1()
                        .border_color(theme.line())
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .text_size(px(12.0))
                                .text_color(theme.text())
                                .child(icon(Icon::Annotate).size(px(15.0)).text_color(theme.accent()))
                                .child("Annotate Schematic"),
                        )
                        .child(
                            div()
                                .cursor_pointer()
                                .text_size(px(11.0))
                                .text_color(theme.dim())
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    cb_close(AnnotateAction::Close, window, cx);
                                })
                                .child("Esc"),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .p_3()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap_1()
                                .child(chip(
                                    AnnotateScope::EntireSchematic.label(),
                                    state.scope == AnnotateScope::EntireSchematic,
                                    AnnotateAction::SetScope(AnnotateScope::EntireSchematic),
                                ))
                                .child(chip(
                                    AnnotateScope::CurrentSheetOnly.label(),
                                    state.scope == AnnotateScope::CurrentSheetOnly,
                                    AnnotateAction::SetScope(AnnotateScope::CurrentSheetOnly),
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap_1()
                                .child(chip(
                                    AnnotateOrder::LeftToRight.label(),
                                    state.order == AnnotateOrder::LeftToRight,
                                    AnnotateAction::SetOrder(AnnotateOrder::LeftToRight),
                                ))
                                .child(chip(
                                    AnnotateOrder::TopToBottom.label(),
                                    state.order == AnnotateOrder::TopToBottom,
                                    AnnotateAction::SetOrder(AnnotateOrder::TopToBottom),
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap_1()
                                .child(chip(
                                    AnnotateNumbering::KeepExisting.label(),
                                    state.numbering == AnnotateNumbering::KeepExisting,
                                    AnnotateAction::SetNumbering(AnnotateNumbering::KeepExisting),
                                ))
                                .child(chip(
                                    AnnotateNumbering::ResetAll.label(),
                                    state.numbering == AnnotateNumbering::ResetAll,
                                    AnnotateAction::SetNumbering(AnnotateNumbering::ResetAll),
                                ))
                                .child(chip(
                                    AnnotateNumbering::SheetBased100.label(),
                                    state.numbering == AnnotateNumbering::SheetBased100,
                                    AnnotateAction::SetNumbering(AnnotateNumbering::SheetBased100),
                                )),
                        )
                        .child(preview_list),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .justify_between()
                        .px_3()
                        .py_2()
                        .bg(theme.raise())
                        .border_t_1()
                        .border_color(theme.line())
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(10.0))
                                .text_color(theme.dim())
                                .child(SharedString::from(
                                    state
                                        .status_message
                                        .clone()
                                        .unwrap_or_else(|| {
                                            state.summary()
                                        }),
                                )),
                        )
                        .child(
                            div()
                                .flex_none()
                                .px_3()
                                .py_1()
                                .bg(theme.accent())
                                .cursor_pointer()
                                .text_size(px(11.0))
                                .text_color(theme.on_accent())
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    cb_apply(AnnotateAction::ApplyAnnotate, window, cx);
                                })
                                .child("Annotate"),
                        ),
                ),
        )
}

// ============================================================================
// 2. Interactive BOM Editor
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BomRow {
    pub refs: Vec<String>,
    pub value: String,
    pub footprint: String,
    pub mpn: String,
    pub datasheet: String,
    pub dnp: bool,
}

impl BomRow {
    pub fn qty(&self) -> usize {
        self.refs.len()
    }

    pub fn refs_joined(&self) -> String {
        self.refs.join(", ")
    }
}

#[derive(Debug, Clone, Default)]
pub struct BomEditorState {
    pub is_open: bool,
    pub query: String,
    pub rows: Vec<BomRow>,
    pub selected_idx: Option<usize>,
    pub last_export: Option<String>,
}

fn natural_ref_key(r: &str) -> (String, u32, String) {
    let (prefix, num) = split_ref_prefix(r);
    (prefix.to_string(), num.unwrap_or(u32::MAX), r.to_string())
}

/// Extract a grouped BOM across all sheets in a schematic hierarchy.
pub fn extract_bom_from_hierarchy(root_sch: &Path) -> Result<Vec<BomRow>, String> {
    let tree = HierarchyTree::from_root(root_sch)?;
    let mut groups: BTreeMap<(String, String, String, bool), (Vec<String>, String)> =
        BTreeMap::new();

    for file in tree.unique_files() {
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        let Ok(root) = sexpr::parse(&text) else {
            continue;
        };
        for sym in root.all("symbol") {
            let reference = sym_prop(sym, "Reference");
            if reference.is_empty() || reference.starts_with('#') {
                continue;
            }
            if sym.get("in_bom").is_some_and(|n| n.arg(0) == "no") {
                continue;
            }
            let value = sym_prop(sym, "Value");
            let footprint = sym_prop(sym, "Footprint");
            let mpn = {
                let a = sym_prop(sym, "MPN");
                if !a.is_empty() {
                    a
                } else {
                    sym_prop(sym, "Manufacturer Part Number")
                }
            };
            let datasheet = sym_prop(sym, "Datasheet");
            let dnp = sym.get("dnp").is_some_and(|n| n.arg(0) == "yes");

            let entry = groups
                .entry((value, footprint, mpn, dnp))
                .or_insert_with(|| (Vec::new(), datasheet));
            entry.0.push(reference);
        }
    }

    let mut rows: Vec<BomRow> = groups
        .into_iter()
        .map(|((value, footprint, mpn, dnp), (mut refs, datasheet))| {
            refs.sort_by_key(|r| natural_ref_key(r));
            refs.dedup();
            BomRow {
                refs,
                value,
                footprint,
                mpn,
                datasheet,
                dnp,
            }
        })
        .collect();

    rows.sort_by(|a, b| {
        let ka = a.refs.first().map(|s| natural_ref_key(s));
        let kb = b.refs.first().map(|s| natural_ref_key(s));
        ka.cmp(&kb)
    });
    Ok(rows)
}

impl BomEditorState {
    pub fn load_from_schematic(&mut self, root_sch: &Path) -> Result<(), String> {
        self.rows = extract_bom_from_hierarchy(root_sch)?;
        self.selected_idx = (!self.rows.is_empty()).then_some(0);
        Ok(())
    }

    pub fn filtered(&self) -> Vec<(usize, &BomRow)> {
        let needle = self.query.trim().to_ascii_lowercase();
        self.rows
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                needle.is_empty()
                    || r.refs_joined().to_ascii_lowercase().contains(&needle)
                    || r.value.to_ascii_lowercase().contains(&needle)
                    || r.footprint.to_ascii_lowercase().contains(&needle)
                    || r.mpn.to_ascii_lowercase().contains(&needle)
            })
            .collect()
    }

    pub fn toggle_dnp(&mut self, idx: usize) -> bool {
        if let Some(row) = self.rows.get_mut(idx) {
            row.dnp = !row.dnp;
            true
        } else {
            false
        }
    }

    pub fn total_parts(&self) -> usize {
        self.rows.iter().filter(|r| !r.dnp).map(|r| r.qty()).sum()
    }

    /// Export the BOM table as standard KiCad-compatible CSV.
    pub fn to_csv(&self) -> String {
        let esc = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
        let mut out = String::from("\"Refs\",\"Value\",\"Footprint\",\"MPN\",\"Qty\",\"DNP\"\n");
        for r in &self.rows {
            out.push_str(&format!(
                "{},{},{},{},{},{}\n",
                esc(&r.refs_joined()),
                esc(&r.value),
                esc(&r.footprint),
                esc(&r.mpn),
                r.qty(),
                if r.dnp { "DNP" } else { "" },
            ));
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BomEditorAction {
    Close,
    SelectRow(usize),
    ToggleDnp(usize),
    ExportCsv,
}

pub type BomEditorCallback = Rc<dyn Fn(BomEditorAction, &mut Window, &mut App)>;

pub fn render_bom_editor(
    state: &BomEditorState,
    theme: &Theme,
    on_action: &BomEditorCallback,
) -> impl IntoElement {
    let cb_close = on_action.clone();
    let cb_csv = on_action.clone();

    let mut table = div()
        .id("bom-editor-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col();

    for (idx, row) in state.filtered() {
        let selected = state.selected_idx == Some(idx);
        let cb_sel = on_action.clone();
        let cb_dnp = on_action.clone();
        table = table.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .px_2()
                .py(px(3.0))
                .cursor_pointer()
                .bg(if selected {
                    theme.active()
                } else {
                    theme.panel()
                })
                .border_b_1()
                .border_color(theme.bg())
                .hover(|s| s.bg(theme.hover()))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cb_sel(BomEditorAction::SelectRow(idx), window, cx);
                })
                .text_size(px(10.0))
                .child(
                    div()
                        .w(px(140.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_color(theme.text())
                        .child(SharedString::from(row.refs_joined())),
                )
                .child(
                    div()
                        .w(px(120.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_color(theme.text())
                        .child(SharedString::from(row.value.clone())),
                )
                .child(
                    div()
                        .w(px(210.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_color(theme.dim())
                        .child(SharedString::from(row.footprint.clone())),
                )
                .child(
                    div()
                        .flex_1()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_color(if row.mpn.is_empty() {
                            theme.faint()
                        } else {
                            theme.info()
                        })
                        .child(SharedString::from(if row.mpn.is_empty() {
                            "—".to_string()
                        } else {
                            row.mpn.clone()
                        })),
                )
                .child(
                    div()
                        .w(px(36.0))
                        .text_color(theme.accent())
                        .child(SharedString::from(row.qty().to_string())),
                )
                .child(
                    div()
                        .w(px(44.0))
                        .px_1()
                        .bg(if row.dnp { theme.warn() } else { theme.raise() })
                        .text_color(if row.dnp {
                            theme.on_accent()
                        } else {
                            theme.faint()
                        })
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            cb_dnp(BomEditorAction::ToggleDnp(idx), window, cx);
                        })
                        .child(if row.dnp { "DNP" } else { "POP" }),
                ),
        );
    }

    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .occlude()
        .bg(theme.overlay_backdrop())
        .child(
            div()
                .w(px(760.0))
                .h(px(480.0))
                .flex()
                .flex_col()
                .bg(theme.panel())
                .border_1()
                .border_color(theme.rule())
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .px_3()
                        .py_2()
                        .bg(theme.raise())
                        .border_b_1()
                        .border_color(theme.line())
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .text_size(px(12.0))
                                .text_color(theme.text())
                                .child(icon(Icon::Bom).size(px(15.0)).text_color(theme.accent()))
                                .child(SharedString::from(format!(
                                    "BOM Editor · {} lines · {} populated parts",
                                    state.rows.len(),
                                    state.total_parts()
                                ))),
                        )
                        .child(
                            div()
                                .cursor_pointer()
                                .text_size(px(11.0))
                                .text_color(theme.dim())
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    cb_close(BomEditorAction::Close, window, cx);
                                })
                                .child("Esc"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .px_2()
                        .py(px(4.0))
                        .bg(theme.bg())
                        .border_b_1()
                        .border_color(theme.line())
                        .text_size(px(10.0))
                        .text_color(theme.faint())
                        .child(div().w(px(140.0)).child("Refs"))
                        .child(div().w(px(120.0)).child("Value"))
                        .child(div().w(px(210.0)).child("Footprint"))
                        .child(div().flex_1().child("MPN"))
                        .child(div().w(px(36.0)).child("Qty"))
                        .child(div().w(px(44.0)).child("State")),
                )
                .child(table)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .px_3()
                        .py_2()
                        .bg(theme.raise())
                        .border_t_1()
                        .border_color(theme.line())
                        .child(
                            div()
                                .text_size(px(10.0))
                                .text_color(theme.dim())
                                .child(SharedString::from(
                                    state
                                        .last_export
                                        .clone()
                                        .unwrap_or_else(|| "Click POP/DNP to toggle population".into()),
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .px_3()
                                .py_1()
                                .bg(theme.accent())
                                .cursor_pointer()
                                .text_size(px(11.0))
                                .text_color(theme.on_accent())
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    cb_csv(BomEditorAction::ExportCsv, window, cx);
                                })
                                .child(icon(Icon::Export).size(px(13.0)).text_color(theme.on_accent()))
                                .child("Export CSV"),
                        ),
                ),
        )
}

// ============================================================================
// 3. Update PCB from Schematic (F8) & Back-Annotation Dialog
// ============================================================================

#[derive(Debug, Clone)]
pub struct UpdatePcbDialogState {
    pub is_open: bool,
    pub options: UpdateOptions,
    /// What the engine would do with these choices.
    pub lines: Vec<UpdateLine>,
    pub warnings: Vec<String>,
    /// Why there is no list, or why it was not carried out.
    pub status: Option<String>,
}

impl Default for UpdatePcbDialogState {
    fn default() -> Self {
        let options = UpdateOptions { replace: true, ..Default::default() };
        Self { is_open: false, options, lines: vec![], warnings: vec![], status: None }
    }
}

impl UpdatePcbDialogState {
    /// The outcome in one line, for beside the button.
    pub fn summary(&self) -> String {
        let count = |kind| self.lines.iter().filter(|l| l.kind == kind).count();
        let said: Vec<String> = [
            (UpdateKind::Add, "added"),
            (UpdateKind::Remove, "removed"),
            (UpdateKind::Replace, "exchanged"),
            (UpdateKind::Change, "changed"),
            (UpdateKind::Net, if count(UpdateKind::Net) == 1 { "net renamed" } else { "nets renamed" }),
        ]
        .into_iter()
        .map(|(kind, word)| (count(kind), word))
        .filter(|c| c.0 > 0)
        .map(|(n, word)| format!("{n} {word}"))
        .collect();
        if said.is_empty() { "Nothing to change.".into() } else { format!("{}. One step to undo.", said.join(", ")) }
    }
}

fn kind_label(kind: UpdateKind) -> &'static str {
    match kind {
        UpdateKind::Add => "ADD",
        UpdateKind::Remove => "DEL",
        UpdateKind::Replace => "SWAP",
        UpdateKind::Change => "UPD",
        UpdateKind::Net => "NET",
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdatePcbAction {
    Close,
    ToggleRelinkByRef,
    ToggleDeleteExtra,
    ToggleReplaceFootprints,
    RunUpdatePcb,
}

pub type UpdatePcbCallback = Rc<dyn Fn(UpdatePcbAction, &mut Window, &mut App)>;

pub fn render_update_pcb_dialog(
    state: &UpdatePcbDialogState,
    theme: &Theme,
    on_action: &UpdatePcbCallback,
) -> impl IntoElement {
    let cb_close = on_action.clone();
    let cb_update = on_action.clone();

    let toggle = |label: &'static str, checked: bool, action: UpdatePcbAction| {
        let cb = on_action.clone();
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .text_size(px(11.0))
            .text_color(theme.text())
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cb(action.clone(), window, cx);
            })
            .child(
                div()
                    .w(px(12.0))
                    .h(px(12.0))
                    .bg(if checked { theme.accent() } else { theme.bg() })
                    .border_1()
                    .border_color(theme.line()),
            )
            .child(label)
    };

    let mut list = div()
        .id("update-pcb-diff-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .bg(theme.bg())
        .border_1()
        .border_color(theme.line());

    for warning in &state.warnings {
        list = list.child(
            div()
                .px_2()
                .py(px(3.0))
                .border_b_1()
                .border_color(theme.panel())
                .text_size(px(10.0))
                .text_color(theme.warn())
                .child(SharedString::from(warning.clone())),
        );
    }
    if state.lines.is_empty() {
        let (color, words) = match &state.status {
            Some(why) => (theme.warn(), why.clone()),
            None if !state.warnings.is_empty() => (theme.dim(), "Nothing else differs.".into()),
            None => (theme.ok(), "The board already matches the schematic.".into()),
        };
        list = list.child(
            div().px_3().py_3().text_size(px(11.0)).text_color(color).child(SharedString::from(words)),
        );
    } else {
        if state.lines.len() > SHOWN {
            list = list.child(
                div()
                    .px_2()
                    .py(px(3.0))
                    .text_size(px(10.0))
                    .text_color(theme.faint())
                    .child(SharedString::from(format!("The first {SHOWN} of {} changes", state.lines.len()))),
            );
        }
        for row in state.lines.iter().take(SHOWN) {
            let color = match row.kind {
                UpdateKind::Add => theme.ok(),
                UpdateKind::Remove => theme.danger(),
                UpdateKind::Replace | UpdateKind::Change => theme.warn(),
                UpdateKind::Net => theme.accent(),
            };
            list = list.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px_2()
                    .py(px(3.0))
                    .border_b_1()
                    .border_color(theme.panel())
                    .text_size(px(10.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_1()
                            .min_w_0()
                            .gap_2()
                            .child(div().w(px(32.0)).text_color(color).flex_none().child(kind_label(row.kind)))
                            .child(
                                div()
                                    .w(px(if row.kind == UpdateKind::Net { 150.0 } else { 56.0 }))
                                    .flex_none()
                                    .text_color(theme.text())
                                    .child(SharedString::from(row.reference.clone())),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_color(theme.dim())
                                    .child(SharedString::from(row.detail.clone())),
                            ),
                    )
                    .child(
                        div()
                            .text_color(theme.faint())
                            .child(SharedString::from(row.footprint.clone())),
                    ),
            );
        }
    }

    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .occlude()
        .bg(theme.overlay_backdrop())
        .child(
            div()
                .w(px(620.0))
                .h(px(440.0))
                .flex()
                .flex_col()
                .bg(theme.panel())
                .border_1()
                .border_color(theme.rule())
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .px_3()
                        .py_2()
                        .bg(theme.raise())
                        .border_b_1()
                        .border_color(theme.line())
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .text_size(px(12.0))
                                .text_color(theme.text())
                                .child(icon(Icon::UpdatePcb).size(px(15.0)).text_color(theme.accent()))
                                .child("Update PCB from Schematic (F8)"),
                        )
                        .child(
                            div()
                                .cursor_pointer()
                                .text_size(px(11.0))
                                .text_color(theme.dim())
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    cb_close(UpdatePcbAction::Close, window, cx);
                                })
                                .child("Esc"),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .p_3()
                        .gap_2()
                        .child(toggle(
                            "Re-link footprints to schematic symbols based on reference designator",
                            state.options.relink,
                            UpdatePcbAction::ToggleRelinkByRef,
                        ))
                        .child(toggle(
                            "Delete footprints with no symbols",
                            state.options.delete_extra,
                            UpdatePcbAction::ToggleDeleteExtra,
                        ))
                        .child(toggle(
                            "Replace footprints with those specified in schematic",
                            state.options.replace,
                            UpdatePcbAction::ToggleReplaceFootprints,
                        ))
                        .child(list),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .px_3()
                        .py_2()
                        .bg(theme.raise())
                        .border_t_1()
                        .border_color(theme.line())
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(10.0))
                                .text_color(if state.status.is_some() { theme.warn() } else { theme.dim() })
                                .child(SharedString::from(state.status.clone().unwrap_or_else(|| state.summary()))),
                        )
                        .child(
                            div()
                                .flex_none()
                                .px_3()
                                .py_1()
                                .bg(if state.lines.is_empty() { theme.line() } else { theme.accent() })
                                .when(!state.lines.is_empty(), |d| d.cursor_pointer())
                                .text_size(px(11.0))
                                .text_color(if state.lines.is_empty() { theme.dim() } else { theme.on_accent() })
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    cb_update(UpdatePcbAction::RunUpdatePcb, window, cx);
                                })
                                .child("Update PCB"),
                        ),
                ),
        )
}

// ============================================================================
// 4. SPICE Simulation Runner & GPUI Waveform Viewer (ngspice)
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SpiceAnalysis {
    OperatingPoint,
    #[default]
    Transient,
    AcSweep,
    DcSweep,
}

impl SpiceAnalysis {
    pub fn label(self) -> &'static str {
        match self {
            Self::OperatingPoint => "OP (DC)",
            Self::Transient => "TRAN",
            Self::AcSweep => "AC (Bode)",
            Self::DcSweep => "DC Sweep",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SpiceWaveform {
    pub name: String,
    pub x_label: String,
    pub x: Vec<f64>,
    pub y: Vec<f64>,
    pub color: u32,
    pub visible: bool,
}

#[derive(Debug, Clone, Default)]
pub struct SpiceRunResult {
    pub waveforms: Vec<SpiceWaveform>,
    pub op_values: Vec<(String, f64)>,
    pub raw_log: String,
}

#[derive(Debug, Clone)]
pub struct SpiceSimState {
    pub is_open: bool,
    pub analysis: SpiceAnalysis,
    pub deck: String,
    pub result: Option<SpiceRunResult>,
    pub error: Option<String>,
    pub ngspice_available: bool,
}

impl Default for SpiceSimState {
    fn default() -> Self {
        Self {
            is_open: false,
            analysis: SpiceAnalysis::Transient,
            deck: default_rc_demo_deck(),
            result: None,
            error: None,
            ngspice_available: Command::new("ngspice")
                .arg("--version")
                .output()
                .is_ok(),
        }
    }
}

pub fn default_rc_demo_deck() -> String {
    r#"* KiCad Blood SPICE Deck
V1 in 0 PULSE(0 3.3 0 1u 1u 500u 1m)
R1 in out 1k
C1 out 0 100n
.tran 10u 1m
.print tran v(in) v(out)
.end
"#
    .to_string()
}

const TRACE_PALETTE: &[u32] = &[0x76e0c3, 0x60a5fa, 0xfbbf24, 0xf87171, 0xc084fc, 0x4ade80];

/// Rewrite a SPICE deck's analysis and `.print` directives for the selected `SpiceAnalysis` mode.
pub fn apply_analysis_to_deck(deck: &str, analysis: SpiceAnalysis) -> String {
    let mut lines: Vec<&str> = deck
        .lines()
        .filter(|line| {
            let l = line.trim().to_ascii_lowercase();
            !(l.starts_with(".op")
                || l.starts_with(".tran")
                || l.starts_with(".ac")
                || l.starts_with(".dc")
                || l.starts_with(".print")
                || l.starts_with(".end"))
        })
        .collect();

    let directives: &[&str] = match analysis {
        SpiceAnalysis::OperatingPoint => &[".op", ".print op v(in) v(out)"],
        SpiceAnalysis::Transient => &[".tran 10u 1m", ".print tran v(in) v(out)"],
        SpiceAnalysis::AcSweep => &[".ac dec 20 10 1Meg", ".print ac v(out)"],
        SpiceAnalysis::DcSweep => &[".dc V1 0 3.3 0.1", ".print dc v(in) v(out)"],
    };
    lines.extend_from_slice(directives);
    lines.push(".end");
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

impl SpiceSimState {
    pub fn set_analysis(&mut self, analysis: SpiceAnalysis) {
        self.analysis = analysis;
        self.deck = apply_analysis_to_deck(&self.deck, analysis);
    }
}

/// Format an engineering value compactly for waveform axis readouts.
fn fmt_eng(v: f64) -> String {
    let a = v.abs();
    if a == 0.0 {
        "0".into()
    } else if a >= 1e6 {
        format!("{:.2}M", v / 1e6)
    } else if a >= 1e3 {
        format!("{:.2}k", v / 1e3)
    } else if a >= 1.0 {
        format!("{:.3}", v)
    } else if a >= 1e-3 {
        format!("{:.2}m", v * 1e3)
    } else if a >= 1e-6 {
        format!("{:.2}u", v * 1e6)
    } else {
        format!("{:.2e}", v)
    }
}

fn waveform_range_summary(waveforms: &[SpiceWaveform]) -> Option<String> {
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    let mut x_label = "x";
    for wf in waveforms.iter().filter(|w| w.visible) {
        if !wf.x_label.is_empty() {
            x_label = &wf.x_label;
        }
        for &xv in &wf.x {
            min_x = min_x.min(xv);
            max_x = max_x.max(xv);
        }
        for &yv in &wf.y {
            min_y = min_y.min(yv);
            max_y = max_y.max(yv);
        }
    }
    if !min_x.is_finite() || !min_y.is_finite() {
        return None;
    }
    Some(format!(
        "{x_label}: [{} .. {}]   Y: [{} .. {}]",
        fmt_eng(min_x),
        fmt_eng(max_x),
        fmt_eng(min_y),
        fmt_eng(max_y),
    ))
}

/// Parse tabular `ngspice -b` stdout from `.print` and `.op` directives into structured waveforms.
pub fn parse_ngspice_output(stdout: &str) -> SpiceRunResult {
    let mut waveforms: Vec<SpiceWaveform> = Vec::new();
    let mut op_values: Vec<(String, f64)> = Vec::new();
    let mut headers: Vec<String> = Vec::new();
    let mut in_table = false;
    let mut op_table_cols: Vec<String> = Vec::new();

    for raw_line in stdout.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with("---") || line.starts_with('\u{c}') {
            continue;
        }
        if line.starts_with("Index") {
            let cols: Vec<String> = line.split_whitespace().map(|s| s.to_string()).collect();
            if cols.len() >= 2
                && (cols[1].starts_with("v(")
                    || cols[1].starts_with("V(")
                    || cols[1].starts_with("i(")
                    || cols[1].starts_with("I("))
            {
                // Operating point table: `Index v(in) v(out)` (no X-axis column)
                op_table_cols = cols[1..].to_vec();
                in_table = false;
                continue;
            }
            op_table_cols.clear();
            if cols.len() >= 3 {
                let x_label = cols[1].clone();
                headers = cols[2..].to_vec();
                if waveforms.is_empty() {
                    for (idx, h) in headers.iter().enumerate() {
                        waveforms.push(SpiceWaveform {
                            name: h.clone(),
                            x_label: x_label.clone(),
                            x: Vec::new(),
                            y: Vec::new(),
                            color: TRACE_PALETTE[idx % TRACE_PALETTE.len()],
                            visible: true,
                        });
                    }
                }
                in_table = true;
            }
            continue;
        }

        if !op_table_cols.is_empty() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 1 + op_table_cols.len() && parts[0].parse::<usize>().is_ok() {
                for (idx, name) in op_table_cols.iter().enumerate() {
                    if let Ok(v) = parts[1 + idx].parse::<f64>() {
                        op_values.push((name.clone(), v));
                    }
                }
                op_table_cols.clear();
                continue;
            }
        }

        if in_table {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 2 + headers.len()
                && parts[0].parse::<usize>().is_ok()
            {
                if let Ok(xv) = parts[1].parse::<f64>() {
                    for (col_idx, wf) in waveforms.iter_mut().enumerate() {
                        // Handle complex AC values "re,im" by taking magnitude
                        let raw_y = parts[2 + col_idx].trim_end_matches(',');
                        let yv = if let Some((re, im)) = raw_y.split_once(',') {
                            match (re.parse::<f64>(), im.parse::<f64>()) {
                                (Ok(r), Ok(i)) => (r * r + i * i).sqrt(),
                                _ => continue,
                            }
                        } else if let Ok(v) = raw_y.parse::<f64>() {
                            v
                        } else {
                            continue;
                        };
                        wf.x.push(xv);
                        wf.y.push(yv);
                    }
                    continue;
                }
            }
        }

        // Operating point key = value lines (e.g. "v(out) = 1.650000e+00")
        if let Some((lhs, rhs)) = line.split_once('=') {
            if let Ok(val) = rhs.trim().parse::<f64>() {
                op_values.push((lhs.trim().to_string(), val));
            }
        }
    }

    SpiceRunResult {
        waveforms,
        op_values,
        raw_log: stdout.to_string(),
    }
}

/// Execute `ngspice -b` on a SPICE netlist deck and parse the resulting waveforms.
pub fn run_ngspice(deck: &str) -> Result<SpiceRunResult, String> {
    let dir = std::env::var_os("BP_TMP")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let _ = std::fs::create_dir_all(&dir);
    let deck_path = dir.join(format!("kicad_blood_sim_{}.cir", std::process::id()));
    std::fs::write(&deck_path, deck)
        .map_err(|e| format!("Cannot write SPICE deck {}: {e}", deck_path.display()))?;

    let out = Command::new("ngspice")
        .arg("-b")
        .arg(&deck_path)
        .output()
        .map_err(|e| format!("Failed to launch ngspice: {e}"))?;
    let _ = std::fs::remove_file(&deck_path);

    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    if !out.status.success() {
        return Err(format!("ngspice exited with {}: {}", out.status, stderr));
    }
    Ok(parse_ngspice_output(&stdout))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpiceSimAction {
    Close,
    SetAnalysis(SpiceAnalysis),
    RunSimulation,
    ToggleTrace(usize),
}

pub type SpiceSimCallback = Rc<dyn Fn(SpiceSimAction, &mut Window, &mut App)>;

fn render_waveform_plot(waveforms: Vec<SpiceWaveform>, theme: &Theme) -> impl IntoElement {
    let bg = theme.canvas_bg();
    let grid = theme.line();

    canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, _, window: &mut Window, _cx| {
            window.with_content_mask(Some(ContentMask { bounds }), |w| {
                w.paint_quad(gpui::fill(bounds, bg));

                let bx = f32::from(bounds.origin.x) as f64;
                let by = f32::from(bounds.origin.y) as f64;
                let bw = f32::from(bounds.size.width) as f64;
                let bh = f32::from(bounds.size.height) as f64;
                let pad_l = 16.0;
                let pad_r = 12.0;
                let pad_t = 12.0;
                let pad_b = 16.0;
                let pw = (bw - pad_l - pad_r).max(1.0);
                let ph = (bh - pad_t - pad_b).max(1.0);

                // 4x4 gridlines
                let mut gpath = PathBuilder::stroke(px(1.0));
                for step in 0..=4 {
                    let frac = step as f64 / 4.0;
                    let gx = bx + pad_l + frac * pw;
                    let gy = by + pad_t + frac * ph;
                    gpath.move_to(point(px(gx as f32), px((by + pad_t) as f32)));
                    gpath.line_to(point(px(gx as f32), px((by + pad_t + ph) as f32)));
                    gpath.move_to(point(px((bx + pad_l) as f32), px(gy as f32)));
                    gpath.line_to(point(px((bx + pad_l + pw) as f32), px(gy as f32)));
                }
                if let Ok(path) = gpath.build() {
                    w.paint_path(path, grid);
                }

                let mut min_x = f64::INFINITY;
                let mut max_x = f64::NEG_INFINITY;
                let mut min_y = f64::INFINITY;
                let mut max_y = f64::NEG_INFINITY;
                for wf in waveforms.iter().filter(|w| w.visible) {
                    for &xv in &wf.x {
                        min_x = min_x.min(xv);
                        max_x = max_x.max(xv);
                    }
                    for &yv in &wf.y {
                        min_y = min_y.min(yv);
                        max_y = max_y.max(yv);
                    }
                }
                if !min_x.is_finite() || !min_y.is_finite() {
                    return;
                }
                let span_x = (max_x - min_x).max(1e-12);
                let span_y = (max_y - min_y).max(1e-9);

                for wf in waveforms.iter().filter(|w| w.visible && w.x.len() >= 2) {
                    let mut trace = PathBuilder::stroke(px(1.8));
                    for (idx, (&xv, &yv)) in wf.x.iter().zip(wf.y.iter()).enumerate() {
                        let sx = bx + pad_l + ((xv - min_x) / span_x) * pw;
                        let sy = by + pad_t + (1.0 - (yv - min_y) / span_y) * ph;
                        let pt = point(px(sx as f32), px(sy as f32));
                        if idx == 0 {
                            trace.move_to(pt);
                        } else {
                            trace.line_to(pt);
                        }
                    }
                    if let Ok(path) = trace.build() {
                        w.paint_path(path, rgb(wf.color));
                    }
                }
            });
        },
    )
    .w_full()
    .h(px(240.0))
}

pub fn render_spice_sim_dialog(
    state: &SpiceSimState,
    theme: &Theme,
    on_action: &SpiceSimCallback,
) -> impl IntoElement {
    let cb_close = on_action.clone();
    let cb_run = on_action.clone();

    let mut analysis_bar = div().flex().flex_row().gap_1();
    for mode in [
        SpiceAnalysis::OperatingPoint,
        SpiceAnalysis::Transient,
        SpiceAnalysis::AcSweep,
        SpiceAnalysis::DcSweep,
    ] {
        let active = state.analysis == mode;
        let cb = on_action.clone();
        analysis_bar = analysis_bar.child(
            div()
                .px_2()
                .py(px(2.0))
                .cursor_pointer()
                .bg(if active { theme.active() } else { theme.panel() })
                .border_1()
                .border_color(if active { theme.accent() } else { theme.line() })
                .text_size(px(10.0))
                .text_color(if active { theme.text() } else { theme.dim() })
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cb(SpiceSimAction::SetAnalysis(mode), window, cx);
                })
                .child(mode.label()),
        );
    }

    let waveforms = state
        .result
        .as_ref()
        .map(|r| r.waveforms.clone())
        .unwrap_or_default();

    let mut legend = div().flex().flex_row().flex_wrap().gap_2();
    for (idx, wf) in waveforms.iter().enumerate() {
        let cb = on_action.clone();
        legend = legend.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_1()
                .px_2()
                .py(px(2.0))
                .cursor_pointer()
                .bg(if wf.visible { theme.raise() } else { theme.bg() })
                .border_1()
                .border_color(rgb(wf.color))
                .text_size(px(10.0))
                .text_color(if wf.visible { theme.text() } else { theme.faint() })
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cb(SpiceSimAction::ToggleTrace(idx), window, cx);
                })
                .child(div().w(px(8.0)).h(px(8.0)).bg(rgb(wf.color)))
                .child(SharedString::from(format!(
                    "{} ({} pts)",
                    wf.name,
                    wf.y.len()
                ))),
        );
    }

    let axis_summary = waveform_range_summary(&waveforms);
    let op_values = state
        .result
        .as_ref()
        .map(|r| r.op_values.clone())
        .unwrap_or_default();

    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .occlude()
        .bg(theme.overlay_backdrop())
        .child(
            div()
                .w(px(720.0))
                .h(px(480.0))
                .flex()
                .flex_col()
                .bg(theme.panel())
                .border_1()
                .border_color(theme.rule())
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .px_3()
                        .py_2()
                        .bg(theme.raise())
                        .border_b_1()
                        .border_color(theme.line())
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_3()
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .text_size(px(12.0))
                                        .text_color(theme.text())
                                        .child(
                                            icon(Icon::Simulate)
                                                .size(px(15.0))
                                                .text_color(theme.accent()),
                                        )
                                        .child("SPICE Simulator (ngspice)"),
                                )
                                .child(analysis_bar),
                        )
                        .child(
                            div()
                                .cursor_pointer()
                                .text_size(px(11.0))
                                .text_color(theme.dim())
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    cb_close(SpiceSimAction::Close, window, cx);
                                })
                                .child("Esc"),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .p_3()
                        .gap_2()
                        .child(
                            div()
                                .border_1()
                                .border_color(theme.line())
                                .child(render_waveform_plot(waveforms, theme)),
                        )
                        .when_some(axis_summary, |el, summary| {
                            el.child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(theme.dim())
                                    .child(SharedString::from(summary)),
                            )
                        })
                        .child(legend)
                        .when(!op_values.is_empty(), |el| {
                            let mut strip = div()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .gap_2()
                                .px_2()
                                .py_1()
                                .bg(theme.bg())
                                .border_1()
                                .border_color(theme.line());
                            for (k, v) in op_values.iter().take(8) {
                                strip = strip.child(
                                    div()
                                        .text_size(px(10.0))
                                        .text_color(theme.info())
                                        .child(SharedString::from(format!("{k} = {}", fmt_eng(*v)))),
                                );
                            }
                            el.child(strip)
                        })
                        .when_some(state.error.clone(), |el, err| {
                            el.child(
                                div()
                                    .px_2()
                                    .py_1()
                                    .bg(theme.bg())
                                    .border_1()
                                    .border_color(theme.danger())
                                    .text_size(px(10.0))
                                    .text_color(theme.danger())
                                    .child(SharedString::from(err)),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .px_3()
                        .py_2()
                        .bg(theme.raise())
                        .border_t_1()
                        .border_color(theme.line())
                        .child(
                            div()
                                .text_size(px(10.0))
                                .text_color(if state.ngspice_available {
                                    theme.ok()
                                } else {
                                    theme.warn()
                                })
                                .child(if state.ngspice_available {
                                    "ngspice ready"
                                } else {
                                    "ngspice not found on PATH"
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .px_3()
                                .py_1()
                                .bg(theme.accent())
                                .cursor_pointer()
                                .text_size(px(11.0))
                                .text_color(theme.on_accent())
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    cb_run(SpiceSimAction::RunSimulation, window, cx);
                                })
                                .child(icon(Icon::Play).size(px(13.0)).text_color(theme.on_accent()))
                                .child("Run Simulation"),
                        ),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annotate_bom_and_sync_preview_work_on_temp_project() {
        let dir = std::env::temp_dir().join(format!(
            "kicad_blood_sch_dlg_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let sch = dir.join("demo.kicad_sch");
        std::fs::write(
            &sch,
            r##"(kicad_sch (version 20261130) (uuid "root-u")
  (symbol (lib_id "Device:R") (at 10 20 0) (in_bom yes) (uuid "u1")
    (property "Reference" "R?" (at 10 20 0))
    (property "Value" "10k" (at 10 22 0))
    (property "Footprint" "Resistor_SMD:R_0603" (at 10 24 0))
    (property "MPN" "RC0603FR-0710KL" (at 10 26 0))
  )
  (symbol (lib_id "Device:R") (at 30 20 0) (in_bom yes) (uuid "u2")
    (property "Reference" "R1" (at 30 20 0))
    (property "Value" "10k" (at 30 22 0))
    (property "Footprint" "Resistor_SMD:R_0603" (at 30 24 0))
    (property "MPN" "RC0603FR-0710KL" (at 30 26 0))
  )
  (symbol (lib_id "power:GND") (at 30 30 0) (in_bom yes) (uuid "u3")
    (property "Reference" "#PWR01" (at 30 30 0))
    (property "Value" "GND" (at 30 32 0))
  )
)"##,
        )
        .unwrap();

        let mut bom = BomEditorState::default();
        bom.load_from_schematic(&sch).unwrap();
        assert_eq!(bom.rows.len(), 1);
        assert_eq!(bom.rows[0].qty(), 2);
        assert_eq!(bom.rows[0].mpn, "RC0603FR-0710KL");
        let csv = bom.to_csv();
        assert!(csv.contains("RC0603FR-0710KL"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn annotation_choices_reach_the_engine() {
        let mut d = AnnotateDialogState::default();
        let page = || Some("/root/child".to_string());
        assert_eq!(d.numbering(page()), Numbering { start: 1, ..Default::default() });
        d.scope = AnnotateScope::CurrentSheetOnly;
        d.order = AnnotateOrder::TopToBottom;
        d.numbering = AnnotateNumbering::SheetBased100;
        assert_eq!(d.numbering(page()), Numbering { sheet: page(), by_y: true, reset: true, by_page: true, start: 1 });
        d.elsewhere = vec!["power.kicad_sch".into()];
        assert!(d.summary().contains("Undo does not cover: power.kicad_sch"));
    }

    #[test]
    fn ngspice_runner_executes_tran_ac_dc_and_op_when_installed() {
        if Command::new("ngspice").arg("--version").output().is_err() {
            return;
        }
        // Transient
        let tran = run_ngspice(&default_rc_demo_deck()).unwrap();
        assert_eq!(tran.waveforms.len(), 2);
        assert!(tran.waveforms[0].x.len() > 10);
        assert!(tran.waveforms[1].y.iter().any(|&v| v > 1.0));
        assert!(waveform_range_summary(&tran.waveforms).is_some());

        // AC sweep & DC sweep via apply_analysis_to_deck
        let ac_base = "* AC RC\nV1 in 0 AC 1\nR1 in out 1k\nC1 out 0 100n\n.end\n";
        let ac = run_ngspice(&apply_analysis_to_deck(ac_base, SpiceAnalysis::AcSweep)).unwrap();
        assert_eq!(ac.waveforms.len(), 1);
        assert!(ac.waveforms[0].x.len() > 20);

        let dc_base = "DC divider\nV1 in 0 3.3\nR1 in out 1k\nR2 out 0 1k\n.end\n";
        let dc = run_ngspice(&apply_analysis_to_deck(dc_base, SpiceAnalysis::DcSweep)).unwrap();
        assert_eq!(dc.waveforms.len(), 2);
        assert!(dc.waveforms[1].y.iter().any(|&v| (v - 1.65).abs() < 0.05));

        let op = run_ngspice(&apply_analysis_to_deck(dc_base, SpiceAnalysis::OperatingPoint)).unwrap();
        assert!(op.op_values.iter().any(|(k, v)| k.contains("out") && (*v - 1.65).abs() < 0.05));
    }
}
