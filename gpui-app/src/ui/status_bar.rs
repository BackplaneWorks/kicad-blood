//! KiCad bottom status bar: live cursor coordinates, dx/dy, grid, mm/mil toggle,
//! active layer indicator, zoom, and startup latency / FPS telemetry.

use gpui::{MouseButton, SharedString, div, prelude::*, px, rgb};

use crate::theme::{Theme, layer_color};
use crate::ui::{Icon, UiAction, UiCallback, icon, tooltip};

/// Grid rendering style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GridStyle {
    #[default]
    Dots,
    Lines,
}

impl GridStyle {
    pub fn label(self) -> &'static str {
        match self {
            Self::Dots => "Dots",
            Self::Lines => "Lines",
        }
    }

    pub fn toggle(self) -> Self {
        match self {
            Self::Dots => Self::Lines,
            Self::Lines => Self::Dots,
        }
    }
}

/// Standard KiCad grid steps in mm.
const GRID_STEPS_MM: &[f64] = &[0.05, 0.1, 0.25, 0.5, 1.0, 1.27, 2.54];
/// KiCad's own for schematics: 10, 25, 50 and 100 mil. Pins stand on the 50 mil one.
const SHEET_GRIDS_MM: &[f64] = &[0.254, 0.635, 1.27, 2.54];

/// Monotonic startup timing breakdown (all in milliseconds since `t_main`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct StartupTimings {
    pub t_window_ms: Option<f64>,
    pub t_first_frame_ms: Option<f64>,
    pub t_board_loaded_ms: Option<f64>,
    pub t_ipc_ready_ms: Option<f64>,
}

impl StartupTimings {
    /// Compact telemetry summary for the status bar.
    pub fn summary(&self) -> Option<String> {
        self.summary_for_ipc(true)
    }

    /// Compact telemetry summary, omitting `ipc Xms` when the IPC socket is disconnected.
    pub fn summary_for_ipc(&self, ipc_live: bool) -> Option<String> {
        let mut parts = Vec::new();
        if let Some(ff) = self.t_first_frame_ms {
            parts.push(format!("boot {:.0}ms", ff));
        }
        if let Some(bl) = self.t_board_loaded_ms {
            parts.push(format!("open {:.0}ms", bl));
        }
        if ipc_live {
            if let Some(ipc) = self.t_ipc_ready_ms {
                parts.push(format!("ipc {:.0}ms", ipc));
            }
        }
        if parts.is_empty() {
            None
        } else {
            Some(parts.join(" · "))
        }
    }
}

/// Live 10× IPC server status shown in the status bar.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum IpcStatus {
    #[default]
    Disconnected,
    Listening { socket: String, tx_count: u64 },
}

impl IpcStatus {
    pub fn badge_text(&self) -> String {
        match self {
            Self::Disconnected => "IPC: off".to_string(),
            Self::Listening { tx_count, .. } if *tx_count > 0 => {
                format!("IPC: live ({})", tx_count)
            }
            Self::Listening { .. } => "IPC: live".to_string(),
        }
    }

    pub fn is_live(&self) -> bool {
        matches!(self, Self::Listening { .. })
    }
}

/// Compact live presence pill for a concurrent agent editing another board area.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusActorPill {
    pub label: String,
    pub op_label: String,
    pub color_rgb: u32,
}

/// Live status bar state.
#[derive(Debug, Clone)]
pub struct StatusBarState {
    /// A canvas of the app's own is showing. The other pages have their own coordinates, grid,
    /// layer and zoom, so the bar leaves those out.
    pub drawing: bool,
    pub cursor_mm: [f64; 2],
    pub origin_mm: [f64; 2],
    pub grid_mm: f64,
    /// The grid of the other kind of page, and whether the one on screen is a schematic.
    other_grid_mm: f64,
    schematic: bool,
    pub grid_style: GridStyle,
    pub use_mils: bool,
    pub zoom_pct: f64,
    /// Connections still to be made on the board on screen.
    pub unrouted: Option<usize>,
    pub active_layer: String,
    pub active_tool: String,
    pub startup_ms: Option<f64>,
    pub timings: StartupTimings,
    pub ipc: IpcStatus,
    pub active_actors: Vec<StatusActorPill>,
    pub takeover_banner: Option<String>,
    pub fps: Option<f32>,
}

impl Default for StatusBarState {
    fn default() -> Self {
        Self {
            drawing: true,
            cursor_mm: [0.0, 0.0],
            origin_mm: [0.0, 0.0],
            grid_mm: 0.25,
            other_grid_mm: 1.27,
            schematic: false,
            grid_style: GridStyle::Dots,
            use_mils: false,
            zoom_pct: 100.0,
            unrouted: None,
            active_layer: "F.Cu".to_string(),
            active_tool: "Select (Esc)".to_string(),
            startup_ms: None,
            timings: StartupTimings::default(),
            ipc: IpcStatus::Disconnected,
            active_actors: Vec::new(),
            takeover_banner: None,
            fps: None,
        }
    }
}

impl StatusBarState {
    pub fn delta_mm(&self) -> [f64; 2] {
        [
            self.cursor_mm[0] - self.origin_mm[0],
            self.cursor_mm[1] - self.origin_mm[1],
        ]
    }

    /// Schematics and boards each keep their own grid.
    pub fn show_grid_of(&mut self, schematic: bool) {
        if self.schematic != schematic {
            self.schematic = schematic;
            std::mem::swap(&mut self.grid_mm, &mut self.other_grid_mm);
        }
    }

    pub fn cycle_grid(&mut self) {
        self.step_grid(true);
    }

    /// To the next size, or the one before.
    pub fn step_grid(&mut self, on: bool) {
        let all = if self.schematic { SHEET_GRIDS_MM } else { GRID_STEPS_MM };
        let at = all.iter().position(|&g| (g - self.grid_mm).abs() < 1e-6);
        let step = if on { 1 } else { all.len() - 1 };
        self.grid_mm = at.map_or(if self.schematic { 1.27 } else { 0.25 }, |i| all[(i + step) % all.len()]);
    }
}

/// Format a coordinate in mm or mils with KiCad precision.
pub fn format_coord(mm: f64, use_mils: bool) -> String {
    if use_mils {
        format!("{:.2} mil", mm / 0.0254)
    } else {
        format!("{:.3} mm", mm)
    }
}

/// Render the bottom status bar.
pub fn render_status_bar(
    state: &StatusBarState,
    theme: &Theme,
    on_action: &UiCallback,
) -> impl IntoElement {
    status_bar(state, theme, on_action, f32::INFINITY)
}

pub(crate) fn status_bar(
    state: &StatusBarState,
    theme: &Theme,
    on_action: &UiCallback,
    width: f32,
) -> impl IntoElement {
    let stacked = width > 0. && width < 850. && state.drawing;
    let [dx, dy] = state.delta_mm();
    let [x, y] = state.cursor_mm;
    let coords = if width < 600. {
        // Units are visible on the adjacent switch. Retain coordinate precision.
        if state.use_mils {
            format!("X {:.2}  Y {:.2}", x / 0.0254, y / 0.0254)
        } else {
            format!("X {x:.3}  Y {y:.3}")
        }
    } else {
        format!(
            "X {}  Y {}   dx {}  dy {}",
            format_coord(x, state.use_mils),
            format_coord(y, state.use_mils),
            format_coord(dx, state.use_mils),
            format_coord(dy, state.use_mils),
        )
    };
    let grid_size = format_coord(state.grid_mm, state.use_mils);
    let grid_text = if width < 420. { grid_size } else { format!("Grid: {grid_size}") };
    let unit_text = if state.use_mils { "mil" } else { "mm" };

    let ipc_text = state.ipc.badge_text();
    let ipc_live = state.ipc.is_live();
    let timing_str = state
        .timings
        .summary_for_ipc(ipc_live)
        .or_else(|| state.startup_ms.map(|ms| format!("boot {:.0}ms", ms)));
    let perf_text = match (state.fps, timing_str) {
        (_, timing) if !state.drawing => timing.unwrap_or_default(),
        (Some(fps), Some(t)) => format!("{:.0}% · {:.0} fps · {}", state.zoom_pct, fps, t),
        (Some(fps), None) => format!("{:.0}% · {:.0} fps", state.zoom_pct, fps),
        (None, Some(t)) => format!("{:.0}% · {}", state.zoom_pct, t),
        (None, None) => format!("{:.0}%", state.zoom_pct),
    };

    let t = *theme;
    let ipc_tip: SharedString = match &state.ipc {
        IpcStatus::Disconnected => "IPC Server Off".into(),
        IpcStatus::Listening { socket, tx_count } => {
            if socket.is_empty() {
                format!("IPC Server Live ({} tx)", tx_count).into()
            } else {
                format!("IPC: {} ({} tx)", socket, tx_count).into()
            }
        }
    };

    let cb_units = on_action.clone();
    let cb_grid = on_action.clone();
    let cb_style = on_action.clone();
    let cb_fit = on_action.clone();

    div()
        .h(px(if stacked { 46. } else { 26. }))
        .w_full()
        .flex_shrink_0()
        .flex()
        .when(stacked, |d| d.flex_col().justify_center().gap(px(3.)))
        .when(!stacked, |d| d.flex_row().items_center().justify_between().gap_2())
        .px_2()
        .overflow_hidden()
        .bg(theme.raise())
        .border_t_1()
        .border_color(theme.line())
        .text_size(px(11.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .min_w_0()
                .id("status-activity")
                .overflow_x_scroll()
                .whitespace_nowrap()
                .gap_3()
                .when(state.drawing, |el| el.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .flex_shrink_0()
                        .gap_1()
                        .child(
                            div()
                                .w(px(8.0))
                                .h(px(8.0))
                                .flex_shrink_0()
                                .bg(layer_color(&state.active_layer)),
                        )
                        .child(
                            div()
                                .text_color(theme.text())
                                .child(SharedString::from(state.active_layer.clone())),
                        ),
                )
                .child(
                    div()
                        .id("sb-tool")
                        .min_w_0()
                        .truncate()
                        .tooltip(tooltip(state.active_tool.clone(), None, t))
                        .text_color(theme.accent())
                        .child(SharedString::from(state.active_tool.clone())),
                ))
                .when_some(state.unrouted.filter(|_| state.drawing), |el, n| el.child(
                    div()
                        .flex_shrink_0()
                        .text_color(if n > 0 { theme.warn() } else { theme.dim() })
                        .child(SharedString::from(match n {
                            0 => "All connected".into(),
                            n => format!("{n} unrouted"),
                        })),
                ))
                .child(
                    div()
                        .id("sb-ipc")
                        .px_1()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .flex_shrink_0()
                        .bg(theme.panel())
                        .border_1()
                        .border_color(if ipc_live { theme.ok() } else { theme.line() })
                        .text_size(px(10.0))
                        .text_color(if ipc_live { theme.ok() } else { theme.faint() })
                        .tooltip(tooltip(ipc_tip, None, t))
                        .child(
                            icon(if ipc_live { Icon::Plug } else { Icon::PlugOff })
                                .size(px(11.0))
                                .text_color(if ipc_live { theme.ok() } else { theme.faint() }),
                        )
                        .child(SharedString::from(ipc_text)),
                )
                .children(state.active_actors.iter().take(4).map(|actor| {
                    let text = if actor.op_label.is_empty() {
                        actor.label.clone()
                    } else {
                        format!("{}: {}", actor.label, actor.op_label)
                    };
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .flex_shrink_0()
                        .gap_1()
                        .px_1()
                        .bg(theme.panel())
                        .border_1()
                        .border_color(rgb(actor.color_rgb))
                        .text_size(px(10.0))
                        .text_color(theme.text())
                        .child(
                            icon(Icon::Agent)
                                .size(px(11.0))
                                .text_color(rgb(actor.color_rgb)),
                        )
                        .child(SharedString::from(text))
                }))
                .when_some(state.takeover_banner.clone(), |el, banner| {
                    el.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .px_1()
                            .flex_shrink_0()
                            .bg(theme.active())
                            .border_1()
                            .border_color(theme.warn())
                            .text_size(px(10.0))
                            .text_color(theme.warn())
                            .child(icon(Icon::Takeover).size(px(11.0)).text_color(theme.warn()))
                            .child(SharedString::from(banner)),
                    )
                }),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .flex_shrink_0()
                .whitespace_nowrap()
                .gap(px(if width < 420. { 3. } else { 8. }))
                .min_w_0()
                .when(stacked, |row| row.w_full().justify_between())
                .when(state.drawing, |el| el.child(div().id("sb-position").min_w_0().truncate().text_color(theme.dim())
                    .tooltip(tooltip(coords.clone(), None, t))
                    .child(SharedString::from(coords)))
                .child(
                    div()
                        .id("sb-units")
                        .px_1()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .bg(theme.panel())
                        .border_1()
                        .border_color(theme.line())
                        .cursor_pointer()
                        .text_color(theme.text())
                        .hover(|s| s.bg(theme.hover()))
                        .tooltip(tooltip("Toggle Units (mm / mil)", Some("Ctrl+U"), t))
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            cb_units(UiAction::ToggleUnits, window, cx);
                        })
                        .child(
                            icon(if state.use_mils {
                                Icon::UnitsMil
                            } else {
                                Icon::UnitsMm
                            })
                            .size(px(11.0))
                            .text_color(theme.dim()),
                        )
                        .child(unit_text),
                )
                .child(
                    div()
                        .id("sb-grid")
                        .px_1()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .bg(theme.panel())
                        .border_1()
                        .border_color(theme.line())
                        .cursor_pointer()
                        .text_color(theme.text())
                        .hover(|s| s.bg(theme.hover()))
                        .tooltip(tooltip("Cycle Grid Spacing", None, t))
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            cb_grid(UiAction::CycleGrid, window, cx);
                        })
                        .child(icon(Icon::Grid).size(px(11.0)).text_color(theme.dim()))
                        .child(SharedString::from(grid_text)),
                )
                .child(
                    div()
                        .id("sb-grid-style")
                        .px_1()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .bg(theme.panel())
                        .border_1()
                        .border_color(theme.line())
                        .cursor_pointer()
                        .text_color(theme.dim())
                        .hover(|s| s.bg(theme.hover()).text_color(theme.text()))
                        .tooltip(tooltip("Toggle Grid Style (Dots / Lines)", None, t))
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            cb_style(UiAction::ToggleGridStyle, window, cx);
                        })
                        .child(
                            icon(match state.grid_style {
                                GridStyle::Dots => Icon::GridDots,
                                GridStyle::Lines => Icon::Grid,
                            })
                            .size(px(11.0))
                            .text_color(theme.dim()),
                        )
                        .when(width >= 420., |d| d.child(state.grid_style.label())),
                ))
                .child(
                    div()
                        .id("sb-fit")
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .cursor_pointer()
                        .text_color(theme.faint())
                        .hover(|s| s.text_color(theme.text()))
                        .tooltip(tooltip("Zoom to Fit", Some("Home"), t))
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            cb_fit(UiAction::ZoomFit, window, cx);
                        })
                        .child(icon(Icon::ZoomFit).size(px(11.0)).text_color(theme.faint()))
                        .child(SharedString::from(if state.drawing && width < 1150. { format!("{:.0}%", state.zoom_pct) } else { perf_text })),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_bar_formats_coords_and_cycles_grid() {
        assert_eq!(format_coord(2.54, false), "2.540 mm");
        assert_eq!(format_coord(2.54, true), "100.00 mil");

        let mut sb = StatusBarState::default();
        assert!((sb.grid_mm - 0.25).abs() < 1e-6);
        sb.cycle_grid();
        assert!((sb.grid_mm - 0.5).abs() < 1e-6);
        sb.show_grid_of(true);
        assert_eq!(sb.grid_mm, 1.27);
        sb.step_grid(false);
        assert_eq!(sb.grid_mm, 0.635);
        sb.show_grid_of(false);
        assert_eq!(sb.grid_mm, 0.5);

        sb.timings = StartupTimings {
            t_window_ms: Some(40.0),
            t_first_frame_ms: Some(90.0),
            t_board_loaded_ms: Some(25.0),
            t_ipc_ready_ms: Some(77.0),
        };
        assert_eq!(
            sb.timings.summary_for_ipc(false).as_deref(),
            Some("boot 90ms · open 25ms")
        );
        assert_eq!(
            sb.timings.summary_for_ipc(true).as_deref(),
            Some("boot 90ms · open 25ms · ipc 77ms")
        );
    }
}
