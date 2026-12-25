//! Top editor mode bar + action toolbar and left vertical KiCad tool rail.

use gpui::{MouseButton, SharedString, div, prelude::*, px};

use crate::theme::Theme;
use crate::ui::{Icon, PanelId, UiAction, UiCallback, icon, tooltip};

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

    pub fn shortcut(self) -> &'static str {
        match self {
            Self::Project => "Alt+0",
            Self::Schematic => "Alt+1",
            Self::Pcb => "Alt+2",
            Self::Viewer3D => "Alt+3",
            Self::Symbol => "Alt+4",
            Self::Footprint => "Alt+5",
        }
    }

    pub fn tooltip_label(self) -> &'static str {
        match self {
            Self::Project => "Project Manager",
            Self::Schematic => "Schematic Editor",
            Self::Pcb => "PCB Editor",
            Self::Symbol => "Symbol Editor",
            Self::Footprint => "Footprint Editor",
            Self::Viewer3D => "3D Viewer (SexyRendr)",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Self::Project => Icon::Project,
            Self::Schematic => Icon::Schematic,
            Self::Pcb => Icon::Pcb,
            Self::Symbol => Icon::SymbolEditor,
            Self::Footprint => Icon::FootprintEditor,
            Self::Viewer3D => Icon::View3d,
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
    Sheet,
    RouteTrack,
    RoutePair,
    TuneLength,
    PlaceVia,
    DrawZone,
    RuleArea,
    FillZones,
    DrawGraphic,
    PlaceText,
    Duplicate,
    Properties,
    Dimension,
    Measure,
}

impl ToolKind {
    pub fn icon(self) -> Icon {
        match self {
            Self::Select => Icon::Select,
            Self::Move => Icon::Move,
            Self::Drag => Icon::Drag,
            Self::Rotate => Icon::RotateCcw,
            Self::Flip => Icon::Flip,
            Self::Delete => Icon::Delete,
            Self::PlaceSymbol => Icon::PlaceSymbol,
            Self::PlaceFootprint => Icon::PlaceFootprint,
            Self::Wire => Icon::Wire,
            Self::Bus => Icon::Bus,
            Self::Label => Icon::Label,
            Self::Sheet => Icon::Sheet,
            Self::RouteTrack => Icon::RouteTrack,
            Self::RoutePair => Icon::RouteDiffPair,
            Self::TuneLength => Icon::TuneLength,
            Self::PlaceVia => Icon::Via,
            Self::DrawZone => Icon::Zone,
            Self::RuleArea => Icon::Keepout,
            Self::FillZones => Icon::ZoneFill,
            Self::PlaceText => Icon::Text,
            Self::Duplicate => Icon::Duplicate,
            Self::Properties => Icon::Properties,
            Self::DrawGraphic => Icon::Line,
            Self::Dimension => Icon::Dimension,
            Self::Measure => Icon::Measure,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Select => "Select",
            Self::Move => "Move",
            Self::Drag => "Drag",
            Self::Rotate => "Rotate",
            Self::Flip => "Flip / Mirror",
            Self::Delete => "Delete",
            Self::PlaceSymbol => "Place Symbol",
            Self::PlaceFootprint => "Place Footprint",
            Self::Wire => "Draw Wire",
            Self::Bus => "Draw Bus",
            Self::Label => "Place Net Label",
            Self::Sheet => "Draw Hierarchical Sheet",
            Self::RouteTrack => "Route Track",
            Self::RoutePair => "Route Differential Pair",
            Self::TuneLength => "Tune Track Length",
            Self::PlaceVia => "Place Via",
            Self::DrawZone => "Add Copper Zone",
            Self::RuleArea => "Add Rule Area (Keepout)",
            Self::FillZones => "Fill All Zones",
            Self::PlaceText => "Place Text",
            Self::Duplicate => "Duplicate",
            Self::Properties => "Edit Properties",
            Self::DrawGraphic => "Draw Graphic",
            Self::Dimension => "Add Dimension",
            Self::Measure => "Measure Ruler",
        }
    }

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
            Self::Sheet => "Sht",
            Self::RouteTrack => "Rte",
            Self::RoutePair => "Pair",
            Self::TuneLength => "Tune",
            Self::PlaceVia => "Via",
            Self::DrawZone => "Zne",
            Self::RuleArea => "Kpt",
            Self::FillZones => "Fil",
            Self::PlaceText => "Txt",
            Self::Duplicate => "Dup",
            Self::Properties => "Prp",
            Self::DrawGraphic => "Gfx",
            Self::Dimension => "Dim",
            Self::Measure => "Msr",
        }
    }

    /// Its key in `mode`; the schematic and board editors differ as KiCad's do.
    pub fn hotkey(self, mode: EditorMode) -> &'static str {
        let sheet = matches!(mode, EditorMode::Schematic | EditorMode::Symbol);
        match self {
            Self::Select => "Esc",
            Self::Move => "M",
            Self::Drag if sheet => "G",
            Self::Drag => "D",
            Self::Rotate => "R",
            Self::Flip if sheet => "X",
            Self::Flip => "F",
            Self::Delete => "Del",
            Self::PlaceSymbol | Self::PlaceFootprint => "A",
            Self::Wire => "W",
            Self::Bus => "B",
            Self::Label => "L",
            Self::Sheet => "S",
            Self::RouteTrack => "X",
            Self::RoutePair => "6",
            Self::TuneLength => "7",
            Self::PlaceVia => "Ctrl+Shift+X",
            Self::DrawZone => "Shift+Z",
            Self::RuleArea => "Ctrl+Shift+K",
            Self::FillZones => "B",
            Self::DrawGraphic => "Ctrl+Shift+L",
            Self::PlaceText if sheet => "T",
            Self::PlaceText => "Ctrl+Shift+T",
            Self::Duplicate => "Ctrl+D",
            Self::Properties => "E",
            Self::Dimension => "Ctrl+Shift+H",
            Self::Measure => "Ctrl+Shift+M",
        }
    }

    pub fn status_hint(self) -> &'static str {
        match self {
            Self::Select => "Select (Esc) · Click or drag marquee",
            Self::Move => "Move (M) · Click to place",
            Self::Drag => "Drag · Keep connected wires/tracks attached",
            Self::Rotate => "Rotate (R) · Counterclockwise",
            Self::Flip => "Flip · Other side of the board, or mirror a symbol",
            Self::Delete => "Delete (Del) · Click item to remove",
            Self::PlaceSymbol => "Place Symbol (A) · Click to place",
            Self::PlaceFootprint => "Place Footprint (A) · Click to place",
            Self::Wire => "Wire (W) · Click vertices, double-click to finish",
            Self::Bus => "Bus (B) · Click vertices to draw bus",
            Self::Label => "Net Label (L) · Click wire or pin",
            Self::Sheet => "Sheet (S) · Click two corners, or the edge for a pin",
            Self::RouteTrack => "Route Track (X) · Click pad, V for via, Esc to cancel",
            Self::RoutePair => "Route Differential Pair (6) · Click a pad of either half, V for vias, Esc to cancel",
            Self::TuneLength => "Tune Track Length (7, 8 for a pair, 9 to match its halves) · Point at a straight track, click to add bumps",
            Self::PlaceVia => "Place Via (Ctrl+Shift+X) · Click to drop through-via",
            Self::DrawZone => "Copper Zone (Shift+Z) · Click outline vertices",
            Self::RuleArea => "Rule Area (Ctrl+Shift+K) · Click outline vertices",
            Self::FillZones => "Fill Zones (B)",
            Self::PlaceText => "Text · Click to place",
            Self::Duplicate => "Duplicate (Ctrl+D) · Click to place the copy",
            Self::Properties => "Properties (E)",
            Self::DrawGraphic => "Graphic (Ctrl+Shift+L) · Choose a shape above, then click",
            Self::Dimension => "Dimension (Ctrl+Shift+H) · Choose a kind above, then click two points and where its line goes",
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
                Self::Sheet,
                Self::RuleArea,
                Self::DrawGraphic,
                Self::PlaceText,
                Self::Move,
                Self::Drag,
                Self::Duplicate,
                Self::Rotate,
                Self::Flip,
                Self::Delete,
                Self::Properties,
            ],
            EditorMode::Pcb | EditorMode::Footprint => &[
                Self::Select,
                Self::RouteTrack,
                Self::RoutePair,
                Self::TuneLength,
                Self::PlaceVia,
                Self::PlaceFootprint,
                Self::DrawZone,
                Self::RuleArea,
                Self::FillZones,
                Self::DrawGraphic,
                Self::PlaceText,
                Self::Move,
                Self::Drag,
                Self::Duplicate,
                Self::Rotate,
                Self::Flip,
                Self::Delete,
                Self::Properties,
                Self::Dimension,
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

fn sep(theme: &Theme) -> impl IntoElement {
    div().w(px(1.0)).h(px(16.0)).mx(px(2.0)).bg(theme.line())
}

/// Render the compact top mode & action bar.
pub fn render_top_bar(
    state: &ToolbarState,
    theme: &Theme,
    on_action: &UiCallback,
) -> impl IntoElement {
    TopBar(state.clone(), *theme, on_action.clone())
}

#[derive(gpui::IntoElement)]
struct TopBar(ToolbarState, Theme, UiCallback);

impl gpui::RenderOnce for TopBar {
    fn render(self, window: &mut gpui::Window, _: &mut gpui::App) -> impl IntoElement {
        top_bar(&self.0, &self.1, &self.2, f32::from(window.viewport_size().width))
    }
}

pub(crate) fn top_bar(
    state: &ToolbarState,
    theme: &Theme,
    on_action: &UiCallback,
    width: f32,
) -> impl IntoElement + use<> {
    // The host may embed this pane in a small part of a wide window. Give
    // actions their own row before the title and mode tabs can crowd them out.
    let stacked = width > 0. && width < 740.;
    let tight = stacked && width < 420.;
    let t = *theme;
    let mut mode_tabs = div()
        .flex()
        .flex_row()
        .items_center()
        .flex_shrink_0()
        .gap(px(2.0));
    for (idx, &mode) in EditorMode::all().iter().enumerate() {
        let active = state.mode == mode;
        let cb = on_action.clone();
        let fg = if active { theme.text() } else { theme.dim() };
        let ic_color = if active { theme.accent() } else { theme.dim() };
        mode_tabs = mode_tabs.child(
            div()
                .id(("mode-tab", idx))
                .px_2()
                .py(px(3.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .flex_shrink_0()
                .whitespace_nowrap()
                .cursor_pointer()
                .bg(if active { theme.active() } else { theme.panel() })
                .border_b_2()
                .border_color(if active { theme.accent() } else { theme.panel() })
                .text_size(px(11.0))
                .text_color(fg)
                .hover(|s| s.bg(theme.hover()))
                .tooltip(tooltip(mode.tooltip_label(), Some(mode.shortcut()), t))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cb(UiAction::SwitchMode(mode), window, cx);
                })
                .child(icon(mode.icon()).size(px(14.0)).text_color(ic_color))
                .when((active && !tight) || width >= 1200., |tab| tab.child(mode.label())),
        );
    }

    let action_btn = |id: &'static str,
                      glyph: Icon,
                      label: Option<&'static str>,
                      tip: &'static str,
                      shortcut: Option<&'static str>,
                      action: UiAction,
                      accent: bool,
                      enabled: bool| {
        let cb = on_action.clone();
        let label = label.filter(|_| width >= 960.);
        let fg = if accent {
            theme.on_accent()
        } else if enabled {
            theme.text()
        } else {
            theme.faint()
        };
        div()
            .id(id)
            .px(px(if label.is_some() { 7. } else if tight { 4. } else { 5. }))
            .py(px(3.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .flex_shrink_0()
            .whitespace_nowrap()
            .cursor_pointer()
            .bg(if accent { theme.accent() } else { theme.raise() })
            .border_1()
            .border_color(if accent { theme.accent() } else { theme.line() })
            .text_size(px(11.0))
            .text_color(fg)
            .hover(|s| s.bg(if accent { theme.accent() } else { theme.hover() }))
            .tooltip(tooltip(tip, shortcut, t))
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cb(action.clone(), window, cx);
            })
            .child(icon(glyph).size(px(14.0)).text_color(fg))
            .when_some(label, |el, text| el.child(text))
    };

    let (check_icon, check_label) = match state.mode {
        EditorMode::Schematic => (Icon::Erc, "ERC"),
        EditorMode::Pcb => (Icon::Drc, "DRC"),
        _ => (Icon::Drc, "ERC/DRC"),
    };

    div()
        .h(px(if stacked { 60. } else { 34. }))
        .w_full()
        .flex_shrink_0()
        .flex()
        .when(stacked, |d| d.flex_col().justify_center().gap(px(4.)))
        .when(!stacked, |d| d.flex_row().items_center().justify_between().gap(px(8.)))
        .px(px(if tight { 4. } else { 8. }))
        .id("editor-top-bar")
        .overflow_x_scroll()
        .bg(theme.panel())
        .border_b_1()
        .border_color(theme.line())
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .min_w_0()
                .when(stacked, |row| row.w_full().justify_between())
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .id("editor-title")
                        .tooltip(tooltip(state.project_title.clone(), None, t))
                        .max_w(px(210.0))
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_size(px(12.0))
                        .text_color(theme.text())
                        .when(state.dirty, |el| {
                            el.child(
                                div()
                                    .w(px(6.0))
                                    .h(px(6.0))
                                    .flex_shrink_0()
                                    .bg(theme.accent()),
                            )
                        })
                        .child(div().min_w_0().truncate().child(SharedString::from(state.project_title.clone()))),
                )
                .child(mode_tabs),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .flex_shrink_0()
                .when(stacked, |row| row.w_full().justify_between())
                .gap(px(if tight { 2. } else { 4. }))
                .child(action_btn(
                    "tb-save",
                    Icon::Save,
                    Some("Save"),
                    "Save Document",
                    Some("Ctrl+S"),
                    UiAction::Save,
                    false,
                    true,
                ))
                .child(action_btn(
                    "tb-export",
                    Icon::Export,
                    Some("Export"),
                    "Export Manufacturing & Documentation Files",
                    Some("Ctrl+E"),
                    UiAction::OpenExportDialog,
                    false,
                    true,
                ))
                .when(matches!(state.mode, EditorMode::Pcb | EditorMode::Schematic), |el| {
                    el.child(action_btn("tb-print", Icon::Print, None, "Print", Some("Ctrl+P"), UiAction::ExecuteCommand("file.print".into()), false, true))
                })
                .when(!tight, |row| row.child(sep(theme)))
                .child(action_btn(
                    "tb-undo",
                    Icon::Undo,
                    None,
                    "Undo Last Action",
                    Some("Ctrl+Z"),
                    UiAction::Undo,
                    false,
                    state.can_undo,
                ))
                .child(action_btn(
                    "tb-redo",
                    Icon::Redo,
                    None,
                    "Redo Action",
                    Some("Ctrl+Shift+Z"),
                    UiAction::Redo,
                    false,
                    state.can_redo,
                ))
                .when(!tight, |row| row.child(sep(theme)))
                .when(state.mode == EditorMode::Schematic, |el| {
                    el.child(action_btn(
                        "tb-annotate",
                        Icon::Annotate,
                        None,
                        "Annotate Schematic References",
                        None,
                        UiAction::Annotate,
                        false,
                        true,
                    ))
                    .child(action_btn(
                        "tb-fields",
                        Icon::Table,
                        None,
                        "Symbol Fields Table",
                        None,
                        UiAction::ExecuteCommand("tools.bom".into()),
                        false,
                        true,
                    ))
                    .child(action_btn(
                        "tb-assign",
                        Icon::PlaceFootprint,
                        None,
                        "Assign Footprints",
                        None,
                        UiAction::ExecuteCommand("tools.assign_footprints".into()),
                        false,
                        true,
                    ))
                })
                .when(state.mode == EditorMode::Pcb, |el| {
                    el.child(action_btn(
                        "tb-board-setup",
                        Icon::Settings,
                        None,
                        "Board Setup",
                        None,
                        UiAction::OpenBoardSetup,
                        false,
                        true,
                    ))
                })
                .when(matches!(state.mode, EditorMode::Pcb | EditorMode::Schematic), |el| {
                    let tip = if state.mode == EditorMode::Pcb { "Go to the Selected Part in the Schematic" } else { "Go to the Selected Part on the Board" };
                    el.child(action_btn("tb-cross-probe", Icon::CrossProbe, None, tip, None, UiAction::CrossProbe, false, true))
                })
                .child(action_btn(
                    "tb-update-pcb",
                    Icon::UpdatePcb,
                    Some("PCB"),
                    "Update PCB from Schematic",
                    Some("F8"),
                    UiAction::UpdatePcbFromSchematic,
                    false,
                    true,
                ))
                .child(action_btn(
                    "tb-erc-drc",
                    check_icon,
                    Some(check_label),
                    "Toggle ERC / DRC Violations Panel",
                    None,
                    UiAction::TogglePanel(PanelId::ErcDrc),
                    false,
                    true,
                ))
                .when(!tight, |row| row.child(sep(theme)))
                .child(action_btn(
                    "tb-zoom-out",
                    Icon::ZoomOut,
                    None,
                    "Zoom Out",
                    Some("-"),
                    UiAction::ZoomOut,
                    false,
                    true,
                ))
                .child(action_btn(
                    "tb-zoom-fit",
                    Icon::ZoomFit,
                    None,
                    "Zoom to Fit Board / Sheet",
                    Some("Home"),
                    UiAction::ZoomFit,
                    false,
                    true,
                ))
                .child(action_btn(
                    "tb-zoom-in",
                    Icon::ZoomIn,
                    None,
                    "Zoom In",
                    Some("+"),
                    UiAction::ZoomIn,
                    false,
                    true,
                ))
                .child(action_btn(
                    "tb-cmd",
                    Icon::Command,
                    Some("Cmd"),
                    "Open Command Palette",
                    Some("Ctrl+K"),
                    UiAction::OpenCommandPalette,
                    true,
                    true,
                )),
        )
}

/// Render the left vertical EDA tool rail.
pub fn render_tool_rail(
    state: &ToolbarState,
    theme: &Theme,
    on_action: &UiCallback,
) -> impl IntoElement {
    let t = *theme;
    let tools = ToolKind::tools_for_mode(state.mode);
    let mut rail = div()
        .id("tool-rail-scroll")
        .w(px(44.0))
        .flex_shrink_0()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .items_center()
        .py_1()
        .gap(px(3.0))
        .bg(theme.panel())
        .border_r_1()
        .border_color(theme.line());

    for (idx, &tool) in tools.iter().enumerate() {
        let active = state.active_tool == tool;
        let cb = on_action.clone();
        let ic_color = if active { theme.accent() } else { theme.text() };
        rail = rail.child(
            div()
                .id(("tool-rail-btn", idx))
                .w(px(36.0))
                .py(px(5.0))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(2.0))
                .flex_shrink_0()
                .cursor_pointer()
                .bg(if active { theme.active() } else { theme.panel() })
                .border_1()
                .border_l_2()
                .border_color(if active { theme.accent() } else { theme.panel() })
                .hover(|s| s.bg(theme.hover()))
                .tooltip(tooltip(if tool == ToolKind::RuleArea && state.mode == EditorMode::Schematic { "Draw Rule Area" } else { tool.label() }, Some(tool.hotkey(state.mode)), t))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cb(UiAction::SelectTool(tool), window, cx);
                })
                .child(icon(tool.icon()).size(px(16.0)).text_color(ic_color))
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
                        .child(tool.hotkey(state.mode).replace("Ctrl+", "^").replace("Shift+", "⇧")),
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

    #[test]
    fn editor_modes_expose_shortcuts_and_tooltips() {
        for &mode in EditorMode::all() {
            assert!(!mode.shortcut().is_empty());
            assert!(!mode.tooltip_label().is_empty());
        }
        assert!(EditorMode::Viewer3D.tooltip_label().contains("SexyRendr"));
    }
}
