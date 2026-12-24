//! Live ERC / DRC Violations panel with severity filters and click-to-focus markers.

use gpui::{MouseButton, SharedString, div, prelude::*, px};

use crate::theme::Theme;
use crate::ui::{Icon, PanelId, UiAction, UiCallback, icon, tooltip};

/// Whether the panel is showing Schematic ERC or PCB DRC results.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ViolationKind {
    Erc,
    #[default]
    Drc,
}

/// Violation severity level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViolationSeverity {
    Error,
    Warning,
    Unconnected,
    Excluded,
}

impl ViolationSeverity {
    pub fn label(self) -> &'static str {
        match self {
            Self::Error => "ERR",
            Self::Warning => "WARN",
            Self::Unconnected => "UNCONN",
            Self::Excluded => "EXCL",
        }
    }
}

/// Filter chips for the ERC/DRC list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ViolationFilter {
    #[default]
    All,
    Errors,
    Warnings,
    Unconnected,
    Excluded,
}

impl ViolationFilter {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Errors => "Errors",
            Self::Warnings => "Warnings",
            Self::Unconnected => "Unconnected",
            Self::Excluded => "Excluded",
        }
    }

    pub fn matches(self, severity: ViolationSeverity) -> bool {
        match self {
            Self::All => severity != ViolationSeverity::Excluded,
            Self::Errors => severity == ViolationSeverity::Error,
            Self::Warnings => severity == ViolationSeverity::Warning,
            Self::Unconnected => severity == ViolationSeverity::Unconnected,
            Self::Excluded => severity == ViolationSeverity::Excluded,
        }
    }
}

/// A single ERC or DRC violation reported by Blood's engine.
#[derive(Debug, Clone, PartialEq)]
pub struct ViolationEntry {
    pub id: u64,
    pub severity: ViolationSeverity,
    pub code: String,
    pub message: String,
    pub x_mm: f64,
    pub y_mm: f64,
    pub layer: Option<String>,
    /// The sub-sheet it is on, when that is not the open document.
    pub sheet: Option<String>,
}

/// State of the ERC/DRC panel.
#[derive(Debug, Clone, Default)]
pub struct ErcDrcPanelState {
    pub kind: ViolationKind,
    pub filter: ViolationFilter,
    pub violations: Vec<ViolationEntry>,
    pub selected_id: Option<u64>,
    /// The document's revision that was checked. None until a check has finished.
    pub checked: Option<u64>,
    /// The document has changed since then.
    pub outdated: bool,
}

impl ErcDrcPanelState {
    pub fn counts(&self) -> (usize, usize, usize) {
        let mut errors = 0;
        let mut warnings = 0;
        let mut unconnected = 0;
        for v in &self.violations {
            match v.severity {
                ViolationSeverity::Error => errors += 1,
                ViolationSeverity::Warning => warnings += 1,
                ViolationSeverity::Unconnected => unconnected += 1,
                ViolationSeverity::Excluded => {}
            }
        }
        (errors, warnings, unconnected)
    }

    pub fn excluded_count(&self) -> usize {
        self.violations
            .iter()
            .filter(|v| v.severity == ViolationSeverity::Excluded)
            .count()
    }

    /// An empty list means "clean" only after a check of the document as it stands.
    fn empty_note(&self) -> (Icon, bool, String) {
        let name = if self.kind == ViolationKind::Erc { "ERC" } else { "DRC" };
        let excluded = self.excluded_count();
        let active_empty = self.violations.len() == excluded;
        match self.checked {
            None => (Icon::Info, false, format!("Not checked yet. Run {name} to check this document.")),
            Some(_) if self.outdated => {
                (Icon::Warning, false, format!("Changed since the last check. Run {name} again."))
            }
            Some(_) if active_empty && excluded > 0 => (
                Icon::Success,
                true,
                format!("{name} found no active violations ({excluded} excluded)."),
            ),
            Some(_) if self.violations.is_empty() => (Icon::Success, true, format!("{name} found no violations.")),
            Some(_) => (Icon::Filter, false, "No violations match this filter.".into()),
        }
    }

    pub fn filtered(&self) -> Vec<&ViolationEntry> {
        self.violations
            .iter()
            .filter(|v| self.filter.matches(v.severity))
            .collect()
    }
}

/// Render the bottom-docked ERC/DRC violations drawer.
pub fn render_erc_drc_panel(
    state: &ErcDrcPanelState,
    use_mils: bool,
    theme: &Theme,
    on_action: &UiCallback,
) -> impl IntoElement {
    let (err_count, warn_count, unconn_count) = state.counts();
    let excl_count = state.excluded_count();
    let run_label = match state.kind {
        ViolationKind::Erc => "Run ERC",
        ViolationKind::Drc => "Run DRC",
    };
    let run_action = match state.kind {
        ViolationKind::Erc => UiAction::RunErc,
        ViolationKind::Drc => UiAction::RunDrc,
    };
    let t = *theme;
    let cb_run = on_action.clone();
    let cb_close = on_action.clone();

    let mut filter_bar = div().flex().flex_row().items_center().flex_shrink_0().gap_1();
    for (idx, f) in [
        ViolationFilter::All,
        ViolationFilter::Errors,
        ViolationFilter::Warnings,
        ViolationFilter::Unconnected,
        ViolationFilter::Excluded,
    ]
    .into_iter()
    .enumerate()
    {
        let active = state.filter == f;
        let cb = on_action.clone();
        filter_bar = filter_bar.child(
            div()
                .id(("erc-drc-filter", idx))
                .px_2()
                .py(px(2.0))
                .cursor_pointer()
                .whitespace_nowrap()
                .bg(if active { theme.active() } else { theme.bg() })
                .border_1()
                .border_color(if active { theme.accent() } else { theme.line() })
                .text_size(px(10.0))
                .text_color(if active { theme.text() } else { theme.dim() })
                .hover(|s| s.bg(theme.hover()))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cb(UiAction::SetViolationFilter(f), window, cx);
                })
                .child(f.label()),
        );
    }
    filter_bar = filter_bar.child(
        div()
            .id("erc-drc-close")
            .ml_1()
            .p(px(3.0))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(theme.bg())
            .border_1()
            .border_color(theme.line())
            .hover(|s| s.bg(theme.hover()))
            .tooltip(tooltip("Close Violations Panel", None, t))
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cb_close(UiAction::TogglePanel(PanelId::ErcDrc), window, cx);
            })
            .child(icon(Icon::Close).size(px(12.0)).text_color(theme.dim())),
    );

    let visible = state.filtered();
    let total_visible = visible.len();
    let mut rows = div()
        .id("erc-drc-rows-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col();

    if visible.is_empty() {
        let (note_icon, clean, note) = state.empty_note();
        rows = rows.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .px_3()
                .py_3()
                .text_size(px(11.0))
                .text_color(if clean { theme.ok() } else { theme.dim() })
                .child(icon(note_icon).size(px(14.0)).text_color(if clean { theme.ok() } else { theme.dim() }))
                .child(note),
        );
    } else {
        for v in visible.into_iter().take(500) {
            let selected = state.selected_id == Some(v.id);
            let (sev_icon, sev_color) = match v.severity {
                ViolationSeverity::Error => (Icon::Error, theme.danger()),
                ViolationSeverity::Warning => (Icon::Warning, theme.warn()),
                ViolationSeverity::Unconnected => (Icon::Unconnected, theme.info()),
                ViolationSeverity::Excluded => (Icon::Excluded, theme.faint()),
            };
            let coord = if use_mils {
                format!(
                    "({:.1}, {:.1}) mil",
                    v.x_mm / 0.0254,
                    v.y_mm / 0.0254
                )
            } else {
                format!("({:.2}, {:.2}) mm", v.x_mm, v.y_mm)
            };
            let id = v.id;
            let x_mm = v.x_mm;
            let y_mm = v.y_mm;
            let cb = on_action.clone();

            rows = rows.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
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
                        cb(UiAction::FocusViolation { id, x_mm, y_mm }, window, cx);
                    })
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .min_w_0()
                            .gap_2()
                            .child(icon(sev_icon).size(px(13.0)).text_color(sev_color))
                            .child(
                                div()
                                    .w(px(46.0))
                                    .flex_shrink_0()
                                    .text_size(px(10.0))
                                    .text_color(sev_color)
                                    .child(v.severity.label()),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(10.0))
                                    .text_color(theme.faint())
                                    .child(SharedString::from(v.code.clone())),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(px(11.0))
                                    .text_color(theme.text())
                                    .child(SharedString::from(v.message.clone())),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .flex_shrink_0()
                            .gap_2()
                            .when_some(v.sheet.clone(), |el, sheet| {
                                el.child(
                                    div()
                                        .px_1()
                                        .bg(theme.bg())
                                        .border_1()
                                        .border_color(theme.line())
                                        .text_size(px(9.0))
                                        .text_color(theme.faint())
                                        .child(SharedString::from(sheet)),
                                )
                            })
                            .child(
                                div()
                                    .whitespace_nowrap()
                                    .text_size(px(10.0))
                                    .text_color(theme.dim())
                                    .child(SharedString::from(coord)),
                            ),
                    ),
            );
        }
        if total_visible > 500 {
            rows = rows.child(
                div()
                    .px_3()
                    .py_1()
                    .text_size(px(10.0))
                    .text_color(theme.faint())
                    .child(SharedString::from(format!(
                        "Showing first 500 of {} violations",
                        total_visible
                    ))),
            );
        }
    }

    div()
        .h(px(184.0))
        .flex_shrink_0()
        .flex()
        .flex_col()
        .overflow_hidden()
        .bg(theme.panel())
        .border_t_1()
        .border_color(theme.line())
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .px_2()
                .py_1()
                .bg(theme.raise())
                .border_b_1()
                .border_color(theme.line())
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .flex_shrink_0()
                        .gap_3()
                        .child(
                            div()
                                .id("erc-drc-run")
                                .px_2()
                                .py(px(2.0))
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .bg(theme.accent())
                                .cursor_pointer()
                                .whitespace_nowrap()
                                .text_size(px(11.0))
                                .text_color(theme.on_accent())
                                .tooltip(tooltip(run_label, None, t))
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    cb_run(run_action.clone(), window, cx);
                                })
                                .child(
                                    icon(match state.kind {
                                        ViolationKind::Erc => Icon::Erc,
                                        ViolationKind::Drc => Icon::Drc,
                                    })
                                    .size(px(13.0))
                                    .text_color(theme.on_accent()),
                                )
                                .child(run_label),
                        )
                        .children(state.checked.map(|_| {
                            let count = |image, color, text: String| {
                                let color = if state.outdated { theme.dim() } else { color };
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_1()
                                    .text_size(px(11.0))
                                    .text_color(color)
                                    .child(icon(image).size(px(12.0)).text_color(color))
                                    .child(SharedString::from(text))
                            };
                            let (image, color) =
                                if err_count > 0 { (Icon::Error, theme.danger()) } else { (Icon::Success, theme.ok()) };
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_3()
                                .child(count(image, color, format!("Errors: {err_count}")))
                                .child(count(Icon::Warning, theme.warn(), format!("Warnings: {warn_count}")))
                                .child(count(Icon::Unconnected, theme.info(), format!("Unconnected: {unconn_count}")))
                                .when(excl_count > 0, |d| {
                                    d.child(count(
                                        Icon::Excluded,
                                        theme.faint(),
                                        format!("Excluded: {excl_count}"),
                                    ))
                                })
                                .when(state.outdated, |d| {
                                    d.child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(theme.warn())
                                            .child("Out of date: run again"),
                                    )
                                })
                        })),
                )
                .child(filter_bar),
        )
        .child(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unchecked_or_changed_document_is_not_called_clean() {
        let mut state = ErcDrcPanelState::default();
        assert!(!state.empty_note().1);
        state.checked = Some(3);
        assert!(state.empty_note().1);
        state.outdated = true;
        assert!(!state.empty_note().1);
    }

    #[test]
    fn erc_and_drc_keep_their_own_results() {
        let mut ui = crate::ui::UiState::default();
        ui.erc_drc.checked = Some(3);
        ui.show_check(ViolationKind::Erc);
        assert_eq!((ui.erc_drc.kind, ui.erc_drc.checked), (ViolationKind::Erc, None));
        ui.show_check(ViolationKind::Drc);
        assert_eq!(ui.erc_drc.checked, Some(3));
        ui.show_check(ViolationKind::Erc);
        ui.forget_check(ViolationKind::Drc);
        ui.show_check(ViolationKind::Drc);
        assert_eq!(ui.erc_drc.checked, None);
    }

    #[test]
    fn erc_drc_counts_and_filters_accurately() {
        let state = ErcDrcPanelState {
            kind: ViolationKind::Drc,
            filter: ViolationFilter::Errors,
            selected_id: None,
            checked: Some(1),
            outdated: false,
            violations: vec![
                ViolationEntry {
                    id: 1,
                    severity: ViolationSeverity::Error,
                    code: "clearance".into(),
                    message: "Track too close to pad".into(),
                    x_mm: 12.5,
                    y_mm: 8.0,
                    layer: Some("F.Cu".into()),
                    sheet: None,
                },
                ViolationEntry {
                    id: 2,
                    severity: ViolationSeverity::Warning,
                    code: "silk_over_copper".into(),
                    message: "Silkscreen clipped by solder mask".into(),
                    x_mm: 4.0,
                    y_mm: 2.0,
                    layer: Some("F.SilkS".into()),
                    sheet: None,
                },
                ViolationEntry {
                    id: 3,
                    severity: ViolationSeverity::Unconnected,
                    code: "unconnected_items".into(),
                    message: "Missing connection on net GND".into(),
                    x_mm: 1.0,
                    y_mm: 1.0,
                    layer: None,
                    sheet: None,
                },
            ],
        };
        assert_eq!(state.counts(), (1, 1, 1));
        assert_eq!(state.filtered().len(), 1);
        assert_eq!(state.filtered()[0].id, 1);
    }

    #[test]
    fn excluded_violations_stay_out_of_active_counts_and_all_filter() {
        let mut state = ErcDrcPanelState {
            kind: ViolationKind::Drc,
            filter: ViolationFilter::All,
            selected_id: None,
            checked: Some(1),
            outdated: false,
            violations: vec![ViolationEntry {
                id: 1,
                severity: ViolationSeverity::Excluded,
                code: "lib_footprint_mismatch".into(),
                message: "Excluded footprint mismatch".into(),
                x_mm: 10.0,
                y_mm: 20.0,
                layer: Some("F.Cu".into()),
                sheet: None,
            }],
        };
        assert_eq!(state.counts(), (0, 0, 0));
        assert_eq!(state.excluded_count(), 1);
        assert!(state.filtered().is_empty());
        assert!(state.empty_note().1);
        assert!(state.empty_note().2.contains("1 excluded"));

        state.filter = ViolationFilter::Excluded;
        assert_eq!(state.filtered().len(), 1);
        assert_eq!(state.filtered()[0].id, 1);
    }
}
