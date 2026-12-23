//! Top editor mode bar + action toolbar and left vertical KiCad tool rail.

use gpui::{MouseButton, SharedString, div, prelude::*, px};

use crate::theme::Theme;
use crate::ui::{PanelId, UiAction, UiCallback};

/// Active KiCad sub-editor view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum EditorMode {
    Project,
    Schematic,
    #[default]
    Pcb,
    Symbol,
    Footprint,
    Viewer3D,
}

impl EditorMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Project => "Project",
            Self::Schematic => "Schematic",
            Self::Pcb => "PCB",
            Self::Symbol => "Symbol",
            Self::Footprint => "Footprint",
            Self::Viewer3D => "3D",
        }
    }

    pub fn all() -> &'static [Self] {
        &[
            Self::Project,
            Self::Schematic,
            Self::Pcb,
            Self::Symbol,
            Self::Footprint,
            Self::Viewer3D,
        ]
    }
}

/// Interactive EDA tool selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToolKind {
    #[default]
    Select,
    Move,
    Drag,
    Rotate,
    Flip,
    Delete,
    PlaceSymbol,
    PlaceFootprint,
    Wire,
    Bus,
    Label,
    RouteTrack,
    PlaceVia,
    DrawZone,
    DrawGraphic,
    Measure,
}

impl ToolKind {
    pub fn short_label(self) -> &'static str {
        match self {
            Self::Select => "Sel",
            Self::Move => "Mov",
            Self::Drag => "Drg",
            Self::Rotate => "Rot",
            Self::Flip => "Flp",
            Self::Delete => "Del",
            Self::PlaceSymbol => "Sym",
            Self::PlaceFootprint => "FP",
            Self::Wire => "Wir",
            Self::Bus => "Bus",
            Self::Label => "Lbl",
            Self::RouteTrack => "Rte",
            Self::PlaceVia => "Via",
            Self::DrawZone => "Zne",
            Self::DrawGraphic => "Gfx",
            Self::Measure => "Msr",
        }
    }

    pub fn hotkey(self) -> &'static str {
        match self {
            Self::Select => "Esc",
            Self::Move => "M",
            Self::Drag => "D",
            Self::Rotate => "R",
            Self::Flip => "F",
            Self::Delete => "Del",
            Self::PlaceSymbol | Self::PlaceFootprint => "A",
            Self::Wire => "W",
            Self::Bus => "B",
            Self::Label => "L",
            Self::RouteTrack => "X",
            Self::PlaceVia => "V",
            Self::DrawZone => "Shift+Z",
            Self::DrawGraphic => "G",
            Self::Measure => "C+S+M",
        }
    }

    pub fn status_hint(self) -> &'static str {
        match self {
            Self::Select => "Select (Esc) · Click or drag marquee",
            Self::Move => "Move (M) · Click to place",
            Self::Drag => "Drag (D) · Keep connected wires/tracks attached",
            Self::Rotate => "Rotate (R) · 90° CCW",
            Self::Flip => "Flip (F) · Swap front/back layer",
            Self::Delete => "Delete (Del) · Click item to remove",
            Self::PlaceSymbol => "Place Symbol (A) · Click to place",
            Self::PlaceFootprint => "Place Footprint (A) · Click to place",
            Self::Wire => "Wire (W) · Click vertices, double-click to finish",
            Self::Bus => "Bus (B) · Click vertices to draw bus",
            Self::Label => "Net Label (L) · Click wire or pin",
            Self::RouteTrack => "Route Track (X) · Click pad, V for via, Esc to cancel",
            Self::PlaceVia => "Place Via (V) · Click to drop through-via",
            Self::DrawZone => "Copper Zone (Shift+Z) · Click outline vertices",
            Self::DrawGraphic => "Graphic (G) · Draw line/rect on active layer",
            Self::Measure => "Measure · Click two points",
        }
    }

    pub fn tools_for_mode(mode: EditorMode) -> &'static [Self] {
        match mode {
            EditorMode::Schematic | EditorMode::Symbol => &[
                Self::Select,
                Self::PlaceSymbol,
                Self::Wire,
                Self::Bus,
                Self::Label,
                Self::Move,
                Self::Drag,
                Self::Rotate,
                Self::Delete,
                Self::DrawGraphic,
            ],
            EditorMode::Pcb | EditorMode::Footprint => &[
                Self::Select,
                Self::RouteTrack,
                Self::PlaceVia,
                Self::PlaceFootprint,
                Self::DrawZone,
                Self::Move,
                Self::Drag,
                Self::Rotate,
                Self::Flip,
                Self::Delete,
                Self::DrawGraphic,
                Self::Measure,
            ],
            EditorMode::Project | EditorMode::Viewer3D => &[Self::Select],
        }
    }
}

/// Top toolbar & left tool-rail state.
#[derive(Debug, Clone)]
pub struct ToolbarState {
    pub mode: EditorMode,
    pub active_tool: ToolKind,
    pub project_title: String,
    pub dirty: bool,
    pub can_undo: bool,
    pub can_redo: bool,
}

impl Default for ToolbarState {
    fn default() -> Self {
        Self {
            mode: EditorMode::Pcb,
            active_tool: ToolKind::Select,
            project_title: "Untitled".to_string(),
            dirty: false,
            can_undo: false,
            can_redo: false,
        }
    }
}

/// Render the compact top mode & action bar.
pub fn render_top_bar(
    state: &ToolbarState,
    theme: &Theme,
    on_action: &UiCallback,
) -> impl IntoElement {
    let mut mode_tabs = div().flex().flex_row().items_center().gap(px(2.0));
    for &mode in EditorMode::all() {
        let active = state.mode == mode;
        let cb = on_action.clone();
        mode_tabs = mode_tabs.child(
            div()
                .px_2()
                .py(px(3.0))
                .cursor_pointer()
                .bg(if active { theme.active() } else { theme.panel() })
                .border_b_2()
                .border_color(if active { theme.accent() } else { theme.panel() })
                .text_size(px(11.0))
                .text_color(if active { theme.text() } else { theme.dim() })
                .hover(|s| s.bg(theme.hover()))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cb(UiAction::SwitchMode(mode), window, cx);
                })
                .child(mode.label()),
        );
    }

    let action_btn = |label: &'static str, action: UiAction, accent: bool| {
        let cb = on_action.clone();
        div()
            .px_2()
            .py(px(2.0))
            .cursor_pointer()
            .bg(if accent { theme.accent() } else { theme.raise() })
            .border_1()
            .border_color(if accent { theme.accent() } else { theme.line() })
            .text_size(px(11.0))
            .text_color(if accent {
                theme.on_accent()
            } else {
                theme.text()
            })
            .hover(|s| s.bg(theme.hover()))
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cb(action.clone(), window, cx);
            })
            .child(label)
    };

    let title = if state.dirty {
        format!("{} *", state.project_title)
    } else {
        state.project_title.clone()
    };

    div()
        .h(px(32.0))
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
                .gap_3()
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(theme.text())
                        .child(SharedString::from(title)),
                )
                .child(mode_tabs),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_1()
                .child(action_btn("Save", UiAction::Save, false))
                .child(action_btn("Export", UiAction::OpenExportDialog, false))
                .child(action_btn("Undo", UiAction::Undo, false))
                .child(action_btn("Redo", UiAction::Redo, false))
                .child(action_btn("F8 PCB", UiAction::UpdatePcbFromSchematic, false))
                .child(action_btn(
                    "ERC/DRC",
                    UiAction::TogglePanel(PanelId::ErcDrc),
                    false,
                ))
                .child(action_btn("Fit", UiAction::ZoomFit, false))
                .child(action_btn("Cmd (Ctrl+K)", UiAction::OpenCommandPalette, true)),
        )
}

/// Render the left vertical EDA tool rail.
pub fn render_tool_rail(
    state: &ToolbarState,
    theme: &Theme,
    on_action: &UiCallback,
) -> impl IntoElement {
    let tools = ToolKind::tools_for_mode(state.mode);
    let mut rail = div()
        .w(px(44.0))
        .flex()
        .flex_col()
        .items_center()
        .py_1()
        .gap(px(2.0))
        .bg(theme.panel())
        .border_r_1()
        .border_color(theme.line());

    for &tool in tools {
        let active = state.active_tool == tool;
        let cb = on_action.clone();
        rail = rail.child(
            div()
                .w(px(36.0))
                .py(px(4.0))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .bg(if active { theme.active() } else { theme.panel() })
                .border_1()
                .border_color(if active { theme.accent() } else { theme.panel() })
                .hover(|s| s.bg(theme.hover()))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cb(UiAction::SelectTool(tool), window, cx);
                })
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(if active { theme.text() } else { theme.dim() })
                        .child(tool.short_label()),
                )
                .child(
                    div()
                        .max_w_full()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_size(px(8.0))
                        .text_color(if active {
                            theme.accent()
                        } else {
                            theme.faint()
                        })
                        .child(tool.hotkey()),
                ),
        );
    }

    rail
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_rail_switches_context_between_schematic_and_pcb() {
        let sch = ToolKind::tools_for_mode(EditorMode::Schematic);
        assert!(sch.contains(&ToolKind::Wire));
        assert!(!sch.contains(&ToolKind::RouteTrack));

        let pcb = ToolKind::tools_for_mode(EditorMode::Pcb);
        assert!(pcb.contains(&ToolKind::RouteTrack));
        assert!(pcb.contains(&ToolKind::PlaceVia));
        assert!(!pcb.contains(&ToolKind::Wire));
    }
}
