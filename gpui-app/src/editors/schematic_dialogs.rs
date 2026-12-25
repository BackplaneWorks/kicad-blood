//! Schematic Editor dialogs & tools:
//! - Annotate Schematic dialog (scope, sort order, numbering strategy, live preview)
//! - Interactive BOM Editor (hierarchical extraction, natural ref sorting, DNP toggle, CSV export)
//! - Update PCB from Schematic (`F8`) & Back-Annotation dialog (live schematic↔PCB diff preview)
//! - SPICE Simulation Runner & GPUI Waveform Viewer (`ngspice -b` integration)

use std::cell::RefCell;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;

use gpui::{
    App, Bounds, ContentMask, MouseButton, PathBuilder, Pixels, ScrollDelta, ScrollWheelEvent,
    SharedString, Window, canvas, div, point, prelude::*, px, rgb, rgba,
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
    /// Phase in degrees (`-180..=180`) for complex AC waveforms; empty for real TRAN/DC waveforms.
    pub phase_deg: Vec<f64>,
    pub color: u32,
    pub visible: bool,
}

impl SpiceWaveform {
    pub fn is_complex(&self) -> bool {
        !self.phase_deg.is_empty() && self.phase_deg.len() == self.y.len()
    }

    pub fn mag_db(mag: f64) -> f64 {
        20.0 * mag.max(1e-12).log10()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TunableComponent {
    pub refdes: String,
    pub nominal: f64,
    pub unit: &'static str,
}

/// The place on the whole X range of a place on the part that is zoomed to.
fn from_view(frac: f64, x0: f64, x1: f64) -> f64 {
    (x0 + frac * (x1 - x0)).clamp(0.0, 1.0)
}
/// The other way around. `None` if it is outside of that part.
fn to_view(frac: f64, x0: f64, x1: f64) -> Option<f64> {
    let at = (frac - x0) / (x1 - x0).max(1e-12);
    (-1e-9..=1.0 + 1e-9).contains(&at).then(|| at.clamp(0.0, 1.0))
}

#[derive(Debug, Clone)]
struct SpicePlotUi {
    cursors_enabled: bool,
    /// Where the cursors are on the whole X range, not on the part that is zoomed to, so that they stay at
    /// their time or frequency.
    c1_frac: f64,
    c2_frac: f64,
    active_cursor: u8,
    show_phase: bool,
    show_tuner: bool,
    show_probes: bool,
    tuner_overrides: Vec<(String, f64)>,
    custom_probes: Vec<String>,
    plot_x_range: Option<(f64, f64)>,
    /// Normalized display-X zoom window `[0.0, 1.0]` (linear for TRAN/DC, log10 for AC Bode).
    view_x0: f64,
    view_x1: f64,
    /// Last CSV export status `(is_ok, message)`.
    export_notice: Option<(bool, String)>,
}

impl Default for SpicePlotUi {
    fn default() -> Self {
        Self {
            cursors_enabled: false,
            c1_frac: 0.25,
            c2_frac: 0.75,
            active_cursor: 0,
            show_phase: true,
            show_tuner: false,
            show_probes: false,
            tuner_overrides: Vec::new(),
            custom_probes: Vec::new(),
            plot_x_range: None,
            view_x0: 0.0,
            view_x1: 1.0,
            export_notice: None,
        }
    }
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
    /// True once the user explicitly clicked an analysis mode button for the current schematic.
    pub analysis_overridden: bool,
    /// Root schematic file that `deck` was exported from (`None` until loaded).
    pub source_schematic: Option<PathBuf>,
    pub deck: String,
    pub running: bool,
    pub result: Option<SpiceRunResult>,
    pub error: Option<String>,
    probe: SpiceProbe,
    ui: Rc<RefCell<SpicePlotUi>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum SpiceProbe {
    Idle,
    Checking,
    Ready,
    Unavailable,
}

fn no_console(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

/// Locate the `ngspice` executable matching `pkg/eeschema/src/sim_run.blood:78-107`:
/// 1. `KICAD_NGSPICE` env var (exact path; fails cleanly if set to a missing file)
/// 2. App-relative bundled locations (`<exe_dir>`, `ngspice`, `ngspice/bin`,
///    `../Resources/ngspice/bin`, `../lib/ngspice/bin`, `../libexec`)
/// 3. `PATH` and standard platform install directories (`ngspice_con.exe` before `ngspice.exe`
///    on Windows).
pub fn find_ngspice() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().ok();
    let path_dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).filter(|d| !d.as_os_str().is_empty()).collect())
        .unwrap_or_default();
    let env_override = std::env::var_os("KICAD_NGSPICE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let win_roots: Vec<PathBuf> = if cfg!(windows) {
        ["ProgramFiles", "ProgramFiles(x86)", "SystemDrive"]
            .into_iter()
            .filter_map(std::env::var_os)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .collect()
    } else {
        Vec::new()
    };
    find_ngspice_with(
        env_override.as_deref(),
        exe.as_deref(),
        &path_dirs,
        &win_roots,
        cfg!(windows),
    )
}

fn find_ngspice_with(
    env_override: Option<&Path>,
    current_exe: Option<&Path>,
    path_dirs: &[PathBuf],
    win_roots: &[PathBuf],
    is_windows: bool,
) -> Result<PathBuf, String> {
    if let Some(p) = env_override {
        if p.is_file() {
            return Ok(std::fs::canonicalize(p)
                .or_else(|_| std::path::absolute(p))
                .unwrap_or_else(|_| p.to_path_buf()));
        }
        return Err(format!(
            "KICAD_NGSPICE points to a missing file: {}. Install ngspice or update KICAD_NGSPICE.",
            p.display()
        ));
    }

    let mut folders: Vec<PathBuf> = Vec::new();
    if let Some(here) = current_exe.and_then(Path::parent) {
        for rel in [
            "",
            "ngspice",
            "ngspice/bin",
            "../Resources/ngspice/bin",
            "../lib/ngspice/bin",
            "../libexec",
        ] {
            folders.push(if rel.is_empty() {
                here.to_path_buf()
            } else {
                here.join(rel)
            });
        }
    }
    folders.extend(path_dirs.iter().cloned());
    if is_windows {
        for root in win_roots {
            for sub in [
                "Spice64/bin",
                "Spice64_dll/bin",
                "ngspice/bin",
                "msys64/ucrt64/bin",
                "msys64/mingw64/bin",
            ] {
                folders.push(root.join(sub));
            }
        }
    } else {
        for std_dir in [
            "/opt/homebrew/bin",
            "/usr/local/bin",
            "/opt/local/bin",
            "/usr/bin",
            "/snap/bin",
        ] {
            folders.push(PathBuf::from(std_dir));
        }
    }

    let names: &[&str] = if is_windows {
        &["ngspice_con.exe", "ngspice.exe"]
    } else {
        &["ngspice"]
    };
    for name in names {
        for folder in &folders {
            let cand = folder.join(name);
            if cand.is_file() {
                return Ok(std::fs::canonicalize(&cand).unwrap_or(cand));
            }
        }
    }
    Err("ngspice not found. Install ngspice or set KICAD_NGSPICE to the ngspice executable path.".into())
}

fn ngspice_command() -> Result<Command, String> {
    let bin = find_ngspice()?;
    let mut cmd = Command::new(bin);
    no_console(&mut cmd);
    Ok(cmd)
}

fn spice_temp_base() -> PathBuf {
    let dir = std::env::var_os("BP_TMP")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let _ = std::fs::create_dir_all(&dir);
    dir
}

impl Default for SpiceSimState {
    fn default() -> Self {
        Self {
            is_open: false,
            analysis: SpiceAnalysis::Transient,
            analysis_overridden: false,
            source_schematic: None,
            deck: String::new(),
            running: false,
            result: None,
            error: None,
            probe: SpiceProbe::Idle,
            ui: Rc::new(RefCell::new(SpicePlotUi::default())),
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

fn first_spice_token(line: &str) -> Option<String> {
    line.split_whitespace().next().map(|t| t.to_ascii_lowercase())
}

fn is_analysis_or_end_token(tok: &str) -> bool {
    matches!(tok, ".op" | ".tran" | ".ac" | ".dc" | ".print" | ".end")
}

/// Detect the primary analysis mode already declared at top level in a SPICE deck.
pub fn detect_deck_analysis(deck: &str) -> Option<SpiceAnalysis> {
    let mut subckt_depth = 0usize;
    let mut control_depth = 0usize;
    for line in deck.lines() {
        let Some(tok) = first_spice_token(line) else {
            continue;
        };
        if tok == ".subckt" {
            subckt_depth += 1;
            continue;
        }
        if tok == ".ends" {
            subckt_depth = subckt_depth.saturating_sub(1);
            continue;
        }
        if tok == ".control" {
            control_depth += 1;
            continue;
        }
        if tok == ".endc" {
            control_depth = control_depth.saturating_sub(1);
            continue;
        }
        if subckt_depth > 0 || control_depth > 0 {
            continue;
        }
        match tok.as_str() {
            ".op" => return Some(SpiceAnalysis::OperatingPoint),
            ".tran" => return Some(SpiceAnalysis::Transient),
            ".ac" => return Some(SpiceAnalysis::AcSweep),
            ".dc" => return Some(SpiceAnalysis::DcSweep),
            _ => {}
        }
    }
    None
}

/// Extract top-level non-ground node names and voltage source names from a SPICE deck,
/// skipping `.subckt ... .ends` and `.control ... .endc` blocks.
pub fn extract_spice_signals_and_sources(deck: &str) -> (Vec<String>, Vec<String>) {
    let mut nodes: Vec<String> = Vec::new();
    let mut seen_nodes: Vec<String> = Vec::new();
    let mut v_sources: Vec<String> = Vec::new();
    let mut seen_sources: Vec<String> = Vec::new();
    let mut subckt_depth = 0usize;
    let mut control_depth = 0usize;

    let push_node = |raw: &str, nodes: &mut Vec<String>, seen: &mut Vec<String>| {
        let lower = raw.to_ascii_lowercase();
        if lower.is_empty() || lower == "0" || lower == "gnd" || raw.contains('=') {
            return;
        }
        if !seen.iter().any(|s| s == &lower) {
            seen.push(lower);
            nodes.push(raw.to_string());
        }
    };

    for raw_line in deck.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('*') || line.starts_with(';') || line.starts_with('+') {
            continue;
        }
        if line.starts_with('.') {
            if let Some(tok) = first_spice_token(line) {
                match tok.as_str() {
                    ".subckt" => subckt_depth += 1,
                    ".ends" => subckt_depth = subckt_depth.saturating_sub(1),
                    ".control" => control_depth += 1,
                    ".endc" => control_depth = control_depth.saturating_sub(1),
                    _ => {}
                }
            }
            continue;
        }
        if subckt_depth > 0 || control_depth > 0 {
            continue;
        }
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.len() < 3 {
            continue;
        }
        let refdes = tokens[0];
        let kind = refdes.chars().next().unwrap_or_default().to_ascii_lowercase();
        if kind == 'v' {
            let lower = refdes.to_ascii_lowercase();
            if !seen_sources.iter().any(|s| s == &lower) {
                seen_sources.push(lower);
                v_sources.push(refdes.to_string());
            }
        }
        match kind {
            'k' => {
                // Mutual inductance: K1 L1 L2 coupling (inductor names, not electrical nodes)
            }
            'x' => {
                // Subcircuit call: Xref n1 n2 ... model [params: k=v ...] [k=v ...]
                let end = tokens
                    .iter()
                    .position(|t| t.contains('=') || t.eq_ignore_ascii_case("params:"))
                    .unwrap_or(tokens.len())
                    .saturating_sub(1);
                for &n in tokens.get(1..end).unwrap_or(&[]) {
                    push_node(n, &mut nodes, &mut seen_nodes);
                }
            }
            'q' | 'j' => {
                for &n in tokens.get(1..4.min(tokens.len())).unwrap_or(&[]) {
                    push_node(n, &mut nodes, &mut seen_nodes);
                }
            }
            // Four-terminal devices: M (MOSFET), E (VCVS), G (VCCS), S (V-switch).
            // Note: F (CCCS), H (CCVS), and W (I-switch) have only 2 node terminals followed
            // by a control voltage-source name and gain/model.
            'm' | 'e' | 'g' | 's' => {
                for &n in tokens.get(1..5.min(tokens.len())).unwrap_or(&[]) {
                    push_node(n, &mut nodes, &mut seen_nodes);
                }
            }
            _ => {
                for &n in tokens.get(1..3.min(tokens.len())).unwrap_or(&[]) {
                    push_node(n, &mut nodes, &mut seen_nodes);
                }
            }
        }
    }
    (nodes, v_sources)
}

fn voltage_source_positive_nodes(deck: &str) -> Vec<String> {
    let mut driven = Vec::new();
    let mut subckt_depth = 0usize;
    let mut control_depth = 0usize;
    for raw_line in deck.lines() {
        let line = raw_line.trim();
        if line.starts_with('.') {
            if let Some(tok) = first_spice_token(line) {
                match tok.as_str() {
                    ".subckt" => subckt_depth += 1,
                    ".ends" => subckt_depth = subckt_depth.saturating_sub(1),
                    ".control" => control_depth += 1,
                    ".endc" => control_depth = control_depth.saturating_sub(1),
                    _ => {}
                }
            }
            continue;
        }
        if subckt_depth > 0 || control_depth > 0 {
            continue;
        }
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.len() >= 3 && tokens[0].starts_with(['v', 'V']) {
            driven.push(tokens[1].to_ascii_lowercase());
        }
    }
    driven
}

/// Rewrite a SPICE deck's top-level analysis and `.print` directives for the selected
/// `SpiceAnalysis` mode, preserving `.options`, `.subckt`/`.ends`, `.control`/`.endc`,
/// `.model`, and `.include` lines and using real node and voltage-source names from the deck.
pub fn apply_analysis_to_deck(deck: &str, analysis: SpiceAnalysis) -> String {
    if deck.trim().is_empty() {
        return String::new();
    }

    let (nodes, v_sources) = extract_spice_signals_and_sources(deck);
    let mut lines: Vec<String> = Vec::new();
    let mut subckt_depth = 0usize;
    let mut control_depth = 0usize;

    for raw_line in deck.lines() {
        if let Some(tok) = first_spice_token(raw_line) {
            if tok == ".subckt" {
                subckt_depth += 1;
                lines.push(raw_line.to_string());
                continue;
            }
            if tok == ".ends" {
                subckt_depth = subckt_depth.saturating_sub(1);
                lines.push(raw_line.to_string());
                continue;
            }
            if tok == ".control" {
                control_depth += 1;
                lines.push(raw_line.to_string());
                continue;
            }
            if tok == ".endc" {
                control_depth = control_depth.saturating_sub(1);
                lines.push(raw_line.to_string());
                continue;
            }
            if subckt_depth == 0 && control_depth == 0 && is_analysis_or_end_token(&tok) {
                continue;
            }
        }
        lines.push(raw_line.to_string());
    }

    let print_nodes: Vec<&str> = match analysis {
        SpiceAnalysis::AcSweep => {
            let driven = voltage_source_positive_nodes(deck);
            let non_driven: Vec<&str> = nodes
                .iter()
                .filter(|n| !driven.iter().any(|d| d == &n.to_ascii_lowercase()))
                .take(6)
                .map(String::as_str)
                .collect();
            if !non_driven.is_empty() {
                non_driven
            } else {
                nodes.iter().take(6).map(String::as_str).collect()
            }
        }
        _ => nodes.iter().take(6).map(String::as_str).collect(),
    };

    let print_exprs = print_nodes
        .iter()
        .map(|n| format!("v({n})"))
        .collect::<Vec<_>>()
        .join(" ");

    match analysis {
        SpiceAnalysis::OperatingPoint => {
            lines.push(".op".to_string());
            if !print_exprs.is_empty() {
                lines.push(format!(".print op {print_exprs}"));
            }
        }
        SpiceAnalysis::Transient => {
            lines.push(".tran 10u 1m".to_string());
            if !print_exprs.is_empty() {
                lines.push(format!(".print tran {print_exprs}"));
            }
        }
        SpiceAnalysis::AcSweep => {
            lines.push(".ac dec 20 10 1Meg".to_string());
            if !print_exprs.is_empty() {
                lines.push(format!(".print ac {print_exprs}"));
            }
        }
        SpiceAnalysis::DcSweep => {
            if let Some(src) = v_sources.first() {
                lines.push(format!(".dc {src} 0 3.3 0.1"));
                if !print_exprs.is_empty() {
                    lines.push(format!(".print dc {print_exprs}"));
                }
            } else {
                lines.push("* No voltage source found for DC sweep".to_string());
            }
        }
    }

    lines.push(".end".to_string());
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// Prepare a freshly exported schematic SPICE deck for simulation:
/// - If `mode_override` is `Some(mode)`, rewrites the analysis card and probes for `mode`.
/// - Otherwise, if the deck already declares a top-level `.op`/`.tran`/`.ac`/`.dc` card,
///   preserves that exact analysis card (and any existing `.print`), appending only a
///   missing `.print` directive before `.end` when none is present.
/// - Otherwise, applies `fallback_analysis`.
pub fn prepare_schematic_deck(
    raw_deck: &str,
    mode_override: Option<SpiceAnalysis>,
    fallback_analysis: SpiceAnalysis,
) -> (SpiceAnalysis, String) {
    if let Some(mode) = mode_override {
        return (mode, apply_analysis_to_deck(raw_deck, mode));
    }
    if let Some(detected) = detect_deck_analysis(raw_deck) {
        let mut subckt_depth = 0usize;
        let mut control_depth = 0usize;
        let mut has_print = false;
        for line in raw_deck.lines() {
            if let Some(tok) = first_spice_token(line) {
                match tok.as_str() {
                    ".subckt" => subckt_depth += 1,
                    ".ends" => subckt_depth = subckt_depth.saturating_sub(1),
                    ".control" => control_depth += 1,
                    ".endc" => control_depth = control_depth.saturating_sub(1),
                    ".print" if subckt_depth == 0 && control_depth == 0 => has_print = true,
                    _ => {}
                }
            }
        }
        if has_print {
            return (detected, raw_deck.to_string());
        }
        // Keep the schematic's original analysis card verbatim; only insert a `.print` line
        // before the top-level `.end`.
        let (nodes, _) = extract_spice_signals_and_sources(raw_deck);
        let print_nodes: Vec<&str> = match detected {
            SpiceAnalysis::AcSweep => {
                let driven = voltage_source_positive_nodes(raw_deck);
                let non_driven: Vec<&str> = nodes
                    .iter()
                    .filter(|n| !driven.iter().any(|d| d == &n.to_ascii_lowercase()))
                    .take(6)
                    .map(String::as_str)
                    .collect();
                if !non_driven.is_empty() {
                    non_driven
                } else {
                    nodes.iter().take(6).map(String::as_str).collect()
                }
            }
            _ => nodes.iter().take(6).map(String::as_str).collect(),
        };
        if print_nodes.is_empty() {
            return (detected, raw_deck.to_string());
        }
        let mode_kw = match detected {
            SpiceAnalysis::OperatingPoint => "op",
            SpiceAnalysis::Transient => "tran",
            SpiceAnalysis::AcSweep => "ac",
            SpiceAnalysis::DcSweep => "dc",
        };
        let print_line = format!(
            ".print {mode_kw} {}",
            print_nodes
                .iter()
                .map(|n| format!("v({n})"))
                .collect::<Vec<_>>()
                .join(" ")
        );
        let mut out_lines: Vec<String> = Vec::new();
        let mut inserted = false;
        subckt_depth = 0;
        control_depth = 0;
        for line in raw_deck.lines() {
            if let Some(tok) = first_spice_token(line) {
                match tok.as_str() {
                    ".subckt" => subckt_depth += 1,
                    ".ends" => subckt_depth = subckt_depth.saturating_sub(1),
                    ".control" => control_depth += 1,
                    ".endc" => control_depth = control_depth.saturating_sub(1),
                    ".end" if subckt_depth == 0 && control_depth == 0 && !inserted => {
                        out_lines.push(print_line.clone());
                        inserted = true;
                    }
                    _ => {}
                }
            }
            out_lines.push(line.to_string());
        }
        if !inserted {
            out_lines.push(print_line);
            out_lines.push(".end".to_string());
        }
        let mut out = out_lines.join("\n");
        out.push('\n');
        return (detected, out);
    }
    (fallback_analysis, apply_analysis_to_deck(raw_deck, fallback_analysis))
}

/// Discover `blood-kicad-cli` (or `kicad-cli`) for SPICE netlist export.
pub fn find_spice_cli(cli_override: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(p) = cli_override {
        if p.is_file() {
            return Ok(p.to_path_buf());
        }
        return Err(format!("Configured KiCad CLI not found: {}", p.display()));
    }
    if let Some(p) = std::env::var_os("KICAD_BLOOD_CLI").map(PathBuf::from) {
        if p.is_file() {
            return Ok(p);
        }
        return Err(format!("KICAD_BLOOD_CLI not found: {}", p.display()));
    }
    let exe_name = format!("blood-kicad-cli{}", std::env::consts::EXE_SUFFIX);
    if let Ok(exe) = std::env::current_exe() {
        let sibling = exe.with_file_name(&exe_name);
        if sibling.is_file() {
            return Ok(sibling);
        }
    }
    if let Some(root) = std::env::var_os("BACKPLANE_KICAD_BLOOD").map(PathBuf::from) {
        for cand in [
            root.join(&exe_name),
            root.join("bin").join(&exe_name),
            root.join("target/release").join(&exe_name),
            root.join("target/debug").join(&exe_name),
        ] {
            if cand.is_file() {
                return Ok(cand);
            }
        }
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let cand = dir.join(&exe_name);
            if cand.is_file() {
                return Ok(cand);
            }
        }
    }
    Err("blood-kicad-cli not found; set KICAD_BLOOD_CLI or place it beside the app.".into())
}

fn copy_schematic_support_tree(
    src_dir: &Path,
    dst_dir: &Path,
    exclude_canon: &Path,
) -> Result<(), String> {
    std::fs::create_dir_all(dst_dir)
        .map_err(|e| format!("Cannot create staging directory {}: {e}", dst_dir.display()))?;
    let entries = std::fs::read_dir(src_dir)
        .map_err(|e| format!("Cannot read schematic directory {}: {e}", src_dir.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path == exclude_canon
            || std::fs::canonicalize(&path)
                .ok()
                .is_some_and(|c| c == exclude_canon || c.starts_with(exclude_canon))
        {
            continue;
        }
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        let name = entry.file_name();
        if ft.is_dir() {
            let name_s = name.to_string_lossy();
            if name_s.starts_with('.')
                || matches!(name_s.as_ref(), "target" | "node_modules" | "build" | "__pycache__")
            {
                continue;
            }
            copy_schematic_support_tree(&path, &dst_dir.join(&name), exclude_canon)?;
            continue;
        }
        if !ft.is_file() {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        if matches!(
            ext.as_str(),
            "kicad_sch" | "kicad_pro" | "kicad_sym" | "lib" | "cir" | "sp" | "mod" | "sub" | "txt"
        ) {
            let dst = dst_dir.join(&name);
            std::fs::copy(&path, &dst).map_err(|e| {
                format!(
                    "Cannot copy schematic support file {} to {}: {e}",
                    path.display(),
                    dst.display()
                )
            })?;
        }
    }
    Ok(())
}

/// Export a runnable SPICE netlist from a real schematic using `blood-kicad-cli sch export netlist
/// --format spice`. When any sheet in `unsaved_sheets` belongs to `root_sch`'s project directory,
/// stages a temporary recursive copy of the schematic tree with unsaved buffers overlaid so disk
/// files are never modified.
pub fn export_schematic_spice_deck(
    root_sch: &Path,
    unsaved_sheets: &[(PathBuf, String)],
    cli_override: Option<&Path>,
) -> Result<String, String> {
    export_schematic_spice_deck_in(root_sch, unsaved_sheets, cli_override, &spice_temp_base())
}

fn export_schematic_spice_deck_in(
    root_sch: &Path,
    unsaved_sheets: &[(PathBuf, String)],
    cli_override: Option<&Path>,
    temp_base: &Path,
) -> Result<String, String> {
    let cli = find_spice_cli(cli_override)?;
    let tmp = tempfile::Builder::new()
        .prefix("kicad-spice-export-")
        .tempdir_in(temp_base)
        .map_err(|e| format!("Cannot create SPICE export temp dir: {e}"))?;
    let exclude_canon =
        std::fs::canonicalize(tmp.path()).unwrap_or_else(|_| tmp.path().to_path_buf());

    let root_dir = root_sch
        .parent()
        .ok_or_else(|| format!("Schematic path has no parent: {}", root_sch.display()))?;
    let canonical_root_dir =
        std::fs::canonicalize(root_dir).unwrap_or_else(|_| root_dir.to_path_buf());

    // Keep only unsaved sheets that belong to this schematic's project tree.
    let mut relevant: Vec<(PathBuf, &str)> = Vec::new();
    for (sheet_path, text) in unsaved_sheets {
        let rel = sheet_path
            .strip_prefix(root_dir)
            .ok()
            .map(PathBuf::from)
            .or_else(|| {
                std::fs::canonicalize(sheet_path)
                    .ok()
                    .and_then(|c| c.strip_prefix(&canonical_root_dir).ok().map(PathBuf::from))
            });
        if let Some(rel) = rel {
            relevant.push((rel, text.as_str()));
        }
    }

    let (input_sch, staged_root) = if relevant.is_empty() {
        (root_sch.to_path_buf(), None)
    } else {
        let root_name = root_sch
            .file_name()
            .ok_or_else(|| format!("Invalid schematic filename: {}", root_sch.display()))?;
        let work_dir = tmp.path().join("work");
        // Pass 1: copy the project schematic tree recursively so saved sub-sheets (e.g.
        // `sub/filter.kicad_sch`) are preserved even when only the root or a sibling is dirty,
        // while excluding our own staging tempdir so a schematic inside `temp_base` never
        // self-copies.
        copy_schematic_support_tree(root_dir, &work_dir, &exclude_canon)?;
        // Pass 2: overlay all relevant unsaved sheet buffers onto the staged tree.
        for (rel, text) in &relevant {
            let target = work_dir.join(rel);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("Cannot create staged subdir {}: {e}", parent.display()))?;
            }
            std::fs::write(&target, text)
                .map_err(|e| format!("Cannot stage unsaved sheet {}: {e}", target.display()))?;
        }
        (
            work_dir.join(root_name),
            Some((work_dir, root_dir.to_path_buf())),
        )
    };

    let out_cir = tmp.path().join("schematic.cir");

    let mut cmd = Command::new(&cli);
    no_console(&mut cmd);
    cmd.args(["sch", "export", "netlist", "--format", "spice", "-o"])
        .arg(&out_cir)
        .arg(&input_sch)
        .env("BLOOD_KICAD_NO_BRIDGE", "1");
    if let Some(root_dir) = root_sch.parent() {
        cmd.env("KIPRJMOD", root_dir);
    }

    let out = cmd
        .output()
        .map_err(|e| format!("Failed to run {}: {e}", cli.display()))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        return Err(format!("SPICE netlist export failed ({}): {detail}", out.status));
    }
    let mut deck = std::fs::read_to_string(&out_cir)
        .map_err(|e| format!("Cannot read exported SPICE netlist {}: {e}", out_cir.display()))?;
    if deck.trim().is_empty() {
        return Err("Exported SPICE netlist is empty.".into());
    }
    // Rewrite any `.include`/`.lib` paths that resolved into the temporary staging folder
    // back to the real project directory so model files remain valid after `tmp` is dropped.
    if let Some((work_dir, real_dir)) = staged_root {
        let real_str = real_dir.to_string_lossy();
        let mut prefixes = vec![work_dir.to_string_lossy().into_owned()];
        if let Ok(canon) = std::fs::canonicalize(&work_dir) {
            let cs = canon.to_string_lossy().into_owned();
            if !prefixes.contains(&cs) {
                prefixes.push(cs);
            }
        }
        deck = deck
            .lines()
            .map(|line| {
                let is_inc = matches!(
                    first_spice_token(line).as_deref(),
                    Some(".include" | ".lib")
                );
                if is_inc {
                    let mut rewritten = line.to_string();
                    for pref in &prefixes {
                        if rewritten.contains(pref.as_str()) {
                            rewritten = rewritten.replace(pref.as_str(), real_str.as_ref());
                        }
                    }
                    rewritten
                } else {
                    line.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        deck.push('\n');
    }
    Ok(deck)
}

impl SpiceSimState {
    /// Request one background check on first use. Reopening during it shares the result.
    pub(super) fn open(&mut self) -> bool {
        self.is_open = true;
        if self.probe != SpiceProbe::Idle {
            return false;
        }
        self.probe = SpiceProbe::Checking;
        true
    }

    pub(super) fn check_ngspice() -> bool {
        ngspice_command()
            .is_ok_and(|mut cmd| cmd.arg("--version").output().is_ok_and(|out| out.status.success()))
    }

    pub(super) fn checked(&mut self, ready: bool) {
        self.probe = if ready { SpiceProbe::Ready } else { SpiceProbe::Unavailable };
    }

    /// Load a freshly exported SPICE netlist for `root`, preserving explicit simulation
    /// directives already present in the schematic or applying the selected analysis mode.
    pub fn load_schematic_deck(&mut self, root: PathBuf, raw_deck: String) {
        self.source_schematic = Some(root);
        self.result = None;
        self.error = None;
        let (mode, deck) = prepare_schematic_deck(
            &raw_deck,
            self.analysis_overridden.then_some(self.analysis),
            self.analysis,
        );
        self.analysis = mode;
        self.deck = deck;
    }

    pub fn set_run_result(&mut self, res: Result<SpiceRunResult, String>) {
        self.running = false;
        match res {
            Ok(ok) => {
                self.result = Some(ok);
                self.error = None;
            }
            Err(err) => {
                self.result = None;
                self.error = Some(err);
            }
        }
    }

    pub fn set_load_error(&mut self, root: Option<PathBuf>, err: String) {
        self.source_schematic = root;
        self.deck.clear();
        self.result = None;
        self.running = false;
        self.error = Some(err);
    }

    pub fn set_analysis(&mut self, analysis: SpiceAnalysis) {
        self.analysis = analysis;
        self.analysis_overridden = true;
        if !self.deck.trim().is_empty() {
            self.deck = apply_analysis_to_deck(&self.deck, analysis);
        }
    }

    pub fn tuner_overrides(&self) -> Vec<(String, f64)> {
        self.ui.borrow().tuner_overrides.clone()
    }

    pub fn custom_probes(&self) -> Vec<String> {
        self.ui.borrow().custom_probes.clone()
    }

    pub fn clear_tuning(&mut self) {
        let mut st = self.ui.borrow_mut();
        st.tuner_overrides.clear();
        st.custom_probes.clear();
    }
}

/// Parse a SPICE numeric value with standard engineering suffixes (`f`, `p`, `n`, `u`, `m`,
/// `k`, `meg`, `g`, `t`, case-insensitive, optional trailing unit letters like `ohm`/`F`/`H`).
pub fn parse_spice_value(raw: &str) -> Option<f64> {
    let s = raw.trim();
    if s.is_empty() || s.starts_with('{') || s.contains('=') {
        return None;
    }
    let bytes = s.as_bytes();
    let mut i = 0;
    if matches!(bytes.get(i), Some(b'+' | b'-')) {
        i += 1;
    }
    let mut has_digit = false;
    while matches!(bytes.get(i), Some(b'0'..=b'9')) {
        has_digit = true;
        i += 1;
    }
    if bytes.get(i) == Some(&b'.') {
        i += 1;
        while matches!(bytes.get(i), Some(b'0'..=b'9')) {
            has_digit = true;
            i += 1;
        }
    }
    if !has_digit {
        return None;
    }
    if matches!(bytes.get(i), Some(b'e' | b'E')) {
        let exp_start = i;
        i += 1;
        if matches!(bytes.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        let mut has_exp_digit = false;
        while matches!(bytes.get(i), Some(b'0'..=b'9')) {
            has_exp_digit = true;
            i += 1;
        }
        if !has_exp_digit {
            i = exp_start;
        }
    }
    let num: f64 = s[..i].parse().ok()?;
    if !num.is_finite() {
        return None;
    }
    let suffix = s[i..].trim().to_ascii_lowercase();
    let mult = if suffix.is_empty() || suffix == "ohm" || suffix == "ohms" || suffix == "f" || suffix == "h" {
        if suffix == "f" {
            // Bare 'f' in SPICE is femto (1e-15), e.g. 10f = 10 fF
            1e-15
        } else {
            1.0
        }
    } else if suffix.starts_with("meg") {
        1e6
    } else if suffix.starts_with("mil") {
        25.4e-6
    } else if suffix.starts_with('t') {
        1e12
    } else if suffix.starts_with('g') {
        1e9
    } else if suffix.starts_with('k') {
        1e3
    } else if suffix.starts_with('m') {
        1e-3
    } else if suffix.starts_with('u') {
        1e-6
    } else if suffix.starts_with('n') {
        1e-9
    } else if suffix.starts_with('p') {
        1e-12
    } else if suffix.starts_with('f') {
        1e-15
    } else {
        return None;
    };
    let val = num * mult;
    val.is_finite().then_some(val)
}

/// Format a positive physical value in ngspice-compatible notation with no spaces.
pub fn format_spice_value(v: f64) -> String {
    let a = v.abs();
    if a >= 1e9 {
        format!("{:.4}g", v / 1e9)
    } else if a >= 1e6 {
        format!("{:.4}meg", v / 1e6)
    } else if a >= 1e3 {
        format!("{:.4}k", v / 1e3)
    } else if a >= 1.0 {
        format!("{:.4}", v)
    } else if a >= 1e-3 {
        format!("{:.4}m", v * 1e3)
    } else if a >= 1e-6 {
        format!("{:.4}u", v * 1e6)
    } else if a >= 1e-9 {
        format!("{:.4}n", v * 1e9)
    } else if a >= 1e-12 {
        format!("{:.4}p", v * 1e12)
    } else {
        format!("{:.4e}", v)
    }
}

/// Extract top-level tunable passive components (`R`, `C`, `L`) from a SPICE deck,
/// skipping line 0 (title), comments, `.subckt ... .ends`, and `.control ... .endc`.
pub fn extract_tunable_components(deck: &str) -> Vec<TunableComponent> {
    let mut out = Vec::new();
    let mut subckt_depth = 0usize;
    let mut control_depth = 0usize;

    for (line_idx, raw_line) in deck.lines().enumerate() {
        let line = raw_line.trim();
        if line_idx == 0 && !line.starts_with('*') && !line.starts_with('.') {
            continue;
        }
        if line.is_empty() || line.starts_with('*') || line.starts_with(';') || line.starts_with('+') {
            continue;
        }
        if line.starts_with('.') {
            if let Some(tok) = first_spice_token(line) {
                match tok.as_str() {
                    ".subckt" => subckt_depth += 1,
                    ".ends" => subckt_depth = subckt_depth.saturating_sub(1),
                    ".control" => control_depth += 1,
                    ".endc" => control_depth = control_depth.saturating_sub(1),
                    _ => {}
                }
            }
            continue;
        }
        if subckt_depth > 0 || control_depth > 0 {
            continue;
        }
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.len() < 4 {
            continue;
        }
        let refdes = tokens[0];
        let unit = match refdes.chars().next().unwrap_or_default().to_ascii_lowercase() {
            'r' => "Ω",
            'c' => "F",
            'l' => "H",
            _ => continue,
        };
        if let Some(nominal) = parse_spice_value(tokens[3]).filter(|&v| v > 0.0) {
            out.push(TunableComponent {
                refdes: refdes.to_string(),
                nominal,
                unit,
            });
        }
    }
    out
}

/// Apply live component tuner value overrides (`R`/`C`/`L`) and optional custom node probes
/// (`.print <mode> v(node) ...`) to a prepared SPICE deck without mutating `.subckt` bodies.
pub fn apply_tuner_and_probes(
    deck: &str,
    analysis: SpiceAnalysis,
    overrides: &[(String, f64)],
    custom_probes: &[String],
) -> String {
    if overrides.is_empty() && custom_probes.is_empty() {
        return deck.to_string();
    }
    let print_kind = match analysis {
        SpiceAnalysis::Transient => Some("tran"),
        SpiceAnalysis::AcSweep => Some("ac"),
        SpiceAnalysis::DcSweep => Some("dc"),
        SpiceAnalysis::OperatingPoint => None,
    };
    let custom_print_line = print_kind.and_then(|kind| {
        if custom_probes.is_empty() {
            None
        } else {
            let exprs = custom_probes
                .iter()
                .map(|n| format!("v({n})"))
                .collect::<Vec<_>>()
                .join(" ");
            Some(format!(".print {kind} {exprs}"))
        }
    });

    let mut subckt_depth = 0usize;
    let mut control_depth = 0usize;
    let mut out_lines: Vec<String> = Vec::new();
    let mut inserted_print = false;
    let mut skip_print_cont = false;

    for (line_idx, raw_line) in deck.lines().enumerate() {
        let trimmed = raw_line.trim();
        if line_idx == 0 && !trimmed.starts_with('*') && !trimmed.starts_with('.') {
            out_lines.push(raw_line.to_string());
            continue;
        }
        if skip_print_cont {
            if trimmed.starts_with('+') {
                continue;
            }
            if trimmed.is_empty() || trimmed.starts_with('*') || trimmed.starts_with(';') {
                out_lines.push(raw_line.to_string());
                continue;
            }
            skip_print_cont = false;
        }
        if trimmed.starts_with('.') {
            if let Some(tok) = first_spice_token(trimmed) {
                match tok.as_str() {
                    ".subckt" => subckt_depth += 1,
                    ".ends" => subckt_depth = subckt_depth.saturating_sub(1),
                    ".control" => control_depth += 1,
                    ".endc" => control_depth = control_depth.saturating_sub(1),
                    ".print" if subckt_depth == 0 && control_depth == 0 && custom_print_line.is_some() => {
                        let card_kind = trimmed.split_whitespace().nth(1);
                        let matches_active = match (print_kind, card_kind) {
                            (Some(want), Some(got)) => got.eq_ignore_ascii_case(want),
                            (Some(_), None) => true,
                            (None, _) => false,
                        };
                        if matches_active {
                            if !inserted_print {
                                if let Some(ref pl) = custom_print_line {
                                    out_lines.push(pl.clone());
                                }
                                inserted_print = true;
                            }
                            skip_print_cont = true;
                            continue;
                        }
                    }
                    ".end" if subckt_depth == 0 && control_depth == 0 => {
                        if !inserted_print {
                            if let Some(ref pl) = custom_print_line {
                                out_lines.push(pl.clone());
                            }
                            inserted_print = true;
                        }
                        out_lines.push(raw_line.to_string());
                        continue;
                    }
                    _ => {}
                }
            }
            out_lines.push(raw_line.to_string());
            continue;
        }

        if subckt_depth == 0
            && control_depth == 0
            && !overrides.is_empty()
            && !trimmed.is_empty()
            && !trimmed.starts_with('*')
            && !trimmed.starts_with(';')
            && !trimmed.starts_with('+')
        {
            let mut tokens: Vec<String> = trimmed.split_whitespace().map(|s| s.to_string()).collect();
            if tokens.len() >= 4 {
                if let Some((_, val)) = overrides
                    .iter()
                    .find(|(r, _)| r.eq_ignore_ascii_case(&tokens[0]))
                {
                    if *val > 0.0 && val.is_finite() {
                        tokens[3] = format_spice_value(*val);
                        out_lines.push(tokens.join(" "));
                        continue;
                    }
                }
            }
        }
        out_lines.push(raw_line.to_string());
    }

    if !inserted_print {
        if let Some(pl) = custom_print_line {
            out_lines.push(pl);
        }
    }
    let mut out = out_lines.join("\n");
    out.push('\n');
    out
}

/// Format an engineering value compactly for waveform axis readouts.
fn fmt_eng(v: f64) -> String {
    fmt_eng_to(v, f64::INFINITY)
}
/// The same with as many digits as it takes to tell values apart that are `step` from one another.
fn fmt_eng_to(v: f64, step: f64) -> String {
    let a = v.abs();
    if a == 0.0 {
        return "0".into();
    }
    let scales = [(1e6, "M", 2), (1e3, "k", 2), (1.0, "", 3), (1e-3, "m", 2), (1e-6, "u", 2), (1e-9, "n", 2), (1e-12, "p", 2)];
    let Some((scale, unit, least)) = scales.into_iter().find(|s| a >= s.0) else {
        return format!("{v:.2e}");
    };
    let most = if step > 0.0 && step.is_finite() { (scale / step).log10().ceil().clamp(0.0, 9.0) as usize } else { 0 };
    format!("{:.*}{unit}", most.max(least), v / scale)
}

/// Returns true when visible waveforms represent a complex AC frequency sweep suitable for a
/// dual-axis log-frequency Bode plot (magnitude dB + phase degrees).
pub fn is_bode_plot(waveforms: &[SpiceWaveform]) -> bool {
    let mut has_complex = false;
    for wf in waveforms.iter().filter(|w| w.visible && !w.x.is_empty()) {
        if wf.is_complex() {
            has_complex = true;
            if wf.x.iter().any(|&xv| !xv.is_finite() || xv <= 0.0) {
                return false;
            }
        }
    }
    has_complex
}

/// First sample at or beyond the target in sweep order, or x.len() past the end.
fn sweep_index(x: &[f64], target: f64) -> usize {
    if x.last() < x.first() {
        x.partition_point(|&v| v > target)
    } else {
        x.partition_point(|&v| v < target)
    }
}

/// Linearly interpolate `y` at `target_x` over a monotonic (ascending or descending) waveform axis.
pub fn sample_waveform_at(x: &[f64], y: &[f64], target_x: f64) -> Option<f64> {
    if x.is_empty() || x.len() != y.len() || !target_x.is_finite() {
        return None;
    }
    let idx = sweep_index(x, target_x);
    if idx == 0 || idx == x.len() || x[idx] == target_x {
        return Some(y[idx.min(x.len() - 1)]);
    }
    let (x0, x1) = (x[idx - 1], x[idx]);
    let (y0, y1) = (y[idx - 1], y[idx]);
    let span = x1 - x0;
    if span.abs() < 1e-18 {
        return Some(y0);
    }
    let t = (target_x - x0) / span;
    Some(y0 + t * (y1 - y0))
}

/// Interpolate a Bode magnitude curve in display coordinates (`log10(freq)`, `dB`) so cursor
/// readouts agree with the drawn straight segments between frequency samples.
fn sample_bode_db_at(x: &[f64], mag: &[f64], target_x: f64) -> Option<f64> {
    if x.is_empty() || x.len() != mag.len() || !target_x.is_finite() || target_x <= 0.0 {
        return None;
    }
    let idx = sweep_index(x, target_x);
    if idx == 0 || idx == x.len() || x[idx] == target_x {
        return Some(SpiceWaveform::mag_db(mag[idx.min(x.len() - 1)]));
    }
    let (x0, x1) = (x[idx - 1], x[idx]);
    let (db0, db1) = (SpiceWaveform::mag_db(mag[idx - 1]), SpiceWaveform::mag_db(mag[idx]));
    if x0 <= 0.0 || x1 <= 0.0 {
        return Some(db0);
    }
    let (lx0, lx1) = (x0.log10(), x1.log10());
    let span = lx1 - lx0;
    if span.abs() < 1e-18 {
        return Some(db0);
    }
    let t = (target_x.log10() - lx0) / span;
    Some(db0 + t * (db1 - db0))
}

/// Interpolate a Bode phase curve in `log10(freq)` using shortest-arc circular wrapping so
/// transitions across `±180°` (e.g. `+179°` to `-179°`) stay near `±180°` instead of crossing `0°`.
fn sample_bode_phase_at(x: &[f64], phase_deg: &[f64], target_x: f64) -> Option<f64> {
    if x.is_empty() || x.len() != phase_deg.len() || !target_x.is_finite() || target_x <= 0.0 {
        return None;
    }
    let idx = sweep_index(x, target_x);
    if idx == 0 || idx == x.len() || x[idx] == target_x {
        return Some(phase_deg[idx.min(x.len() - 1)]);
    }
    let (x0, x1) = (x[idx - 1], x[idx]);
    let (p0, p1) = (phase_deg[idx - 1], phase_deg[idx]);
    if x0 <= 0.0 || x1 <= 0.0 {
        return Some(p0);
    }
    let (lx0, lx1) = (x0.log10(), x1.log10());
    let span = lx1 - lx0;
    if span.abs() < 1e-18 {
        return Some(p0);
    }
    let t = (target_x.log10() - lx0) / span;
    let delta = (p1 - p0 + 180.0).rem_euclid(360.0) - 180.0;
    let mut wrapped = (p0 + t * delta + 180.0).rem_euclid(360.0) - 180.0;
    if (wrapped - (-180.0)).abs() < 1e-9 && (p0 > 0.0 || p1 > 0.0) {
        wrapped = 180.0;
    }
    Some(wrapped)
}

#[derive(Debug, Clone, PartialEq)]
pub struct CursorSignalReadout {
    pub name: String,
    pub color: u32,
    pub y1: f64,
    pub y2: f64,
    pub dy: f64,
    pub phase1_deg: Option<f64>,
    pub phase2_deg: Option<f64>,
    pub dphase_deg: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CursorReadout {
    pub x_label: String,
    pub is_bode: bool,
    pub x1: f64,
    pub x2: f64,
    pub dx: f64,
    pub inv_dx: Option<f64>,
    pub signals: Vec<CursorSignalReadout>,
}

/// Zoom a normalized display-X window `[x0, x1]` around `anchor_frac ∈ [0, 1]` by `factor`
/// (`factor < 1.0` zooms in, `factor > 1.0` zooms out), keeping the anchored point fixed.
pub fn zoom_x_window(x0: f64, x1: f64, anchor_frac: f64, factor: f64) -> (f64, f64) {
    const MIN_SPAN: f64 = 1e-4;
    let cur0 = x0.clamp(0.0, 1.0 - MIN_SPAN);
    let cur1 = x1.clamp(cur0 + MIN_SPAN, 1.0);
    let cur_span = (cur1 - cur0).max(MIN_SPAN);
    let a = anchor_frac.clamp(0.0, 1.0);
    let anchor_u = cur0 + a * cur_span;
    let new_span = (cur_span * factor).clamp(MIN_SPAN, 1.0);
    let new0 = (anchor_u - a * new_span).clamp(0.0, 1.0 - new_span);
    (new0, (new0 + new_span).min(1.0))
}

/// Compute the visible `(min_x, max_x, is_bode)` range for the normalized X zoom window `[view_x0, view_x1]`.
pub fn visible_x_bounds(
    waveforms: &[SpiceWaveform],
    view_x0: f64,
    view_x1: f64,
) -> Option<(f64, f64, bool)> {
    let mut full_min = f64::INFINITY;
    let mut full_max = f64::NEG_INFINITY;
    for wf in waveforms.iter().filter(|w| w.visible && !w.x.is_empty()) {
        for &xv in &wf.x {
            full_min = full_min.min(xv);
            full_max = full_max.max(xv);
        }
    }
    if !full_min.is_finite() || !full_max.is_finite() {
        return None;
    }
    let bode = is_bode_plot(waveforms);
    let v0 = view_x0.clamp(0.0, 1.0);
    let v1 = view_x1.clamp(v0, 1.0);
    if v0 <= 1e-9 && v1 >= 1.0 - 1e-9 {
        return Some((full_min, full_max, bode));
    }
    if bode && full_min > 0.0 && full_max > full_min {
        let lmin = full_min.log10();
        let lspan = full_max.log10() - lmin;
        return Some((
            10.0_f64.powf(lmin + v0 * lspan),
            10.0_f64.powf(lmin + v1 * lspan),
            true,
        ));
    }
    let span = full_max - full_min;
    Some((full_min + v0 * span, full_min + v1 * span, bode))
}

fn csv_escape(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// Format visible SPICE waveforms (or `.op` node operating points) as RFC 4180 CSV.
/// Merge differing grids in the first nonconstant trace's direction. Interpolate
/// only inside each trace's measured range, leaving other cells empty.
pub fn format_spice_csv(result: &SpiceRunResult) -> Result<String, String> {
    let visible: Vec<&SpiceWaveform> = result
        .waveforms
        .iter()
        .filter(|w| w.visible && !w.x.is_empty())
        .collect();
    if !visible.is_empty() {
        let bode = is_bode_plot(&result.waveforms);
        let x_label = visible
            .iter()
            .find(|w| !w.x_label.is_empty())
            .map(|w| w.x_label.as_str())
            .unwrap_or("x");

        // Use exact X grid when all visible waveforms share the same X points; otherwise merge.
        let shared_grid = visible.iter().all(|w| w.x == visible[0].x);
        let grid: Vec<f64> = if shared_grid {
            visible[0].x.clone()
        } else {
            let mut all_x: Vec<f64> = visible
                .iter()
                .flat_map(|w| w.x.iter().copied())
                .filter(|x| x.is_finite())
                .collect();
            all_x.sort_by(|a, b| a.total_cmp(b));
            all_x.dedup();
            if let Some(w) = visible.iter().find(|w| w.x.first() != w.x.last())
                && w.x.last() < w.x.first()
            {
                all_x.reverse();
            }
            all_x
        };

        let mut out = String::new();
        out.push_str(&csv_escape(x_label));
        for wf in &visible {
            if bode && wf.is_complex() {
                out.push(',');
                out.push_str(&csv_escape(&format!("{}_mag_db", wf.name)));
                out.push(',');
                out.push_str(&csv_escape(&format!("{}_phase_deg", wf.name)));
            } else {
                out.push(',');
                out.push_str(&csv_escape(&wf.name));
            }
        }
        out.push('\n');

        for (row_idx, &xv) in grid.iter().enumerate() {
            out.push_str(&format!("{xv:.12e}"));
            for wf in &visible {
                let first = wf.x[0];
                let last = wf.x[wf.x.len() - 1];
                if !shared_grid && !(first.min(last)..=first.max(last)).contains(&xv) {
                    out.push_str(if bode && wf.is_complex() { ",," } else { "," });
                    continue;
                }
                if bode && wf.is_complex() {
                    let db = if shared_grid {
                        Some(SpiceWaveform::mag_db(wf.y[row_idx]))
                    } else {
                        sample_bode_db_at(&wf.x, &wf.y, xv)
                    };
                    let ph = if shared_grid {
                        wf.phase_deg.get(row_idx).copied()
                    } else {
                        sample_bode_phase_at(&wf.x, &wf.phase_deg, xv)
                    };
                    out.push(',');
                    if let Some(v) = db {
                        out.push_str(&format!("{v:.6}"));
                    }
                    out.push(',');
                    if let Some(p) = ph {
                        out.push_str(&format!("{p:.4}"));
                    }
                } else {
                    let val = if shared_grid {
                        wf.y.get(row_idx).copied()
                    } else {
                        sample_waveform_at(&wf.x, &wf.y, xv)
                    };
                    out.push(',');
                    if let Some(v) = val {
                        out.push_str(&format!("{v:.12e}"));
                    }
                }
            }
            out.push('\n');
        }
        return Ok(out);
    }

    if !result.op_values.is_empty() {
        let mut out = String::from("node,value\n");
        for (k, v) in &result.op_values {
            out.push_str(&csv_escape(k));
            out.push(',');
            out.push_str(&format!("{v:.12e}\n"));
        }
        return Ok(out);
    }

    Err("No visible waveforms or operating-point values to export.".into())
}

/// Write visible SPICE waveforms (or `.op` values) to a non-clobbering CSV file in `dir`.
pub fn write_spice_csv(
    dir: &Path,
    stem: &str,
    analysis: SpiceAnalysis,
    result: &SpiceRunResult,
) -> Result<PathBuf, String> {
    let csv = format_spice_csv(result)?;
    let mode = match analysis {
        SpiceAnalysis::OperatingPoint => "op",
        SpiceAnalysis::Transient => "tran",
        SpiceAnalysis::AcSweep => "ac",
        SpiceAnalysis::DcSweep => "dc",
    };
    let clean_stem: String = stem
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') { c } else { '_' })
        .collect();
    let base_stem = if clean_stem.is_empty() { "spice" } else { clean_stem.as_str() };
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("Cannot create export directory {}: {e}", dir.display()))?;

    for idx in 1..=9999u32 {
        let name = if idx == 1 {
            format!("{base_stem}_spice_{mode}.csv")
        } else {
            format!("{base_stem}_spice_{mode}_{idx}.csv")
        };
        let path = dir.join(name);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut f) => {
                f.write_all(csv.as_bytes())
                    .map_err(|e| format!("Failed writing {}: {e}", path.display()))?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("Cannot create {}: {e}", path.display())),
        }
    }
    Err("Too many existing SPICE CSV exports in destination folder.".into())
}

/// Compute `C1`/`C2` cursor coordinates, `ΔX`, `1/|ΔX|`, and interpolated per-signal `Y1`/`Y2`/`ΔY`
/// (with dB magnitude and phase degrees for AC Bode plots). The cursors are fractions of the full X range.
pub fn compute_cursor_readout(
    waveforms: &[SpiceWaveform],
    c1_frac: f64,
    c2_frac: f64,
) -> Option<CursorReadout> {
    let (min_x, max_x, bode) = visible_x_bounds(waveforms, 0.0, 1.0)?;
    let x_label = waveforms
        .iter()
        .filter(|w| w.visible && !w.x.is_empty() && !w.x_label.is_empty())
        .map(|w| w.x_label.clone())
        .next()
        .unwrap_or_else(|| "x".to_string());
    let f1 = c1_frac.clamp(0.0, 1.0);
    let f2 = c2_frac.clamp(0.0, 1.0);
    let (x1, x2) = if bode {
        let lmin = min_x.log10();
        let lmax = max_x.log10();
        (10.0_f64.powf(lmin + f1 * (lmax - lmin)), 10.0_f64.powf(lmin + f2 * (lmax - lmin)))
    } else {
        (min_x + f1 * (max_x - min_x), min_x + f2 * (max_x - min_x))
    };
    let dx = x2 - x1;
    let inv_dx = (dx.abs() > 1e-15).then(|| 1.0 / dx.abs());

    let mut signals = Vec::new();
    for wf in waveforms.iter().filter(|w| w.visible && !w.x.is_empty()) {
        if bode && wf.is_complex() {
            let Some(db1) = sample_bode_db_at(&wf.x, &wf.y, x1) else {
                continue;
            };
            let Some(db2) = sample_bode_db_at(&wf.x, &wf.y, x2) else {
                continue;
            };
            let p1 = sample_bode_phase_at(&wf.x, &wf.phase_deg, x1);
            let p2 = sample_bode_phase_at(&wf.x, &wf.phase_deg, x2);
            let dp = p1.zip(p2).map(|(a, b)| b - a);
            signals.push(CursorSignalReadout {
                name: wf.name.clone(),
                color: wf.color,
                y1: db1,
                y2: db2,
                dy: db2 - db1,
                phase1_deg: p1,
                phase2_deg: p2,
                dphase_deg: dp,
            });
        } else {
            let Some(raw_y1) = sample_waveform_at(&wf.x, &wf.y, x1) else {
                continue;
            };
            let Some(raw_y2) = sample_waveform_at(&wf.x, &wf.y, x2) else {
                continue;
            };
            signals.push(CursorSignalReadout {
                name: wf.name.clone(),
                color: wf.color,
                y1: raw_y1,
                y2: raw_y2,
                dy: raw_y2 - raw_y1,
                phase1_deg: None,
                phase2_deg: None,
                dphase_deg: None,
            });
        }
    }
    Some(CursorReadout { x_label, is_bode: bode, x1, x2, dx, inv_dx, signals })
}

/// Compute visible Y bounds over `[min_x, max_x]`, including interpolated boundary values so a
/// zoomed window containing 0 or 1 sampled vertices still frames crossing segments accurately.
fn visible_y_bounds(
    waveforms: &[SpiceWaveform],
    min_x: f64,
    max_x: f64,
    bode: bool,
    zoomed: bool,
) -> Option<(f64, f64)> {
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for wf in waveforms.iter().filter(|w| w.visible && !w.x.is_empty()) {
        for (&xv, &yv) in wf.x.iter().zip(wf.y.iter()) {
            if !zoomed || (xv >= min_x && xv <= max_x) {
                let val = if bode && wf.is_complex() { SpiceWaveform::mag_db(yv) } else { yv };
                min_y = min_y.min(val);
                max_y = max_y.max(val);
            }
        }
        if zoomed {
            let wf_lo = wf.x[0].min(wf.x[wf.x.len() - 1]);
            let wf_hi = wf.x[0].max(wf.x[wf.x.len() - 1]);
            if wf_lo <= max_x && wf_hi >= min_x {
                for bx in [min_x.clamp(wf_lo, wf_hi), max_x.clamp(wf_lo, wf_hi)] {
                    let sampled = if bode && wf.is_complex() {
                        sample_bode_db_at(&wf.x, &wf.y, bx)
                    } else {
                        sample_waveform_at(&wf.x, &wf.y, bx)
                    };
                    if let Some(val) = sampled {
                        min_y = min_y.min(val);
                        max_y = max_y.max(val);
                    }
                }
            }
        }
    }
    if !min_y.is_finite() || !max_y.is_finite() {
        for wf in waveforms.iter().filter(|w| w.visible) {
            for &yv in &wf.y {
                let val = if bode && wf.is_complex() { SpiceWaveform::mag_db(yv) } else { yv };
                min_y = min_y.min(val);
                max_y = max_y.max(val);
            }
        }
    }
    (min_y.is_finite() && max_y.is_finite()).then_some((min_y, max_y))
}

fn waveform_range_summary(
    waveforms: &[SpiceWaveform],
    show_phase: bool,
    view_x0: f64,
    view_x1: f64,
) -> Option<String> {
    let (min_x, max_x, bode) = visible_x_bounds(waveforms, view_x0, view_x1)?;
    let zoomed = view_x0 > 1e-6 || view_x1 < 1.0 - 1e-6;
    let (min_y, max_y) = visible_y_bounds(waveforms, min_x, max_x, bode, zoomed)?;
    let mut min_ph = f64::INFINITY;
    let mut max_ph = f64::NEG_INFINITY;
    let mut x_label = "x";
    for wf in waveforms.iter().filter(|w| w.visible) {
        if !wf.x_label.is_empty() {
            x_label = &wf.x_label;
        }
        if bode && wf.is_complex() {
            for (&xv, &pv) in wf.x.iter().zip(wf.phase_deg.iter()) {
                if !zoomed || (xv >= min_x && xv <= max_x) {
                    min_ph = min_ph.min(pv);
                    max_ph = max_ph.max(pv);
                }
            }
        }
    }
    let ztag = if zoomed { " (zoomed)" } else { "" };
    if bode {
        let mut s = format!(
            "{x_label} (log){ztag}: [{} Hz .. {} Hz]   Mag: [{:.1} .. {:.1} dB]",
            fmt_eng_to(min_x, (max_x - min_x) / 100.0),
            fmt_eng_to(max_x, (max_x - min_x) / 100.0),
            min_y,
            max_y,
        );
        if show_phase && min_ph.is_finite() && max_ph.is_finite() {
            s.push_str(&format!("   Phase (dashed): [{min_ph:.1}° .. {max_ph:.1}°]"));
        }
        return Some(s);
    }
    Some(format!(
        "{x_label}{ztag}: [{} .. {}]   Y: [{} .. {}]",
        fmt_eng_to(min_x, (max_x - min_x) / 100.0),
        fmt_eng_to(max_x, (max_x - min_x) / 100.0),
        fmt_eng_to(min_y, (max_y - min_y) / 100.0),
        fmt_eng_to(max_y, (max_y - min_y) / 100.0),
    ))
}

/// Parse tabular `ngspice -b` stdout from `.print` and `.op` directives into structured waveforms.
/// Handles multi-table / multi-page output (such as `.print ac v(out) v(in)` emitting separate
/// `Index frequency <sig>` tables) and both `re,\tim` and `re,im` complex AC formats.
pub fn parse_ngspice_output(stdout: &str) -> SpiceRunResult {
    let mut waveforms: Vec<SpiceWaveform> = Vec::new();
    let mut op_values: Vec<(String, f64)> = Vec::new();
    let mut active_indices: Vec<usize> = Vec::new();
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
                active_indices.clear();
                continue;
            }
            op_table_cols.clear();
            active_indices.clear();
            if cols.len() >= 3 {
                let x_label = cols[1].clone();
                for h in &cols[2..] {
                    if let Some(existing) = waveforms
                        .iter()
                        .position(|w| w.name == *h && w.x_label == x_label)
                    {
                        active_indices.push(existing);
                    } else {
                        let idx = waveforms.len();
                        waveforms.push(SpiceWaveform {
                            name: h.clone(),
                            x_label: x_label.clone(),
                            x: Vec::new(),
                            y: Vec::new(),
                            phase_deg: Vec::new(),
                            color: TRACE_PALETTE[idx % TRACE_PALETTE.len()],
                            visible: true,
                        });
                        active_indices.push(idx);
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

        if in_table && !active_indices.is_empty() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 2 + active_indices.len() && parts[0].parse::<usize>().is_ok() {
                if let Ok(xv) = parts[1].parse::<f64>() {
                    let mut tok_idx = 2;
                    let mut parsed: Vec<(usize, f64, Option<f64>)> = Vec::with_capacity(active_indices.len());
                    let mut ok = true;
                    for &wf_idx in &active_indices {
                        if tok_idx >= parts.len() {
                            ok = false;
                            break;
                        }
                        let tok = parts[tok_idx];
                        tok_idx += 1;
                        if let Some(re_str) = tok.strip_suffix(',') {
                            // ngspice AC format: `<re>,\t<im>` (whitespace after comma)
                            if tok_idx >= parts.len() {
                                ok = false;
                                break;
                            }
                            let im_str = parts[tok_idx];
                            tok_idx += 1;
                            match (re_str.parse::<f64>(), im_str.parse::<f64>()) {
                                (Ok(r), Ok(i)) => {
                                    parsed.push((wf_idx, (r * r + i * i).sqrt(), Some(i.atan2(r).to_degrees())));
                                }
                                _ => {
                                    ok = false;
                                    break;
                                }
                            }
                        } else if let Some((re_str, im_str)) = tok.split_once(',') {
                            // Compact complex format: `<re>,<im>`
                            match (re_str.parse::<f64>(), im_str.parse::<f64>()) {
                                (Ok(r), Ok(i)) => {
                                    parsed.push((wf_idx, (r * r + i * i).sqrt(), Some(i.atan2(r).to_degrees())));
                                }
                                _ => {
                                    ok = false;
                                    break;
                                }
                            }
                        } else if let Ok(v) = tok.parse::<f64>() {
                            parsed.push((wf_idx, v, None));
                        } else {
                            ok = false;
                            break;
                        }
                    }
                    if ok && parsed.len() == active_indices.len() {
                        for (wf_idx, yv, ph) in parsed {
                            let wf = &mut waveforms[wf_idx];
                            wf.x.push(xv);
                            wf.y.push(yv);
                            if let Some(deg) = ph {
                                wf.phase_deg.push(deg);
                            }
                        }
                        continue;
                    }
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

/// Execute `ngspice -b` on a SPICE netlist deck in an isolated temporary directory and parse
/// the resulting waveforms.
pub fn run_ngspice(deck: &str) -> Result<SpiceRunResult, String> {
    run_ngspice_in(deck, None)
}

/// Execute `ngspice -b` on a SPICE netlist deck using `project_dir` as the working directory
/// when provided so relative `.include` / `.lib` model files resolve against the real project.
pub fn run_ngspice_in(deck: &str, project_dir: Option<&Path>) -> Result<SpiceRunResult, String> {
    if deck.trim().is_empty() {
        return Err("No SPICE netlist loaded for this schematic.".into());
    }
    if deck
        .lines()
        .any(|l| l.trim() == "* No voltage source found for DC sweep")
    {
        return Err("No voltage source (V...) found in schematic for DC sweep.".into());
    }
    let tmp = tempfile::Builder::new()
        .prefix("kicad-spice-")
        .tempdir_in(spice_temp_base())
        .map_err(|e| format!("Cannot create SPICE temp dir: {e}"))?;
    let deck_path = tmp.path().join("circuit.cir");
    std::fs::write(&deck_path, deck)
        .map_err(|e| format!("Cannot write SPICE deck {}: {e}", deck_path.display()))?;

    let mut cmd = ngspice_command()?;
    if let Some(dir) = project_dir.filter(|d| d.is_dir()) {
        cmd.current_dir(dir);
    }
    let out = cmd
        .arg("-b")
        .arg(&deck_path)
        .output()
        .map_err(|e| format!("Failed to launch ngspice: {e}"))?;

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

fn render_waveform_plot(
    waveforms: Vec<SpiceWaveform>,
    ui: Rc<RefCell<SpicePlotUi>>,
    theme: &Theme,
) -> impl IntoElement {
    let bg = theme.canvas_bg();
    let grid = theme.line();
    let c1_color = theme.accent();
    let c2_color = theme.warn();
    let ui_paint = ui.clone();
    let ui_left = ui.clone();
    let ui_right = ui.clone();
    let ui_wheel = ui;

    div()
        .w_full()
        .h(px(240.0))
        .cursor_crosshair()
        .on_scroll_wheel(move |ev: &ScrollWheelEvent, window, cx| {
            // The dialog around it is not to scroll as well.
            cx.stop_propagation();
            let mut st = ui_wheel.borrow_mut();
            let dy = match ev.delta {
                ScrollDelta::Pixels(p) => f32::from(p.y) as f64,
                ScrollDelta::Lines(l) => (l.y as f64) * 24.0,
            };
            if dy.abs() < 1e-6 {
                return;
            }
            let anchor = st
                .plot_x_range
                .map(|(x0, pw)| ((f32::from(ev.position.x) as f64 - x0) / pw.max(1.0)).clamp(0.0, 1.0))
                .unwrap_or(0.5);
            let factor = if dy > 0.0 { 0.75 } else { 1.0 / 0.75 };
            let (nx0, nx1) = zoom_x_window(st.view_x0, st.view_x1, anchor, factor);
            st.view_x0 = nx0;
            st.view_x1 = nx1;
            window.refresh();
        })
        .on_mouse_down(MouseButton::Left, move |ev, window, _| {
            let mut st = ui_left.borrow_mut();
            if let Some((x0, pw)) = st.plot_x_range {
                let mx = f32::from(ev.position.x) as f64;
                let frac = from_view(((mx - x0) / pw.max(1.0)).clamp(0.0, 1.0), st.view_x0, st.view_x1);
                st.cursors_enabled = true;
                if ev.modifiers.shift || st.active_cursor == 1 {
                    st.c2_frac = frac;
                } else {
                    st.c1_frac = frac;
                }
                window.refresh();
            }
        })
        .on_mouse_down(MouseButton::Right, move |ev, window, _| {
            let mut st = ui_right.borrow_mut();
            if let Some((x0, pw)) = st.plot_x_range {
                let mx = f32::from(ev.position.x) as f64;
                let frac = from_view(((mx - x0) / pw.max(1.0)).clamp(0.0, 1.0), st.view_x0, st.view_x1);
                st.cursors_enabled = true;
                st.c2_frac = frac;
                window.refresh();
            }
        })
        .child(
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
                        let pad_r = 16.0;
                        let pad_t = 12.0;
                        let pad_b = 16.0;
                        let pw = (bw - pad_l - pad_r).max(1.0);
                        let ph = (bh - pad_t - pad_b).max(1.0);

                        let (cursors_enabled, c1_frac, c2_frac, show_phase, view_x0, view_x1) = {
                            let mut st = ui_paint.borrow_mut();
                            st.plot_x_range = Some((bx + pad_l, pw));
                            (st.cursors_enabled, st.c1_frac, st.c2_frac, st.show_phase, st.view_x0, st.view_x1)
                        };

                        let zoomed = view_x0 > 1e-6 || view_x1 < 1.0 - 1e-6;
                        let (min_x, max_x, bode) = visible_x_bounds(&waveforms, view_x0, view_x1)
                            .unwrap_or((f64::INFINITY, f64::NEG_INFINITY, false));
                        let (mut min_y, mut max_y) = if min_x.is_finite() && max_x.is_finite() {
                            visible_y_bounds(&waveforms, min_x, max_x, bode, zoomed)
                                .unwrap_or((f64::INFINITY, f64::NEG_INFINITY))
                        } else {
                            (f64::INFINITY, f64::NEG_INFINITY)
                        };

                        // Gridlines (logarithmic decades for Bode X-axis, 4x4 linear otherwise)
                        let mut gpath = PathBuilder::stroke(px(1.0));
                        for step in 0..=4 {
                            let frac = step as f64 / 4.0;
                            let gy = by + pad_t + frac * ph;
                            gpath.move_to(point(px((bx + pad_l) as f32), px(gy as f32)));
                            gpath.line_to(point(px((bx + pad_l + pw) as f32), px(gy as f32)));
                        }
                        if bode && min_x.is_finite() && max_x.is_finite() && max_x > min_x {
                            let lmin = min_x.log10();
                            let lmax = max_x.log10();
                            let lspan = (lmax - lmin).max(1e-6);
                            let d_start = lmin.floor() as i32;
                            let d_end = lmax.ceil() as i32;
                            for dec in d_start..=d_end {
                                let frac = (dec as f64 - lmin) / lspan;
                                if (-0.001..=1.001).contains(&frac) {
                                    let gx = bx + pad_l + frac.clamp(0.0, 1.0) * pw;
                                    gpath.move_to(point(px(gx as f32), px((by + pad_t) as f32)));
                                    gpath.line_to(point(px(gx as f32), px((by + pad_t + ph) as f32)));
                                }
                            }
                        } else {
                            for step in 0..=4 {
                                let frac = step as f64 / 4.0;
                                let gx = bx + pad_l + frac * pw;
                                gpath.move_to(point(px(gx as f32), px((by + pad_t) as f32)));
                                gpath.line_to(point(px(gx as f32), px((by + pad_t + ph) as f32)));
                            }
                        }
                        if let Ok(path) = gpath.build() {
                            w.paint_path(path, grid);
                        }

                        if !min_x.is_finite() || !min_y.is_finite() {
                            return;
                        }
                        if bode && (max_y - min_y) < 10.0 {
                            let mid = 0.5 * (min_y + max_y);
                            min_y = mid - 5.0;
                            max_y = mid + 5.0;
                        }
                        let span_x = (max_x - min_x).max(1e-12);
                        let lmin = if bode { min_x.log10() } else { 0.0 };
                        let lspan = if bode { (max_x.log10() - lmin).max(1e-6) } else { 1.0 };
                        let span_y = (max_y - min_y).max(1e-9);

                        let x_to_px = |xv: f64| -> f64 {
                            let u = if bode {
                                (xv.max(1e-18).log10() - lmin) / lspan
                            } else {
                                (xv - min_x) / span_x
                            };
                            bx + pad_l + u * pw
                        };

                        let plot_bounds = Bounds::new(
                            point(px((bx + pad_l) as f32), px((by + pad_t) as f32)),
                            gpui::size(px(pw as f32), px(ph as f32)),
                        );
                        w.with_content_mask(Some(ContentMask { bounds: plot_bounds }), |w| {
                            for wf in waveforms.iter().filter(|w| w.visible && w.x.len() >= 2) {
                                // Primary trace: linear Y (TRAN/DC) or Magnitude dB (AC Bode, left axis)
                                let mut trace = PathBuilder::stroke(px(1.8));
                                for (idx, (&xv, &yv)) in wf.x.iter().zip(wf.y.iter()).enumerate() {
                                    let val = if bode && wf.is_complex() { SpiceWaveform::mag_db(yv) } else { yv };
                                    let sx = x_to_px(xv);
                                    let sy = by + pad_t + (1.0 - (val - min_y) / span_y) * ph;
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

                                // Secondary Bode trace: Phase degrees (right axis, -180°..+180°, dashed)
                                if bode && show_phase && wf.is_complex() {
                                    let mut ptrace = PathBuilder::stroke(px(1.2));
                                    let mut prev: Option<(f64, f64, f64)> = None;
                                    for (&xv, &deg) in wf.x.iter().zip(wf.phase_deg.iter()) {
                                        let sx = x_to_px(xv);
                                        let sy = by + pad_t + (1.0 - (deg + 180.0) / 360.0) * ph;
                                        if let Some((px0, py0, prev_deg)) = prev {
                                            // Skip drawing across ±180° phase wrap discontinuities
                                            if (deg - prev_deg).abs() <= 180.0 {
                                                let mx = px0 + (sx - px0) * 0.6;
                                                let my = py0 + (sy - py0) * 0.6;
                                                ptrace.move_to(point(px(px0 as f32), px(py0 as f32)));
                                                ptrace.line_to(point(px(mx as f32), px(my as f32)));
                                            }
                                        }
                                        prev = Some((sx, sy, deg));
                                    }
                                    if let Ok(path) = ptrace.build() {
                                        let phase_rgba = (wf.color << 8) | 0xA8;
                                        w.paint_path(path, rgba(phase_rgba));
                                    }
                                }
                            }
                        });

                        // Interactive C1 / C2 measurement cursors
                        if cursors_enabled {
                            for (frac, col) in [(c1_frac, c1_color), (c2_frac, c2_color)] {
                                let Some(at) = to_view(frac, view_x0, view_x1) else { continue };
                                let cx_px = bx + pad_l + at * pw;
                                let mut cpath = PathBuilder::stroke(px(1.3));
                                cpath.move_to(point(px(cx_px as f32), px((by + pad_t) as f32)));
                                cpath.line_to(point(px(cx_px as f32), px((by + pad_t + ph) as f32)));
                                if let Ok(path) = cpath.build() {
                                    w.paint_path(path, col);
                                }
                            }
                        }
                    });
                },
            )
            .size_full(),
        )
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

    let (
        cursors_enabled,
        c1_frac,
        c2_frac,
        active_cursor,
        show_phase,
        show_tuner,
        show_probes,
        tuner_overrides,
        custom_probes,
        view_x0,
        view_x1,
        export_notice,
    ) = {
        let st = state.ui.borrow();
        (
            st.cursors_enabled,
            st.c1_frac,
            st.c2_frac,
            st.active_cursor,
            st.show_phase,
            st.show_tuner,
            st.show_probes,
            st.tuner_overrides.clone(),
            st.custom_probes.clone(),
            st.view_x0,
            st.view_x1,
            st.export_notice.clone(),
        )
    };
    let is_zoomed = view_x0 > 1e-6 || view_x1 < 1.0 - 1e-6;
    let tunables = extract_tunable_components(&state.deck);
    let (all_nodes, _) = extract_spice_signals_and_sources(&state.deck);
    let bode = is_bode_plot(&waveforms);
    let cursor_readout = if cursors_enabled {
        compute_cursor_readout(&waveforms, c1_frac, c2_frac)
    } else {
        None
    };

    // Interactive cursor, Bode phase, Zoom, Tuner, Probes & Export CSV controls bar
    let ui_cur_toggle = state.ui.clone();
    let ui_c1 = state.ui.clone();
    let ui_c2 = state.ui.clone();
    let ui_step_l = state.ui.clone();
    let ui_step_r = state.ui.clone();
    let ui_phase = state.ui.clone();
    let ui_zoom_in = state.ui.clone();
    let ui_zoom_out = state.ui.clone();
    let ui_zoom_fit = state.ui.clone();
    let ui_tuner = state.ui.clone();
    let ui_probes = state.ui.clone();
    let ui_csv = state.ui.clone();
    let can_export_csv = state.result.as_ref().is_some_and(|r| {
        r.waveforms.iter().any(|w| w.visible && !w.x.is_empty()) || !r.op_values.is_empty()
    });
    let export_result = state.result.clone();
    let export_source = state.source_schematic.clone();
    let export_analysis = state.analysis;
    let has_waveforms = waveforms.iter().any(|w| w.visible && !w.x.is_empty());
    let tuned_count = tuner_overrides.len();
    let tools_bar = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .px_2()
                        .py(px(2.0))
                        .cursor_pointer()
                        .bg(if cursors_enabled { theme.active() } else { theme.raise() })
                        .border_1()
                        .border_color(if cursors_enabled { theme.accent() } else { theme.line() })
                        .text_size(px(10.0))
                        .text_color(if cursors_enabled { theme.text() } else { theme.dim() })
                        .on_mouse_down(MouseButton::Left, move |_, window, _| {
                            let mut st = ui_cur_toggle.borrow_mut();
                            st.cursors_enabled = !st.cursors_enabled;
                            window.refresh();
                        })
                        .child("Cursors"),
                )
                .when(cursors_enabled, |d| {
                    d.child(
                        div()
                            .px_2()
                            .py(px(2.0))
                            .cursor_pointer()
                            .bg(if active_cursor == 0 { theme.active() } else { theme.raise() })
                            .border_1()
                            .border_color(theme.accent())
                            .text_size(px(10.0))
                            .text_color(theme.accent())
                            .on_mouse_down(MouseButton::Left, move |_, window, _| {
                                ui_c1.borrow_mut().active_cursor = 0;
                                window.refresh();
                            })
                            .child("C1"),
                    )
                    .child(
                        div()
                            .px_2()
                            .py(px(2.0))
                            .cursor_pointer()
                            .bg(if active_cursor == 1 { theme.active() } else { theme.raise() })
                            .border_1()
                            .border_color(theme.warn())
                            .text_size(px(10.0))
                            .text_color(theme.warn())
                            .on_mouse_down(MouseButton::Left, move |_, window, _| {
                                ui_c2.borrow_mut().active_cursor = 1;
                                window.refresh();
                            })
                            .child("C2"),
                    )
                    .child(
                        div()
                            .px_2()
                            .py(px(2.0))
                            .cursor_pointer()
                            .bg(theme.raise())
                            .border_1()
                            .border_color(theme.line())
                            .text_size(px(10.0))
                            .text_color(theme.dim())
                            .on_mouse_down(MouseButton::Left, move |_, window, _| {
                                let mut st = ui_step_l.borrow_mut();
                                if st.active_cursor == 1 {
                                    st.c2_frac = (st.c2_frac - 0.02 * (st.view_x1 - st.view_x0)).clamp(0.0, 1.0);
                                } else {
                                    st.c1_frac = (st.c1_frac - 0.02 * (st.view_x1 - st.view_x0)).clamp(0.0, 1.0);
                                }
                                window.refresh();
                            })
                            .child("<"),
                    )
                    .child(
                        div()
                            .px_2()
                            .py(px(2.0))
                            .cursor_pointer()
                            .bg(theme.raise())
                            .border_1()
                            .border_color(theme.line())
                            .text_size(px(10.0))
                            .text_color(theme.dim())
                            .on_mouse_down(MouseButton::Left, move |_, window, _| {
                                let mut st = ui_step_r.borrow_mut();
                                if st.active_cursor == 1 {
                                    st.c2_frac = (st.c2_frac + 0.02 * (st.view_x1 - st.view_x0)).clamp(0.0, 1.0);
                                } else {
                                    st.c1_frac = (st.c1_frac + 0.02 * (st.view_x1 - st.view_x0)).clamp(0.0, 1.0);
                                }
                                window.refresh();
                            })
                            .child(">"),
                    )
                })
                .when(bode, |d| {
                    d.child(
                        div()
                            .px_2()
                            .py(px(2.0))
                            .cursor_pointer()
                            .bg(if show_phase { theme.active() } else { theme.raise() })
                            .border_1()
                            .border_color(if show_phase { theme.accent() } else { theme.line() })
                            .text_size(px(10.0))
                            .text_color(if show_phase { theme.text() } else { theme.dim() })
                            .on_mouse_down(MouseButton::Left, move |_, window, _| {
                                let mut st = ui_phase.borrow_mut();
                                st.show_phase = !st.show_phase;
                                window.refresh();
                            })
                            .child(if show_phase { "Phase: On" } else { "Phase: Off" }),
                    )
                })
                .when(!tunables.is_empty(), |d| {
                    let lbl = if tuned_count > 0 {
                        format!("Tuner ({tuned_count})")
                    } else {
                        "Tuner".to_string()
                    };
                    d.child(
                        div()
                            .px_2()
                            .py(px(2.0))
                            .cursor_pointer()
                            .bg(if show_tuner { theme.active() } else { theme.raise() })
                            .border_1()
                            .border_color(if show_tuner || tuned_count > 0 { theme.accent() } else { theme.line() })
                            .text_size(px(10.0))
                            .text_color(if show_tuner { theme.text() } else { theme.dim() })
                            .on_mouse_down(MouseButton::Left, move |_, window, _| {
                                let mut st = ui_tuner.borrow_mut();
                                st.show_tuner = !st.show_tuner;
                                window.refresh();
                            })
                            .child(SharedString::from(lbl)),
                    )
                })
                .when(!all_nodes.is_empty(), |d| {
                    let lbl = if !custom_probes.is_empty() {
                        format!("Probes ({})", custom_probes.len())
                    } else {
                        "Probes".to_string()
                    };
                    d.child(
                        div()
                            .px_2()
                            .py(px(2.0))
                            .cursor_pointer()
                            .bg(if show_probes { theme.active() } else { theme.raise() })
                            .border_1()
                            .border_color(if show_probes || !custom_probes.is_empty() { theme.accent() } else { theme.line() })
                            .text_size(px(10.0))
                            .text_color(if show_probes { theme.text() } else { theme.dim() })
                            .on_mouse_down(MouseButton::Left, move |_, window, _| {
                                let mut st = ui_probes.borrow_mut();
                                st.show_probes = !st.show_probes;
                                window.refresh();
                            })
                            .child(SharedString::from(lbl)),
                    )
                })
                .when(has_waveforms, |d| {
                    d.child(
                        div()
                            .px(px(5.0))
                            .py(px(2.0))
                            .cursor_pointer()
                            .bg(theme.raise())
                            .border_1()
                            .border_color(theme.line())
                            .text_size(px(10.0))
                            .text_color(theme.dim())
                            .on_mouse_down(MouseButton::Left, move |_, window, _| {
                                let mut st = ui_zoom_in.borrow_mut();
                                let (nx0, nx1) = zoom_x_window(st.view_x0, st.view_x1, 0.5, 0.5);
                                st.view_x0 = nx0;
                                st.view_x1 = nx1;
                                window.refresh();
                            })
                            .child("+"),
                    )
                    .child(
                        div()
                            .px(px(5.0))
                            .py(px(2.0))
                            .cursor_pointer()
                            .bg(theme.raise())
                            .border_1()
                            .border_color(theme.line())
                            .text_size(px(10.0))
                            .text_color(theme.dim())
                            .on_mouse_down(MouseButton::Left, move |_, window, _| {
                                let mut st = ui_zoom_out.borrow_mut();
                                let (nx0, nx1) = zoom_x_window(st.view_x0, st.view_x1, 0.5, 2.0);
                                st.view_x0 = nx0;
                                st.view_x1 = nx1;
                                window.refresh();
                            })
                            .child("−"),
                    )
                    .when(is_zoomed, |d| {
                        d.child(
                            div()
                                .px_2()
                                .py(px(2.0))
                                .cursor_pointer()
                                .bg(theme.active())
                                .border_1()
                                .border_color(theme.accent())
                                .text_size(px(10.0))
                                .text_color(theme.text())
                                .on_mouse_down(MouseButton::Left, move |_, window, _| {
                                    let mut st = ui_zoom_fit.borrow_mut();
                                    st.view_x0 = 0.0;
                                    st.view_x1 = 1.0;
                                    window.refresh();
                                })
                                .child("Fit"),
                        )
                    })
                })
                .when(can_export_csv, |d| {
                    d.child(
                        div()
                            .px_2()
                            .py(px(2.0))
                            .cursor_pointer()
                            .bg(theme.raise())
                            .border_1()
                            .border_color(theme.line())
                            .text_size(px(10.0))
                            .text_color(theme.text())
                            .on_mouse_down(MouseButton::Left, move |_, window, _| {
                                if let Some(res) = export_result.as_ref() {
                                    let dir = export_source
                                        .as_deref()
                                        .and_then(|p| p.parent())
                                        .filter(|d| d.is_dir())
                                        .map(PathBuf::from)
                                        .unwrap_or_else(spice_temp_base);
                                    let stem = export_source
                                        .as_deref()
                                        .and_then(|p| p.file_stem())
                                        .and_then(|s| s.to_str())
                                        .unwrap_or("spice");
                                    let notice = match write_spice_csv(&dir, stem, export_analysis, res) {
                                        Ok(path) => {
                                            let name = path
                                                .file_name()
                                                .and_then(|n| n.to_str())
                                                .unwrap_or("spice.csv");
                                            (true, format!("Exported {name}"))
                                        }
                                        Err(e) => (false, e),
                                    };
                                    ui_csv.borrow_mut().export_notice = Some(notice);
                                    window.refresh();
                                }
                            })
                            .child("Export CSV"),
                    )
                }),
        )
        .child(
            div()
                .text_size(px(10.0))
                .text_color(theme.faint())
                .child("Wheel: zoom · Click: C1 · Right/Shift: C2"),
        );

    // Live Component Value Tuner panel
    let tuner_panel = if show_tuner && !tunables.is_empty() {
        let mut box_el = div()
            .id("spice-tuner-list")
            // It scrolls, so the column would squeeze it to nothing where room is short.
            .flex_none()
            .max_h(px(120.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(3.0))
            .px_2()
            .py_1()
            .bg(theme.bg())
            .border_1()
            .border_color(theme.line());
        for comp in &tunables {
            let cur = tuner_overrides
                .iter()
                .find(|(r, _)| r.eq_ignore_ascii_case(&comp.refdes))
                .map(|(_, v)| *v)
                .unwrap_or(comp.nominal);
            let is_tuned = (cur - comp.nominal).abs() / comp.nominal.max(1e-18) > 1e-4;
            let val_lbl = if is_tuned {
                format!(
                    "{}: {} {} (×{:.2})",
                    comp.refdes,
                    fmt_eng(cur),
                    comp.unit,
                    cur / comp.nominal
                )
            } else {
                format!("{}: {} {}", comp.refdes, fmt_eng(cur), comp.unit)
            };
            let mut row = div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(if is_tuned { theme.accent() } else { theme.text() })
                        .child(SharedString::from(val_lbl)),
                );
            let mut btns = div().flex().flex_row().gap_1();
            for (lbl, factor_opt) in [
                ("÷2", Some(0.5_f64)),
                ("-10%", Some(0.9)),
                ("Reset", None),
                ("+10%", Some(1.1)),
                ("×2", Some(2.0)),
            ] {
                let ui_btn = state.ui.clone();
                let cb_btn = on_action.clone();
                let refdes = comp.refdes.clone();
                let nominal = comp.nominal;
                btns = btns.child(
                    div()
                        .px(px(5.0))
                        .py(px(1.0))
                        .cursor_pointer()
                        .bg(theme.raise())
                        .border_1()
                        .border_color(theme.line())
                        .text_size(px(9.0))
                        .text_color(theme.dim())
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            {
                                let mut st = ui_btn.borrow_mut();
                                if let Some(factor) = factor_opt {
                                    let prev = st
                                        .tuner_overrides
                                        .iter()
                                        .find(|(r, _)| r.eq_ignore_ascii_case(&refdes))
                                        .map(|(_, v)| *v)
                                        .unwrap_or(nominal);
                                    let next = (prev * factor).max(1e-15);
                                    if let Some(slot) = st
                                        .tuner_overrides
                                        .iter_mut()
                                        .find(|(r, _)| r.eq_ignore_ascii_case(&refdes))
                                    {
                                        slot.1 = next;
                                    } else {
                                        st.tuner_overrides.push((refdes.clone(), next));
                                    }
                                } else {
                                    st.tuner_overrides
                                        .retain(|(r, _)| !r.eq_ignore_ascii_case(&refdes));
                                }
                            }
                            cb_btn(SpiceSimAction::RunSimulation, window, cx);
                        })
                        .child(lbl),
                );
            }
            row = row.child(btns);
            box_el = box_el.child(row);
        }
        Some(box_el)
    } else {
        None
    };

    // Interactive Schematic Node Probe Picker panel
    let probes_panel = if show_probes && !all_nodes.is_empty() {
        let active_set: Vec<String> = if !custom_probes.is_empty() {
            custom_probes.clone()
        } else {
            waveforms
                .iter()
                .filter_map(|w| {
                    let s = w.name.trim();
                    let inner = s
                        .strip_prefix("v(")
                        .or_else(|| s.strip_prefix("V("))
                        .and_then(|rest| rest.strip_suffix(')'))?;
                    Some(inner.to_string())
                })
                .collect()
        };
        let mut strip = div()
            .id("spice-probes-list")
            // It scrolls, so the column would squeeze it to nothing where room is short.
            .flex_none()
            .max_h(px(76.0))
            .overflow_y_scroll()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .bg(theme.bg())
            .border_1()
            .border_color(theme.line())
            .child(
                div()
                    .text_size(px(9.0))
                    .text_color(theme.faint())
                    .child("NODES:"),
            );
        for node in &all_nodes {
            let is_probed = active_set.iter().any(|n| n.eq_ignore_ascii_case(node));
            let ui_p = state.ui.clone();
            let cb_p = on_action.clone();
            let node_name = node.clone();
            let seed_active = active_set.clone();
            strip = strip.child(
                div()
                    .px(px(5.0))
                    .py(px(1.0))
                    .cursor_pointer()
                    .bg(if is_probed { theme.active() } else { theme.raise() })
                    .border_1()
                    .border_color(if is_probed { theme.accent() } else { theme.line() })
                    .text_size(px(9.0))
                    .text_color(if is_probed { theme.accent() } else { theme.dim() })
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        {
                            let mut st = ui_p.borrow_mut();
                            if st.custom_probes.is_empty() {
                                st.custom_probes = seed_active.clone();
                            }
                            if let Some(pos) = st
                                .custom_probes
                                .iter()
                                .position(|n| n.eq_ignore_ascii_case(&node_name))
                            {
                                if st.custom_probes.len() > 1 {
                                    st.custom_probes.remove(pos);
                                }
                            } else {
                                st.custom_probes.push(node_name.clone());
                            }
                        }
                        cb_p(SpiceSimAction::RunSimulation, window, cx);
                    })
                    .child(SharedString::from(format!("v({node})"))),
            );
        }
        Some(strip)
    } else {
        None
    };

    let mut legend = div().flex().flex_row().flex_wrap().items_center().gap_2();
    if waveforms.len() > 1 {
        let hidden_indices: Vec<usize> = waveforms
            .iter()
            .enumerate()
            .filter_map(|(i, w)| (!w.visible).then_some(i))
            .collect();
        let visible_indices: Vec<usize> = waveforms
            .iter()
            .enumerate()
            .filter_map(|(i, w)| w.visible.then_some(i))
            .collect();
        let cb_all = on_action.clone();
        let cb_none = on_action.clone();
        legend = legend
            .child(
                div()
                    .px_2()
                    .py(px(2.0))
                    .cursor_pointer()
                    .bg(theme.raise())
                    .border_1()
                    .border_color(theme.line())
                    .text_size(px(10.0))
                    .text_color(theme.dim())
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        for idx in &hidden_indices {
                            cb_all(SpiceSimAction::ToggleTrace(*idx), window, cx);
                        }
                    })
                    .child("All"),
            )
            .child(
                div()
                    .px_2()
                    .py(px(2.0))
                    .cursor_pointer()
                    .bg(theme.raise())
                    .border_1()
                    .border_color(theme.line())
                    .text_size(px(10.0))
                    .text_color(theme.dim())
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        for idx in &visible_indices {
                            cb_none(SpiceSimAction::ToggleTrace(*idx), window, cx);
                        }
                    })
                    .child("None"),
            );
    }
    for (idx, wf) in waveforms.iter().enumerate() {
        let cb = on_action.clone();
        let mark = if wf.visible { "✓" } else { "○" };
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
                .border_color(if wf.visible { rgb(wf.color) } else { theme.line() })
                .text_size(px(10.0))
                .text_color(if wf.visible { theme.text() } else { theme.faint() })
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cb(SpiceSimAction::ToggleTrace(idx), window, cx);
                })
                .child(div().w(px(8.0)).h(px(8.0)).bg(if wf.visible { rgb(wf.color) } else { theme.line() }))
                .child(SharedString::from(format!(
                    "{mark} {} ({} pts)",
                    wf.name,
                    wf.y.len()
                ))),
        );
    }

    let step = visible_x_bounds(&waveforms, view_x0, view_x1).map_or(f64::INFINITY, |(a, b, _)| (b - a) / 500.0);
    let axis_summary = waveform_range_summary(&waveforms, show_phase, view_x0, view_x1);
    let op_values = state
        .result
        .as_ref()
        .map(|r| r.op_values.clone())
        .unwrap_or_default();
    let title = match state
        .source_schematic
        .as_ref()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
    {
        Some(name) => format!("SPICE Simulator — {name}"),
        None => "SPICE Simulator (ngspice)".to_string(),
    };
    let running = state.running;
    let empty_hint = state.deck.trim().is_empty() && state.error.is_none() && !running;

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
                .h(px(540.0))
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
                                        .child(SharedString::from(title)),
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
                        .id("spice-sim-body")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .p_3()
                        .gap_2()
                        .child(tools_bar)
                        .when_some(tuner_panel, |el, p| el.child(p))
                        .when_some(probes_panel, |el, p| el.child(p))
                        .child(
                            div()
                                .flex_shrink_0()
                                .border_1()
                                .border_color(theme.line())
                                .child(render_waveform_plot(waveforms, state.ui.clone(), theme)),
                        )
                        .when_some(axis_summary, |el, summary| {
                            el.child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(theme.dim())
                                    .child(SharedString::from(summary)),
                            )
                        })
                        .when_some(cursor_readout, |el, cr| {
                            let inv_str = match cr.inv_dx {
                                Some(inv) if cr.is_bode => format!("   1/|Δf|: {} s", fmt_eng(inv)),
                                Some(inv) => format!("   1/|ΔX|: {} Hz", fmt_eng(inv)),
                                None => String::new(),
                            };
                            let x_unit = if cr.is_bode { " Hz" } else { "" };
                            let header = format!(
                                "C1: {}{x_unit}   C2: {}{x_unit}   ΔX: {}{x_unit}{inv_str}",
                                fmt_eng_to(cr.x1, step),
                                fmt_eng_to(cr.x2, step),
                                fmt_eng_to(cr.dx, step),
                            );
                            let mut box_el = div()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .px_2()
                                .py_1()
                                .bg(theme.bg())
                                .border_1()
                                .border_color(theme.line())
                                .child(
                                    div()
                                        .text_size(px(10.0))
                                        .text_color(theme.text())
                                        .child(SharedString::from(header)),
                                );
                            for sig in &cr.signals {
                                let line = if cr.is_bode {
                                    if let (Some(p1), Some(p2), Some(dp)) = (sig.phase1_deg, sig.phase2_deg, sig.dphase_deg) {
                                        format!(
                                            "{}: {:.2} dB → {:.2} dB (Δ {:+.2} dB)  |  φ {:.1}° → {:.1}° (Δ {:+.1}°)",
                                            sig.name, sig.y1, sig.y2, sig.dy, p1, p2, dp
                                        )
                                    } else {
                                        format!("{}: {:.2} dB → {:.2} dB (Δ {:+.2} dB)", sig.name, sig.y1, sig.y2, sig.dy)
                                    }
                                } else {
                                    format!(
                                        "{}: Y1={}   Y2={}   ΔY={}",
                                        sig.name,
                                        fmt_eng(sig.y1),
                                        fmt_eng(sig.y2),
                                        fmt_eng(sig.dy)
                                    )
                                };
                                box_el = box_el.child(
                                    div()
                                        .text_size(px(10.0))
                                        .text_color(rgb(sig.color))
                                        .child(SharedString::from(line)),
                                );
                            }
                            el.child(box_el)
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
                        .when(empty_hint, |el| {
                            el.child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(theme.dim())
                                    .child("Click Run Simulation to export and simulate the active schematic."),
                            )
                        })
                        .when_some(export_notice, |el, (ok, msg)| {
                            let col = if ok { theme.ok() } else { theme.danger() };
                            el.child(
                                div()
                                    .px_2()
                                    .py_1()
                                    .bg(theme.bg())
                                    .border_1()
                                    .border_color(col)
                                    .text_size(px(10.0))
                                    .text_color(col)
                                    .child(SharedString::from(msg)),
                            )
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
                                .text_color(match state.probe {
                                    SpiceProbe::Ready => theme.ok(),
                                    SpiceProbe::Unavailable => theme.warn(),
                                    _ => theme.dim(),
                                })
                                .child(match state.probe {
                                    SpiceProbe::Ready => "ngspice ready",
                                    SpiceProbe::Unavailable => {
                                        "ngspice not found — install ngspice or set KICAD_NGSPICE"
                                    }
                                    _ => "Checking ngspice…",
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
                                    if !running {
                                        cb_run(SpiceSimAction::RunSimulation, window, cx);
                                    }
                                })
                                .child(icon(Icon::Play).size(px(13.0)).text_color(theme.on_accent()))
                                .child(if running { "Running…" } else { "Run Simulation" }),
                        ),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn ngspice_check_starts_only_on_first_open() {
        for ready in [true, false] {
            let mut sim = SpiceSimState::default();
            assert_eq!(sim.probe, SpiceProbe::Idle);
            assert!(sim.open());
            assert_eq!(sim.probe, SpiceProbe::Checking);
            sim.is_open = false;
            assert!(!sim.open());
            sim.is_open = false;
            sim.checked(ready);
            assert!(!sim.is_open);
            assert!(!sim.open());
            assert_eq!(sim.probe, if ready { SpiceProbe::Ready } else { SpiceProbe::Unavailable });
        }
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
        assert!(waveform_range_summary(&tran.waveforms, true, 0.0, 1.0).is_some());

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

    #[test]
    fn spice_state_default_does_not_seed_demo_deck() {
        let mut sim = SpiceSimState::default();
        assert!(sim.deck.is_empty());
        assert!(sim.source_schematic.is_none());
        assert!(!sim.running);
        sim.set_analysis(SpiceAnalysis::DcSweep);
        assert!(sim.deck.is_empty());
        assert!(run_ngspice(&sim.deck).is_err());
    }

    #[test]
    fn apply_analysis_preserves_subckt_ends_options_and_uses_real_nodes_and_source() {
        let deck = "\
* Real amplifier schematic
.options reltol=1e-4
.subckt opamp_stage inp inn outp
Rint inp outp 10k
.ends opamp_stage
Vbias vdd 0 DC 5
Vin sig_in 0 AC 1 SIN(0 1 1k)
X1 sig_in 0 sig_out opamp_stage
Rload sig_out 0 1k
.end
";
        let dc = apply_analysis_to_deck(deck, SpiceAnalysis::DcSweep);
        assert!(dc.contains(".options reltol=1e-4"), "must keep .options:\n{dc}");
        assert!(dc.contains(".subckt opamp_stage inp inn outp"), "must keep .subckt:\n{dc}");
        assert!(dc.contains(".ends opamp_stage"), "must keep .ends:\n{dc}");
        assert!(dc.contains(".dc Vbias 0 3.3 0.1"), "must sweep real source Vbias:\n{dc}");
        assert!(!dc.contains("V1"), "must not invent V1:\n{dc}");
        assert!(dc.contains("v(vdd)"), "must print real node vdd:\n{dc}");
        assert!(dc.contains("v(sig_in)"), "must print real node sig_in:\n{dc}");
        assert!(dc.contains("v(sig_out)"), "must print real node sig_out:\n{dc}");
        assert!(!dc.contains("v(inp)"), "must not leak subckt internal nodes:\n{dc}");
        assert!(!dc.contains("v(in)"), "must not hardcode demo node in:\n{dc}");

        // AC sweep prefers non-source-driven output node sig_out
        let ac = apply_analysis_to_deck(deck, SpiceAnalysis::AcSweep);
        assert!(ac.contains(".print ac v(sig_out)"), "AC should probe non-driven sig_out:\n{ac}");

        // Passive-only circuit must not invent V1 for DC sweep
        let passive = "* Passive\nR1 n_a n_b 1k\nR2 n_b 0 1k\n.end\n";
        let passive_dc = apply_analysis_to_deck(passive, SpiceAnalysis::DcSweep);
        assert!(!passive_dc.contains(".dc V1"), "must not fabricate V1:\n{passive_dc}");
        assert!(run_ngspice(&passive_dc).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn export_schematic_spice_deck_overlays_unsaved_sheets_without_touching_disk() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::Builder::new()
            .prefix("kicad-spice-test-")
            .tempdir_in(spice_temp_base())
            .unwrap();
        let root_sch = dir.path().join("amp.kicad_sch");
        let saved_body = "(kicad_sch (version 20231120) (text \"SAVED_VALUE\"))\n";
        let unsaved_body = "(kicad_sch (version 20231120) (text \"UNSAVED_LIVE_VALUE\"))\n";
        std::fs::write(&root_sch, saved_body).unwrap();

        // Stand-in CLI that checks --format spice and echoes the input schematic marker into -o
        let cli = dir.path().join("fake-blood-kicad-cli.sh");
        let script = r#"#!/bin/sh
out=""
fmt=""
in_file=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    -o) out="$2"; shift 2 ;;
    --format) fmt="$2"; shift 2 ;;
    *) in_file="$1"; shift ;;
  esac
done
if [ "$fmt" != "spice" ]; then
  echo "unexpected format: $fmt" >&2
  exit 2
fi
if grep -q "UNSAVED_LIVE_VALUE" "$in_file"; then
  in_dir="$(dirname "$in_file")"
  printf '* Exported live\n.include "%s/models/amp.lib"\nVsrc a 0 3.3\nR1 a b 1k\nR2 b 0 1k\n.end\n' "$in_dir" > "$out"
else
  printf '* Exported saved\nVsrc a 0 1.0\nR1 a b 1k\nR2 b 0 1k\n.end\n' > "$out"
fi
"#;
        std::fs::write(&cli, script).unwrap();
        let mut perms = std::fs::metadata(&cli).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&cli, perms).unwrap();

        let live_deck = export_schematic_spice_deck(
            &root_sch,
            &[(root_sch.clone(), unsaved_body.to_string())],
            Some(&cli),
        )
        .unwrap();
        assert!(live_deck.contains("Exported live"), "expected staged unsaved text: {live_deck}");
        let expected_inc = format!("{}/models/amp.lib", dir.path().display());
        assert!(
            live_deck.contains(&expected_inc),
            "staged .include must resolve back to real project dir {expected_inc}:\n{live_deck}"
        );
        assert!(
            !live_deck.contains("kicad-spice-export-"),
            "must not leave temp staging path in .include:\n{live_deck}"
        );
        assert_eq!(
            std::fs::read_to_string(&root_sch).unwrap(),
            saved_body,
            "staging must never modify the schematic on disk"
        );
    }

    #[test]
    fn extract_signals_handles_f_h_w_k_and_x_params_cleanly() {
        let deck = "\
* Controlled sources, mutual inductance, and X params:
Vsense in 0 1
R1 in 0 1k
F1 out 0 Vsense 2
R2 out 0 1k
H1 h_out 0 Vsense 3
W1 sw_a sw_b Vsense sw_mod
K1 Lpri Lsec 0.99
X1 x_in x_out my_sub params: gain=2 offset=0.1
.end
";
        let (nodes, v_sources) = extract_spice_signals_and_sources(deck);
        assert_eq!(v_sources, vec!["Vsense".to_string()]);
        for expected in ["in", "out", "h_out", "sw_a", "sw_b", "x_in", "x_out"] {
            assert!(nodes.iter().any(|n| n == expected), "missing node {expected} in {nodes:?}");
        }
        for forbidden in ["Vsense", "2", "3", "sw_mod", "Lpri", "Lsec", "0.99", "my_sub", "params:"] {
            assert!(
                !nodes.iter().any(|n| n.eq_ignore_ascii_case(forbidden)),
                "non-node token {forbidden} leaked into {nodes:?}"
            );
        }

        if Command::new("ngspice").arg("--version").output().is_ok() {
            let f_deck = "* CCCS\nVsense in 0 1\nR1 in 0 1k\nF1 out 0 Vsense 2\nR2 out 0 1k\n.end\n";
            let tran = apply_analysis_to_deck(f_deck, SpiceAnalysis::Transient);
            assert!(!tran.contains("v(Vsense)"), "must not print v(Vsense):\n{tran}");
            let res = run_ngspice(&tran).unwrap();
            assert_eq!(res.waveforms.len(), 2, "expected v(in) and v(out) table");
            assert!(res.waveforms[0].x.len() > 10);
        }
    }

    #[cfg(unix)]
    #[test]
    fn export_schematic_spice_deck_preserves_unsaved_sibling_sheets_in_both_orders() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::Builder::new()
            .prefix("kicad-spice-siblings-")
            .tempdir_in(spice_temp_base())
            .unwrap();
        let sub = dir.path().join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        let root_sch = dir.path().join("top.kicad_sch");
        let a_sch = sub.join("a.kicad_sch");
        let b_sch = sub.join("b.kicad_sch");
        std::fs::write(&root_sch, "(kicad_sch)\n").unwrap();
        std::fs::write(&a_sch, "DISK_A\n").unwrap();
        std::fs::write(&b_sch, "DISK_B\n").unwrap();

        let cli = dir.path().join("fake-cli-siblings.sh");
        let script = r#"#!/bin/sh
out=""
in_file=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    -o) out="$2"; shift 2 ;;
    --format) shift 2 ;;
    *) in_file="$1"; shift ;;
  esac
done
in_dir="$(dirname "$in_file")"
a_txt="$(cat "$in_dir/sub/a.kicad_sch" 2>/dev/null || true)"
b_txt="$(cat "$in_dir/sub/b.kicad_sch" 2>/dev/null || true)"
printf '* %s | %s\nV1 in 0 1\nR1 in 0 1k\n.end\n' "$a_txt" "$b_txt" > "$out"
"#;
        std::fs::write(&cli, script).unwrap();
        let mut perms = std::fs::metadata(&cli).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&cli, perms).unwrap();

        let pair_ab = vec![
            (a_sch.clone(), "LIVE_A".to_string()),
            (b_sch.clone(), "LIVE_B".to_string()),
        ];
        let pair_ba = vec![
            (b_sch.clone(), "LIVE_B".to_string()),
            (a_sch.clone(), "LIVE_A".to_string()),
        ];
        for unsaved in [pair_ab, pair_ba] {
            let deck = export_schematic_spice_deck(&root_sch, &unsaved, Some(&cli)).unwrap();
            assert!(
                deck.contains("LIVE_A") && deck.contains("LIVE_B"),
                "both sibling unsaved markers must survive staging: {deck}"
            );
        }

        // Dirty root alone must still preserve saved sub/a.kicad_sch and sub/b.kicad_sch
        let root_only = vec![(root_sch.clone(), "(kicad_sch (root_dirty))\n".to_string())];
        let deck = export_schematic_spice_deck(&root_sch, &root_only, Some(&cli)).unwrap();
        assert!(
            deck.contains("DISK_A") && deck.contains("DISK_B"),
            "saved sub-sheets must be copied recursively when only root is dirty: {deck}"
        );
    }

    #[test]
    fn prepare_schematic_deck_preserves_original_analysis_across_reruns() {
        let with_print = "* Custom tran\nV1 in 0 3.3\nR1 in out 1k\nC1 out 0 1u\n.tran 1u 20m\n.print tran v(out)\n.end\n";
        let (mode1, deck1) = prepare_schematic_deck(with_print, None, SpiceAnalysis::OperatingPoint);
        assert_eq!(mode1, SpiceAnalysis::Transient);
        assert_eq!(deck1, with_print, "must preserve .tran 1u 20m and .print tran v(out)");

        let no_print = "* Custom tran without print\nV1 in 0 3.3\nR1 in out 1k\nC1 out 0 1u\n.tran 1u 20m\n.end\n";
        let (mode2, deck2) = prepare_schematic_deck(no_print, None, SpiceAnalysis::OperatingPoint);
        assert_eq!(mode2, SpiceAnalysis::Transient);
        assert!(deck2.contains(".tran 1u 20m"), "must keep original .tran 1u 20m:\n{deck2}");
        assert!(!deck2.contains(".tran 10u 1m"), "must not overwrite with default tran:\n{deck2}");
        assert!(deck2.contains(".print tran v(in) v(out)"), "must append missing .print:\n{deck2}");

        // Explicit mode override switches analysis as requested
        let (mode3, deck3) = prepare_schematic_deck(with_print, Some(SpiceAnalysis::DcSweep), SpiceAnalysis::Transient);
        assert_eq!(mode3, SpiceAnalysis::DcSweep);
        assert!(deck3.contains(".dc V1 0 3.3 0.1"), "explicit override must apply:\n{deck3}");
    }

    #[cfg(unix)]
    #[test]
    fn export_schematic_spice_deck_avoids_self_copy_when_schematic_is_in_temp_base() {
        use std::os::unix::fs::PermissionsExt;

        let shared_dir = tempfile::Builder::new()
            .prefix("kicad-spice-selfcopy-")
            .tempdir_in(spice_temp_base())
            .unwrap();
        let root_sch = shared_dir.path().join("scratch.kicad_sch");
        std::fs::write(&root_sch, "DISK_SCRATCH\n").unwrap();

        let cli = shared_dir.path().join("fake-cli-selfcopy.sh");
        let script = r#"#!/bin/sh
out=""
in_file=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    -o) out="$2"; shift 2 ;;
    --format) shift 2 ;;
    *) in_file="$1"; shift ;;
  esac
done
printf '* %s\nV1 in 0 1\nR1 in 0 1k\n.end\n' "$(cat "$in_file")" > "$out"
"#;
        std::fs::write(&cli, script).unwrap();
        let mut perms = std::fs::metadata(&cli).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&cli, perms).unwrap();

        // temp_base == root_sch.parent(): without excluding tmp.path(), recursive copy would
        // recurse into kicad-spice-export-*/work forever.
        let deck = export_schematic_spice_deck_in(
            &root_sch,
            &[(root_sch.clone(), "LIVE_SCRATCH".to_string())],
            Some(&cli),
            shared_dir.path(),
        )
        .unwrap();
        assert!(deck.contains("LIVE_SCRATCH"), "expected live scratch marker: {deck}");
    }

    #[test]
    fn find_ngspice_honors_override_app_bundle_and_windows_console_priority() {
        let tmp = tempfile::Builder::new()
            .prefix("kicad-ngspice-lookup-")
            .tempdir_in(spice_temp_base())
            .unwrap();
        let app_dir = tmp.path().join("App.app/Contents/MacOS");
        let mac_res = tmp.path().join("App.app/Contents/Resources/ngspice/bin");
        let path_dir = tmp.path().join("sysbin");
        std::fs::create_dir_all(&app_dir).unwrap();
        std::fs::create_dir_all(&mac_res).unwrap();
        std::fs::create_dir_all(&path_dir).unwrap();

        let fake_exe = app_dir.join("kicad-blood");
        let mac_ngspice = mac_res.join("ngspice");
        let path_ngspice = path_dir.join("ngspice");
        let custom_ngspice = tmp.path().join("custom-ngspice");
        std::fs::write(&mac_ngspice, "").unwrap();
        std::fs::write(&path_ngspice, "").unwrap();
        std::fs::write(&custom_ngspice, "").unwrap();

        // 1. KICAD_NGSPICE wins over bundle and PATH
        assert_eq!(
            find_ngspice_with(Some(&custom_ngspice), Some(&fake_exe), &[path_dir.clone()], &[], false)
                .unwrap(),
            custom_ngspice
        );

        // 2. Missing KICAD_NGSPICE refuses fallback instead of silently picking another binary
        let missing = tmp.path().join("does-not-exist");
        let err = find_ngspice_with(Some(&missing), Some(&fake_exe), &[path_dir.clone()], &[], false)
            .unwrap_err();
        assert!(err.contains("KICAD_NGSPICE"), "expected KICAD_NGSPICE guidance: {err}");

        // 3. macOS app-relative ../Resources/ngspice/bin/ngspice beats PATH
        assert_eq!(
            find_ngspice_with(None, Some(&fake_exe), &[path_dir.clone()], &[], false).unwrap(),
            mac_ngspice
        );

        // 4. Windows prefers ngspice_con.exe over ngspice.exe
        let win_bin = tmp.path().join("winapp/ngspice/bin");
        std::fs::create_dir_all(&win_bin).unwrap();
        let win_exe = tmp.path().join("winapp/kicad-blood.exe");
        let win_gui = win_bin.join("ngspice.exe");
        let win_con = win_bin.join("ngspice_con.exe");
        std::fs::write(&win_gui, "").unwrap();
        std::fs::write(&win_con, "").unwrap();
        assert_eq!(
            find_ngspice_with(None, Some(&win_exe), &[], &[], true).unwrap(),
            win_con
        );
    }

    #[test]
    fn parse_ngspice_ac_multi_table_extracts_magnitude_and_phase_and_cursors() {
        // Real ngspice -b `.print ac v(out) v(in)` format: whitespace after comma + separate tables per signal.
        let sample = "\
Index   frequency       v(out)
--------------------------------------------------------------------------------
0\t1.000000e+02\t9.900990e-01,\t-9.900990e-02
1\t1.000000e+03\t5.000000e-01,\t-5.000000e-01
2\t1.000000e+04\t9.900990e-03,\t-9.900990e-02
\x0c
Index   frequency       v(in)
--------------------------------------------------------------------------------
0\t1.000000e+02\t1.000000e+00,\t0.000000e+00
1\t1.000000e+03\t1.000000e+00,\t0.000000e+00
2\t1.000000e+04\t1.000000e+00,\t0.000000e+00
";
        let res = parse_ngspice_output(sample);
        assert_eq!(res.waveforms.len(), 2, "must create separate waveforms for v(out) and v(in)");
        assert_eq!(res.waveforms[0].name, "v(out)");
        assert_eq!(res.waveforms[1].name, "v(in)");
        assert!(res.waveforms[0].is_complex());
        assert!(is_bode_plot(&res.waveforms));

        // At 1 kHz: v(out) = 0.5 - j0.5 -> |v| = 1/sqrt(2) (-3.0103 dB), phase = -45 deg.
        let mag_1k = res.waveforms[0].y[1];
        assert!((SpiceWaveform::mag_db(mag_1k) - (-3.0103)).abs() < 1e-3);
        assert!((res.waveforms[0].phase_deg[1] - (-45.0)).abs() < 1e-6);
        assert!((res.waveforms[1].y[1] - 1.0).abs() < 1e-9);

        // Log-frequency cursor at frac=0.5 between 100 Hz and 10 kHz lands on 1 kHz exactly.
        let cr = compute_cursor_readout(&res.waveforms, 0.0, 0.5).unwrap();
        assert!(cr.is_bode);
        assert!((cr.x1 - 100.0).abs() < 1e-6);
        assert!((cr.x2 - 1000.0).abs() < 1e-4);
        assert!((cr.dx - 900.0).abs() < 1e-4);
        assert!((cr.inv_dx.unwrap() - (1.0 / 900.0)).abs() < 1e-9);
        assert_eq!(cr.signals.len(), 2);
        assert!((cr.signals[0].y2 - (-3.0103)).abs() < 1e-3);
        assert!((cr.signals[0].phase2_deg.unwrap() - (-45.0)).abs() < 1e-4);

        // Hiding v(out) leaves only v(in) in cursor readout.
        let mut hidden = res.waveforms.clone();
        hidden[0].visible = false;
        let cr_vis = compute_cursor_readout(&hidden, 0.0, 0.5).unwrap();
        assert_eq!(cr_vis.signals.len(), 1);
        assert_eq!(cr_vis.signals[0].name, "v(in)");
    }

    #[test]
    fn live_ngspice_rc_lowpass_ac_bode_matches_fc_1khz() {
        if find_ngspice().is_err() {
            return;
        }
        // 1 kOhm + 159.15494 nF => fc = 1 / (2*pi*R*C) = 1.000 kHz (-3.01 dB, -45 deg).
        let deck = "\
RC Lowpass AC Test
V1 in 0 DC 0 AC 1
R1 in out 1k
C1 out 0 159.15494n
.ac dec 10 10 100k
.print ac v(out) v(in)
.end
";
        let res = run_ngspice(deck).expect("live ngspice AC sweep should succeed");
        assert_eq!(res.waveforms.len(), 2);
        assert!(is_bode_plot(&res.waveforms));
        // Midpoint in log10(10..100k) is 1000 Hz (frac = 0.5).
        let cr = compute_cursor_readout(&res.waveforms, 0.0, 0.5).unwrap();
        assert!((cr.x2 - 1000.0).abs() < 1.0, "expected 1 kHz, got {}", cr.x2);
        let out_sig = cr.signals.iter().find(|s| s.name == "v(out)").unwrap();
        assert!((out_sig.y2 - (-3.0103)).abs() < 0.05, "expected -3.01 dB, got {}", out_sig.y2);
        assert!(
            (out_sig.phase2_deg.unwrap() - (-45.0)).abs() < 0.5,
            "expected -45 deg, got {:?}",
            out_sig.phase2_deg
        );
    }

    #[test]
    fn bode_cursor_interpolates_in_log_freq_db_and_shortest_arc_phase() {
        // 1-point-per-decade AC sweep: 1 kHz (-3.01017 dB) to 10 kHz (-20.0429 dB).
        // Halfway in log10(f) is 3162.28 Hz (frac=0.75 over 100..10k), where the drawn segment
        // is at the dB midpoint (-11.5265 dB) rather than linear-freq/linear-mag interpolation (-5.02 dB).
        let wf = SpiceWaveform {
            name: "v(out)".into(),
            x_label: "frequency".into(),
            x: vec![100.0, 1000.0, 10000.0],
            y: vec![
                10.0_f64.powf(-0.0432 / 20.0),
                10.0_f64.powf(-3.01017 / 20.0),
                10.0_f64.powf(-20.0429 / 20.0),
            ],
            phase_deg: vec![-5.7, 179.0, -179.0],
            color: 0x00ff00,
            visible: true,
        };
        let cr = compute_cursor_readout(&[wf], 0.5, 0.75).unwrap();
        assert!((cr.x2 - 3162.27766).abs() < 0.05, "x2={}", cr.x2);
        let sig = &cr.signals[0];
        let want_db = 0.5 * (-3.01017 + -20.0429);
        assert!(
            (sig.y2 - want_db).abs() < 1e-4,
            "expected display-space dB midpoint {want_db}, got {}",
            sig.y2
        );
        // Phase +179° -> -179° midpoint must stay at ±180°, never interpolating through 0°.
        let p2 = sig.phase2_deg.unwrap();
        assert!(p2.abs() > 179.9, "expected ±180° across wrap, got {p2}");
    }

    #[test]
    fn spice_tuner_and_node_probes_shift_rc_cutoff_live_in_ngspice() {
        assert!((parse_spice_value("1k").unwrap() - 1_000.0).abs() < 1e-9);
        assert!((parse_spice_value("1.5meg").unwrap() - 1_500_000.0).abs() < 1e-6);
        assert!((parse_spice_value("159.15n").unwrap() - 159.15e-9).abs() < 1e-15);
        assert!((parse_spice_value("4.7uF").unwrap() - 4.7e-6).abs() < 1e-12);
        assert!((parse_spice_value("10m").unwrap() - 0.01).abs() < 1e-12);
        assert!(parse_spice_value("{RVAL}").is_none());

        let deck = "\
RC Tuner Test
V1 in 0 DC 0 AC 1
R1 in out 1k
C1 out 0 159.15494n
.subckt dummy a b
R1 a b 50
.ends
.ac dec 10 10 100k
.print ac v(out)
.end
";
        let tunables = extract_tunable_components(deck);
        assert_eq!(tunables.len(), 2, "must skip .subckt R1 and find top-level R1, C1");
        assert_eq!(tunables[0].refdes, "R1");
        assert_eq!(tunables[1].refdes, "C1");

        // Double R1 -> 2k (shifts fc from 1 kHz down to 500 Hz) and add v(in) probe.
        let tuned = apply_tuner_and_probes(
            deck,
            SpiceAnalysis::AcSweep,
            &[("R1".into(), 2_000.0)],
            &["out".into(), "in".into()],
        );
        assert!(tuned.contains("R1 in out 2.0000k"));
        assert!(tuned.contains("R1 a b 50"), ".subckt body must stay untouched");
        assert!(tuned.contains(".print ac v(out) v(in)"));

        if find_ngspice().is_ok() {
            let res = run_ngspice(&tuned).expect("live ngspice tuned AC sweep");
            assert_eq!(res.waveforms.len(), 2);
            // At f = 500 Hz (log10(500) over [10..100k] -> frac = (2.69897 - 1.0)/4.0 = 0.42474)
            let frac_500 = (500.0_f64.log10() - 1.0) / 4.0;
            let cr = compute_cursor_readout(&res.waveforms, 0.0, frac_500).unwrap();
            let out_sig = cr.signals.iter().find(|s| s.name == "v(out)").unwrap();
            assert!(
                (out_sig.y2 - (-3.0103)).abs() < 0.08,
                "expected -3.01 dB at 500 Hz after doubling R1, got {}",
                out_sig.y2
            );
        }

        // Regression: replaced `.print ac` drops its `+` continuations while keeping `.print tran` intact.
        let cont_deck = "\
Multi-Print Continuation Test
V1 in 0 DC 0 AC 1
R1 in out 1k
C1 out 0 159.15494n
.ac dec 5 100 10k
.print ac v(out)
+ v(in)
.print tran v(in) v(out)
.end
";
        let pruned = apply_tuner_and_probes(
            cont_deck,
            SpiceAnalysis::AcSweep,
            &[],
            &["out".into()],
        );
        assert!(pruned.contains(".print ac v(out)\n"));
        assert!(!pruned.contains("+ v(in)"), "stale continuation must be dropped: {pruned}");
        assert!(
            pruned.contains(".print tran v(in) v(out)"),
            "other analysis .print card must stay intact: {pruned}"
        );
        if find_ngspice().is_ok() {
            let only_out = run_ngspice(&pruned).expect("ngspice with single pruned probe");
            assert_eq!(only_out.waveforms.len(), 1, "expected only v(out) table");
            assert_eq!(only_out.waveforms[0].name, "v(out)");
        }
    }

    #[test]
    fn spice_csv_export_handles_ac_bode_tran_op_and_non_clobbering_save() {
        // 1. AC Bode CSV exports frequency + mag_db + phase_deg columns for visible waveforms only.
        let ac_res = SpiceRunResult {
            waveforms: vec![
                SpiceWaveform {
                    name: "v(out)".into(),
                    x_label: "frequency".into(),
                    x: vec![100.0, 1000.0],
                    y: vec![1.0, std::f64::consts::FRAC_1_SQRT_2],
                    phase_deg: vec![0.0, -45.0],
                    color: 0x58a6ff,
                    visible: true,
                },
                SpiceWaveform {
                    name: "v(hidden)".into(),
                    x_label: "frequency".into(),
                    x: vec![100.0, 1000.0],
                    y: vec![1.0, 1.0],
                    phase_deg: vec![0.0, 0.0],
                    color: 0xf0883e,
                    visible: false,
                },
            ],
            op_values: vec![],
            raw_log: String::new(),
        };
        let csv = format_spice_csv(&ac_res).unwrap();
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], "frequency,v(out)_mag_db,v(out)_phase_deg");
        assert!(lines[1].contains("0.000000,0.0000"));
        assert!(lines[2].contains("-3.010300,-45.0000"));

        // 2. Non-clobbering save creates `_spice_ac.csv` then `_spice_ac_2.csv`.
        let tmp = tempfile::tempdir().unwrap();
        let p1 = write_spice_csv(tmp.path(), "sallen_key", SpiceAnalysis::AcSweep, &ac_res).unwrap();
        let p2 = write_spice_csv(tmp.path(), "sallen_key", SpiceAnalysis::AcSweep, &ac_res).unwrap();
        assert_eq!(p1.file_name().unwrap(), "sallen_key_spice_ac.csv");
        assert_eq!(p2.file_name().unwrap(), "sallen_key_spice_ac_2.csv");
        assert_eq!(std::fs::read_to_string(&p1).unwrap(), csv);

        // 3. Operating-point fallback exports `node,value` CSV.
        let op_res = SpiceRunResult {
            waveforms: vec![],
            op_values: vec![("v(in)".into(), 5.0), ("v(out)".into(), 2.5)],
            raw_log: String::new(),
        };
        let op_csv = format_spice_csv(&op_res).unwrap();
        assert!(op_csv.starts_with("node,value\n"));
        assert!(op_csv.contains("v(in),5.000000000000e0\n"));

        // 4. Empty result errors cleanly.
        assert!(format_spice_csv(&SpiceRunResult::default()).is_err());
    }

    #[test]
    fn spice_csv_merged_grids_leave_gaps_and_follow_sweep_direction() {
        let trace = |name: &str, x, y, phase_deg| SpiceWaveform {
            name: name.into(), x_label: "x".into(), x, y, phase_deg, visible: true, color: 0,
        };
        let mut run = SpiceRunResult {
            waveforms: vec![
                trace("a", vec![3., 1.], vec![6., 2.], vec![]),
                trace("b", vec![2., 0.], vec![2., 0.], vec![]),
            ],
            ..Default::default()
        };
        let csv = format_spice_csv(&run).unwrap();
        assert_eq!(csv.lines().collect::<Vec<_>>(), [
            "x,a,b",
            "3.000000000000e0,6.000000000000e0,",
            "2.000000000000e0,4.000000000000e0,2.000000000000e0",
            "1.000000000000e0,2.000000000000e0,1.000000000000e0",
            "0.000000000000e0,,0.000000000000e0",
        ]);
        run.waveforms = vec![
            trace("a", vec![100., 1.], vec![10., 1.], vec![90., 0.]),
            trace("b", vec![10.], vec![1.], vec![30.]),
        ];
        let csv = format_spice_csv(&run).unwrap();
        assert_eq!(csv.lines().skip(1).collect::<Vec<_>>(), [
            "1.000000000000e2,20.000000,90.0000,,",
            "1.000000000000e1,10.000000,45.0000,0.000000,30.0000",
            "1.000000000000e0,0.000000,0.0000,,",
        ]);
    }

    #[test]
    fn spice_plot_x_zoom_keeps_anchor_fixed_and_aligns_cursors() {
        // Zooming in by 0.5x around anchor=0.25 keeps display coordinate u=0.25 fixed.
        let (x0, x1) = zoom_x_window(0.0, 1.0, 0.25, 0.5);
        assert!((x0 - 0.125).abs() < 1e-12);
        assert!((x1 - 0.625).abs() < 1e-12);
        assert!(((x0 + 0.25 * (x1 - x0)) - 0.25).abs() < 1e-12);

        // Zooming out past full range clamps cleanly back to 0.0..1.0.
        let (f0, f1) = zoom_x_window(x0, x1, 0.5, 10.0);
        assert_eq!((f0, f1), (0.0, 1.0));

        // On a 2-decade AC Bode plot (100 Hz .. 10 kHz), zooming to [0.5, 1.0] focuses on 1 kHz .. 10 kHz,
        // and cursor at frac=0.5 lands at sqrt(1k * 10k) = 3162.28 Hz with exact log-dB midpoint.
        let wf = SpiceWaveform {
            name: "v(out)".into(),
            x_label: "frequency".into(),
            x: vec![100.0, 1000.0, 10000.0],
            y: vec![1.0, 10.0_f64.powf(-3.0 / 20.0), 10.0_f64.powf(-20.0 / 20.0)],
            phase_deg: vec![-5.0, -45.0, -84.0],
            color: 0x58a6ff,
            visible: true,
        };
        let (vmin, vmax, is_bode) = visible_x_bounds(&[wf.clone()], 0.5, 1.0).unwrap();
        assert!(is_bode);
        assert!((vmin - 1000.0).abs() < 1e-6);
        assert!((vmax - 10000.0).abs() < 1e-6);

        let cr = compute_cursor_readout(&[wf], from_view(0.0, 0.5, 1.0), from_view(0.5, 0.5, 1.0)).unwrap();
        assert!((cr.x1 - 1000.0).abs() < 1e-6);
        assert!((cr.x2 - 3162.27766).abs() < 1e-2);
        assert!((cr.signals[0].y1 - (-3.0)).abs() < 1e-4);
        assert!((cr.signals[0].y2 - (-11.5)).abs() < 1e-4);
    }

    #[test]
    fn spice_cursors_stay_where_they_are_while_the_plot_is_zoomed() {
        let (x0, x1) = zoom_x_window(0.0, 1.0, 0.25, 0.5);
        // The cursor under the pointer stays there, another moves along with the curve, or out of sight.
        assert!((to_view(0.25, x0, x1).unwrap() - 0.25).abs() < 1e-12);
        assert!((to_view(0.5, x0, x1).unwrap() - 0.75).abs() < 1e-12);
        assert_eq!(to_view(0.75, x0, x1), None);
        for frac in [0.0, 0.3, 1.0] {
            assert!((to_view(from_view(frac, x0, x1), x0, x1).unwrap() - frac).abs() < 1e-9);
        }
    }

    #[test]
    fn spice_values_have_the_digits_to_tell_them_apart() {
        assert_eq!([fmt_eng(0.0025), fmt_eng(1.5), fmt_eng(150e-9), fmt_eng(-2.2e-12), fmt_eng(0.0)], ["2.50m", "1.500", "150.00n", "-2.20p", "0"]);
        assert_eq!([fmt_eng_to(0.0024860, 1e-8), fmt_eng_to(0.0024870, 1e-8)], ["2.48600m", "2.48700m"]);
        assert_eq!(fmt_eng_to(0.01, 1e-4), "10.00m");
        assert_eq!(fmt_eng_to(12_614.0, 1_300.0), "12.61k");
    }

    #[test]
    fn spice_descending_dc_sweep_cursors_zoom_y_and_csv_order() {
        // Descending DC sweep: X=[3, 2, 1, 0], v(out)=[1.5, 1.0, 0.5, 0.0]
        let wf = SpiceWaveform {
            name: "v(out)".into(),
            x_label: "v-sweep".into(),
            x: vec![3.0, 2.0, 1.0, 0.0],
            y: vec![1.5, 1.0, 0.5, 0.0],
            phase_deg: vec![],
            color: 0x58a6ff,
            visible: true,
        };
        assert!((sample_waveform_at(&wf.x, &wf.y, 1.5).unwrap() - 0.75).abs() < 1e-12);
        assert!((sample_waveform_at(&wf.x, &wf.y, 3.5).unwrap() - 1.5).abs() < 1e-12);
        assert!((sample_waveform_at(&wf.x, &wf.y, -0.5).unwrap() - 0.0).abs() < 1e-12);

        // At 25% of [0..2] on X=[2, 1, 0], Y=[2, 1, 0], expect 0.5 V; zoom 0.25..0.75 frames [0.5..1.5]
        // even when a 2-point descending segment [2, 0] has no sampled vertex inside [0.5, 1.5].
        let seg = SpiceWaveform {
            name: "v(n)".into(),
            x_label: "v-sweep".into(),
            x: vec![2.0, 0.0],
            y: vec![2.0, 0.0],
            phase_deg: vec![],
            color: 0x58a6ff,
            visible: true,
        };
        let cr = compute_cursor_readout(&[seg.clone()], 0.25, 0.75).unwrap();
        assert!((cr.x1 - 0.5).abs() < 1e-12);
        assert!((cr.signals[0].y1 - 0.5).abs() < 1e-12);
        assert!((cr.signals[0].y2 - 1.5).abs() < 1e-12);
        let (ymin, ymax) = visible_y_bounds(&[seg], 0.5, 1.5, false, true).unwrap();
        assert!((ymin - 0.5).abs() < 1e-12);
        assert!((ymax - 1.5).abs() < 1e-12);

        // CSV preserves raw descending sweep order.
        let res = SpiceRunResult { waveforms: vec![wf], op_values: vec![], raw_log: String::new() };
        let csv = format_spice_csv(&res).unwrap();
        let rows: Vec<&str> = csv.lines().collect();
        assert_eq!(rows.len(), 5);
        assert!(rows[1].starts_with("3.000000000000e0,"));
        assert!(rows[4].starts_with("0.000000000000e0,"));

        // Live ngspice descending DC sweep check when ngspice is installed.
        if find_ngspice().is_ok() {
            let deck = "\
Descending DC Divider
Vbias in 0 1
R1 in out 1k
R2 out 0 1k
.dc Vbias 3 0 -1
.print dc v(out)
.end
";
            let live = run_ngspice(deck).expect("live ngspice descending DC sweep");
            assert_eq!(live.waveforms.len(), 1);
            assert!(live.waveforms[0].x[0] > *live.waveforms[0].x.last().unwrap());
            let cr_live = compute_cursor_readout(&live.waveforms, 0.5, 0.25).unwrap();
            assert!((cr_live.x1 - 1.5).abs() < 1e-6);
            assert!((cr_live.signals[0].y1 - 0.75).abs() < 1e-4);
            assert!((cr_live.x2 - 0.75).abs() < 1e-6);
            assert!((cr_live.signals[0].y2 - 0.375).abs() < 1e-4);
        }
    }
}
