//! Native GPUI chrome and panels for the KiCad Blood editor.
//!
//! All panels are pure-data views that render from `UiState` (or their own slice structs)
//! and emit `UiAction` values through a single `UiCallback`, keeping UI logic testable
//! and decoupled from `KicadBloodPane` and Blood FFI internals.

pub mod command_palette;
pub mod erc_drc_panel;
pub mod export_dialog;
pub mod icons;
pub mod layers_panel;
pub mod net_inspector;
pub mod plan_panel;
pub mod properties_panel;
pub mod review_banner;
pub mod selection_filter;
pub mod status_bar;
pub mod toolbar;

use std::rc::Rc;

use gpui::{AnyView, App, Context, Render, SharedString, Window, div, prelude::*, px};

use crate::theme::Theme;

/// Square-cornered tooltip view with label and optional keyboard shortcut badge.
pub struct UiTooltip {
    label: SharedString,
    shortcut: Option<SharedString>,
    theme: Theme,
}

impl Render for UiTooltip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .px_2()
            .py(px(3.0))
            .bg(self.theme.raise())
            .border_1()
            .border_color(self.theme.rule())
            .text_size(px(11.0))
            .text_color(self.theme.text())
            .whitespace_nowrap()
            .child(self.label.clone())
            .when_some(self.shortcut.clone(), |el, key| {
                el.child(
                    div()
                        .px(px(4.0))
                        .py(px(1.0))
                        .bg(self.theme.bg())
                        .border_1()
                        .border_color(self.theme.line())
                        .text_size(px(10.0))
                        .text_color(self.theme.accent())
                        .child(key),
                )
            })
    }
}

/// Build a GPUI tooltip closure showing `label` and an optional shortcut keycap.
pub fn tooltip(
    label: impl Into<SharedString>,
    shortcut: Option<&'static str>,
    theme: Theme,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let label = label.into();
    let shortcut = shortcut
        .filter(|s| !s.is_empty())
        .map(SharedString::from);
    move |_window, cx| {
        let label = label.clone();
        let shortcut = shortcut.clone();
        cx.new(move |_| UiTooltip {
            label,
            shortcut,
            theme,
        })
        .into()
    }
}

pub use command_palette::{CommandEntry, CommandPaletteState, default_commands, filter_commands};
pub use erc_drc_panel::{
    ErcDrcPanelState, ViolationEntry, ViolationFilter, ViolationKind, ViolationSeverity,
};
pub use export_dialog::{ExportDialogState, ExportFormat};
pub use icons::{Assets as IconAssets, Icon, icon, icon_button, load as load_icon_asset};
pub use layers_panel::{
    AppearanceTab, LayerEntry, LayerPreset, LayersPanelState, NetEntry, ObjectVisibility,
    default_pcb_layers, default_schematic_layers,
};
pub use properties_panel::{
    PropertyField, PropertyValue, PropertiesPanelState, SelectedItemSummary,
};
pub use review_banner::{
    REVIEW_DIM_STEPS, ReviewBannerCallout, ReviewBannerNet, ReviewBannerState,
    render_review_banner,
};
pub use selection_filter::{FilterCategory, SelectionFilterState};
pub use status_bar::{GridStyle, IpcStatus, StartupTimings, StatusBarState, format_coord};
pub use toolbar::{EditorMode, ToolKind, ToolbarState};

/// Callback invoked by any panel when the user triggers an action.
pub type UiCallback = Rc<dyn Fn(UiAction, &mut Window, &mut App)>;

/// All user actions emitted by the editor chrome and dockable panels.
#[derive(Debug, Clone, PartialEq)]
pub enum UiAction {
    // Workspace / Editor modes
    SwitchMode(EditorMode),
    SelectTool(ToolKind),

    // Layer & Appearance Manager
    SetAppearanceTab(AppearanceTab),
    ToggleLayerVisibility(String),
    SetActiveLayer(String),
    ApplyLayerPreset(LayerPreset),
    ToggleObjectVisibility(String),
    HighlightNet(Option<String>),
    SortNets(net_inspector::NetColumn),
    /// Begin to type the net inspector's filter.
    FilterNets,

    // Routing plan
    /// The board steps back and clicks pick plan items, or again.
    TogglePlanView,
    HidePlanDone,
    /// Picks an item of the plan and shows it. With `add` it joins what is picked.
    PickPlanItem { id: String, add: bool },
    /// Only a click or a key of the person's makes one of these.
    DecidePlan(crate::plan::Decision),
    /// Begin to draw, or to write.
    DrawPlan { plane: bool },
    AddPlanNote,
    /// Asks which nets of the picked corridor go into a group of their own.
    SplitPlanGroup,
    /// Takes back the person's last change of the plan, or makes it again.
    StepPlan { again: bool },
    /// Routes what is approved, compares the plan with the board, or ends either.
    RunPlan(crate::plan::Run),

    // Properties Inspector
    SetProperty {
        item_id: u64,
        key: String,
        value: PropertyValue,
    },
    EditProperty {
        item_id: u64,
        key: String,
        value: String,
    },

    // Selection Filter
    ToggleSelectionFilter(FilterCategory),
    SetAllSelectionFilters(bool),

    // Command Palette
    OpenCommandPalette,
    CloseCommandPalette,
    SetPaletteQuery(String),
    ExecuteCommand(String),

    // ERC / DRC Panel
    RunErc,
    RunDrc,
    SetViolationFilter(ViolationFilter),
    FocusViolation {
        id: u64,
        x_mm: f64,
        y_mm: f64,
    },

    // Status Bar / Viewport controls
    ToggleUnits,
    CycleGrid,
    SetGridMm(f64),
    ToggleGridStyle,
    ZoomFit,
    ZoomIn,
    ZoomOut,

    // Top-level document actions
    Undo,
    Redo,
    Save,
    SaveAs,
    OpenExportDialog,
    CloseExportDialog,
    Export(ExportFormat),
    Annotate,
    UpdatePcbFromSchematic,
    OpenBoardSetup,
    /// From the part selected to the same part on the board, or in the schematic.
    CrossProbe,
    NextTheme,
    TogglePanel(PanelId),

    // Intermediate Review Views (`review-view`)
    ClearReviewFocus,
    ZoomToReviewFocus,
    ToggleReviewNet(String),
    CycleReviewDim,
    ToggleReviewCallouts,
    FocusReviewCallout {
        id: u64,
        x_mm: f64,
        y_mm: f64,
    },
}

/// Dockable panel identifiers for show/hide toggles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PanelId {
    Layers,
    Properties,
    SelectionFilter,
    ErcDrc,
    NetInspector,
    Plan,
}

/// Combined state for all UI chrome and panels, held by `KicadBloodPane`.
#[derive(Debug, Clone)]
pub struct UiState {
    pub toolbar: ToolbarState,
    pub layers: LayersPanelState,
    pub properties: PropertiesPanelState,
    pub selection_filter: SelectionFilterState,
    pub command_palette: CommandPaletteState,
    pub export_dialog: ExportDialogState,
    /// The check of the page on screen, and the other page's.
    pub erc_drc: ErcDrcPanelState,
    other_check: ErcDrcPanelState,
    pub status_bar: StatusBarState,
    pub review_banner: ReviewBannerState,
    pub show_layers: bool,
    pub show_properties: bool,
    pub show_selection_filter: bool,
    pub show_erc_drc: bool,
    pub nets: net_inspector::NetInspectorState,
    pub plan: plan_panel::PlanPanelState,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            toolbar: ToolbarState::default(),
            layers: LayersPanelState::new_pcb(),
            properties: PropertiesPanelState::default(),
            selection_filter: SelectionFilterState::default(),
            command_palette: CommandPaletteState::default(),
            export_dialog: ExportDialogState::default(),
            erc_drc: ErcDrcPanelState::default(),
            other_check: ErcDrcPanelState { kind: ViolationKind::Erc, ..Default::default() },
            status_bar: StatusBarState::default(),
            review_banner: ReviewBannerState::default(),
            show_layers: true,
            show_properties: true,
            show_selection_filter: true,
            show_erc_drc: false,
            nets: Default::default(),
            plan: Default::default(),
        }
    }
}

impl UiState {
    pub fn show_check(&mut self, kind: ViolationKind) {
        if self.erc_drc.kind != kind {
            std::mem::swap(&mut self.erc_drc, &mut self.other_check);
        }
    }
    /// Drops the results of a document that is no longer open.
    pub fn forget_check(&mut self, kind: ViolationKind) {
        let check = if self.erc_drc.kind == kind { &mut self.erc_drc } else { &mut self.other_check };
        *check = ErcDrcPanelState { kind, filter: check.filter, ..Default::default() };
    }
    /// Apply pure UI-local state transitions for a `UiAction`.
    /// Returns `true` if the action mutated UI state (callers also forward engine mutations to Blood).
    pub fn apply_local(&mut self, action: &UiAction) -> bool {
        match action {
            UiAction::SwitchMode(mode) => {
                self.toolbar.mode = *mode;
                self.toolbar.active_tool = ToolKind::Select;
                match mode {
                    EditorMode::Schematic | EditorMode::Symbol => {
                        self.layers.layers = default_schematic_layers();
                        self.layers.active_layer = "Wires".to_string();
                        self.status_bar.active_layer = "Wires".to_string();
                    }
                    EditorMode::Pcb | EditorMode::Footprint => {
                        self.layers.layers = default_pcb_layers();
                        self.layers.active_layer = "F.Cu".to_string();
                        self.status_bar.active_layer = "F.Cu".to_string();
                    }
                    EditorMode::Project | EditorMode::Viewer3D => {}
                }
                true
            }
            UiAction::SelectTool(tool) => {
                self.toolbar.active_tool = *tool;
                self.status_bar.active_tool = tool.status_hint().to_string();
                true
            }
            UiAction::SetAppearanceTab(tab) => {
                self.layers.tab = *tab;
                true
            }
            UiAction::ToggleLayerVisibility(name) => self.layers.toggle_layer(name),
            UiAction::SetActiveLayer(name) => {
                if self.layers.set_active_layer(name) {
                    self.status_bar.active_layer = name.clone();
                    true
                } else {
                    false
                }
            }
            UiAction::ApplyLayerPreset(preset) => {
                self.layers.apply_preset(*preset);
                true
            }
            UiAction::ToggleObjectVisibility(name) => self.layers.toggle_object(name),
            UiAction::HighlightNet(net) => {
                self.layers.highlighted_net = net.clone();
                true
            }
            UiAction::SortNets(column) => {
                self.nets.sort_by(*column);
                true
            }
            UiAction::FilterNets => {
                self.nets.typing = true;
                true
            }
            UiAction::HidePlanDone => {
                self.plan.hide_done = !self.plan.hide_done;
                true
            }
            UiAction::ToggleSelectionFilter(cat) => {
                self.selection_filter.toggle(*cat);
                true
            }
            UiAction::SetAllSelectionFilters(enabled) => {
                self.selection_filter.set_all(*enabled);
                true
            }
            UiAction::OpenCommandPalette => {
                self.command_palette.open();
                true
            }
            UiAction::CloseCommandPalette => {
                self.command_palette.close();
                true
            }
            UiAction::SetPaletteQuery(q) => {
                self.command_palette.set_query(q.clone());
                true
            }
            UiAction::ExecuteCommand(_) => {
                self.command_palette.close();
                true
            }
            UiAction::OpenExportDialog => {
                self.export_dialog.is_open = true;
                true
            }
            UiAction::CloseExportDialog => {
                self.export_dialog.close();
                true
            }
            UiAction::SetViolationFilter(filter) => {
                self.erc_drc.filter = *filter;
                true
            }
            UiAction::FocusViolation { id, .. } => {
                self.erc_drc.selected_id = Some(*id);
                true
            }
            UiAction::ToggleUnits => {
                self.status_bar.use_mils = !self.status_bar.use_mils;
                true
            }
            UiAction::CycleGrid => {
                self.status_bar.cycle_grid();
                true
            }
            UiAction::SetGridMm(g) => {
                self.status_bar.grid_mm = *g;
                true
            }
            UiAction::ToggleGridStyle => {
                self.status_bar.grid_style = self.status_bar.grid_style.toggle();
                true
            }
            UiAction::TogglePanel(panel) => {
                match panel {
                    PanelId::Layers => self.show_layers = !self.show_layers,
                    PanelId::Properties => self.show_properties = !self.show_properties,
                    PanelId::SelectionFilter => {
                        self.show_selection_filter = !self.show_selection_filter
                    }
                    PanelId::ErcDrc => self.show_erc_drc = !self.show_erc_drc,
                    PanelId::NetInspector => {
                        self.nets.is_open = !self.nets.is_open;
                        self.nets.typing = false;
                    }
                    PanelId::Plan => {
                        self.plan.is_open = !self.plan.is_open;
                        self.plan.alone = false;
                    }
                }
                true
            }
            UiAction::ClearReviewFocus => {
                self.review_banner.clear();
                true
            }
            UiAction::ToggleReviewNet(name) => self.review_banner.toggle_net(name),
            UiAction::CycleReviewDim => {
                self.review_banner.cycle_dim();
                true
            }
            UiAction::ToggleReviewCallouts => {
                self.review_banner.toggle_callouts_drawer();
                true
            }
            UiAction::FocusReviewCallout { id, .. } => {
                self.review_banner.selected_callout = Some(*id);
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_state_switches_modes_and_syncs_layers() {
        let mut state = UiState::default();
        assert_eq!(state.toolbar.mode, EditorMode::Pcb);
        assert_eq!(state.layers.active_layer, "F.Cu");

        state.apply_local(&UiAction::SwitchMode(EditorMode::Schematic));
        assert_eq!(state.toolbar.mode, EditorMode::Schematic);
        assert_eq!(state.layers.active_layer, "Wires");
        assert_eq!(state.status_bar.active_layer, "Wires");
    }

    #[test]
    fn ui_state_toggles_units_grid_and_panels() {
        let mut state = UiState::default();
        assert!(!state.status_bar.use_mils);
        state.apply_local(&UiAction::ToggleUnits);
        assert!(state.status_bar.use_mils);

        let initial_grid = state.status_bar.grid_mm;
        state.apply_local(&UiAction::CycleGrid);
        assert_ne!(state.status_bar.grid_mm, initial_grid);

        assert!(!state.show_erc_drc);
        state.apply_local(&UiAction::TogglePanel(PanelId::ErcDrc));
        assert!(state.show_erc_drc);
    }
}
