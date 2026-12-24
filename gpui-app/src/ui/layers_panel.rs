//! KiCad Appearance Manager: Layers, Objects, and Nets visibility & presets.

use gpui::{MouseButton, SharedString, div, prelude::*, px, relative, rgb};

use crate::canvas::class;
use crate::theme::{Theme, layer_color_u32};
use crate::ui::{PanelId, Icon, UiAction, UiCallback, icon, tooltip};

/// Active tab in the Appearance Manager.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AppearanceTab {
    #[default]
    Layers,
    Objects,
    Nets,
}

/// Quick layer visibility presets matching KiCad's Appearance Manager.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerPreset {
    All,
    FrontOnly,
    BackOnly,
    CopperOnly,
    Assembly,
}

impl LayerPreset {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::FrontOnly => "Front",
            Self::BackOnly => "Back",
            Self::CopperOnly => "Copper",
            Self::Assembly => "Fab",
        }
    }
}

/// A single PCB or schematic layer row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerEntry {
    pub name: String,
    pub color: u32,
    pub visible: bool,
    pub is_copper: bool,
    pub is_front: bool,
    pub is_back: bool,
}

impl LayerEntry {
    pub fn new(name: impl Into<String>, is_copper: bool, is_front: bool, is_back: bool) -> Self {
        let name = name.into();
        let color = layer_color_u32(&name);
        Self {
            name,
            color,
            visible: true,
            is_copper,
            is_front,
            is_back,
        }
    }
}

/// Object-category visibility toggle (Tracks, Pads, Vias, Zones, etc.).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectVisibility {
    pub name: String,
    pub visible: bool,
    /// Its `canvas::class` bit.
    pub class: u16,
}

impl ObjectVisibility {
    pub fn new(name: impl Into<String>, class: u16, visible: bool) -> Self {
        Self {
            name: name.into(),
            visible,
            class,
        }
    }
}

/// A net entry for net highlighting and visibility inspection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetEntry {
    pub name: String,
    pub pad_count: usize,
    /// Connections still to be made.
    pub unrouted: usize,
    pub color: Option<u32>,
}

/// State of the Appearance Manager panel.
#[derive(Debug, Clone)]
pub struct LayersPanelState {
    pub tab: AppearanceTab,
    pub layers: Vec<LayerEntry>,
    pub active_layer: String,
    pub objects: Vec<ObjectVisibility>,
    pub nets: Vec<NetEntry>,
    pub highlighted_net: Option<String>,
}

impl LayersPanelState {
    pub fn new_pcb() -> Self {
        Self {
            tab: AppearanceTab::Layers,
            layers: default_pcb_layers(),
            active_layer: "F.Cu".to_string(),
            objects: objects(true, 0),
            nets: Vec::new(),
            highlighted_net: None,
        }
    }

    pub fn new_schematic() -> Self {
        Self {
            tab: AppearanceTab::Layers,
            layers: default_schematic_layers(),
            active_layer: "Wires".to_string(),
            objects: objects(false, 0),
            nets: Vec::new(),
            highlighted_net: None,
        }
    }

    pub fn toggle_layer(&mut self, name: &str) -> bool {
        if let Some(layer) = self.layers.iter_mut().find(|l| l.name == name) {
            layer.visible = !layer.visible;
            true
        } else {
            false
        }
    }

    pub fn set_active_layer(&mut self, name: &str) -> bool {
        if let Some(layer) = self.layers.iter_mut().find(|l| l.name == name) {
            layer.visible = true;
            self.active_layer = name.to_string();
            true
        } else {
            false
        }
    }

    pub fn toggle_object(&mut self, name: &str) -> bool {
        if let Some(obj) = self.objects.iter_mut().find(|o| o.name == name) {
            obj.visible = !obj.visible;
            true
        } else {
            false
        }
    }

    pub fn is_layer_visible(&self, name: &str) -> bool {
        self.layers
            .iter()
            .find(|l| l.name == name)
            .map(|l| l.visible)
            .unwrap_or(true)
    }

    pub fn apply_preset(&mut self, preset: LayerPreset) {
        for layer in &mut self.layers {
            layer.visible = match preset {
                LayerPreset::All => true,
                LayerPreset::FrontOnly => layer.is_front || layer.name == "Edge.Cuts",
                LayerPreset::BackOnly => layer.is_back || layer.name == "Edge.Cuts",
                LayerPreset::CopperOnly => layer.is_copper || layer.name == "Edge.Cuts",
                LayerPreset::Assembly => {
                    matches!(
                        layer.name.as_str(),
                        "Edge.Cuts"
                            | "F.Fab"
                            | "B.Fab"
                            | "F.CrtYd"
                            | "B.CrtYd"
                            | "F.SilkS"
                            | "B.SilkS"
                    )
                }
            };
        }
    }
}

impl Default for LayersPanelState {
    fn default() -> Self {
        Self::new_pcb()
    }
}

pub fn default_pcb_layers() -> Vec<LayerEntry> {
    vec![
        LayerEntry::new("F.Cu", true, true, false),
        LayerEntry::new("In1.Cu", true, false, false),
        LayerEntry::new("In2.Cu", true, false, false),
        LayerEntry::new("B.Cu", true, false, true),
        LayerEntry::new("F.SilkS", false, true, false),
        LayerEntry::new("B.SilkS", false, false, true),
        LayerEntry::new("F.Fab", false, true, false),
        LayerEntry::new("B.Fab", false, false, true),
        LayerEntry::new("F.CrtYd", false, true, false),
        LayerEntry::new("B.CrtYd", false, false, true),
        LayerEntry::new("F.Mask", false, true, false),
        LayerEntry::new("B.Mask", false, false, true),
        LayerEntry::new("F.Paste", false, true, false),
        LayerEntry::new("B.Paste", false, false, true),
        LayerEntry::new("Edge.Cuts", false, true, true),
        LayerEntry::new("User.Drawings", false, false, false),
        LayerEntry::new("User.Comments", false, false, false),
    ]
}

pub fn default_schematic_layers() -> Vec<LayerEntry> {
    vec![
        LayerEntry::new("Wires", false, true, false),
        LayerEntry::new("Buses", false, true, false),
        LayerEntry::new("Symbols", false, true, false),
        LayerEntry::new("Labels", false, true, false),
        LayerEntry::new("Power", false, true, false),
        LayerEntry::new("Sheets", false, true, false),
        LayerEntry::new("Notes", false, true, false),
    ]
}

/// The kinds of things a board or a schematic can hide, with what is hidden now.
pub fn objects(board: bool, veiled: u16) -> Vec<ObjectVisibility> {
    let of_board = [
        ("Tracks", class::TRACKS),
        ("Vias", class::VIAS),
        ("Pads", class::PADS),
        ("Zones", class::ZONES),
        ("Footprints front", class::FRONT),
        ("Footprints back", class::BACK),
        ("References", class::REFERENCES),
        ("Values", class::VALUES),
        ("Footprint text", class::TEXT),
        ("Pictures", class::IMAGES),
        ("Ratsnest", class::RATSNEST),
        ("DRC markers", class::MARKERS),
    ];
    let shown: &[_] = if board { &of_board } else { &[("ERC markers", class::MARKERS)] };
    shown.iter().chain(&[("Grid", class::GRID)]).map(|&(name, bit)| ObjectVisibility::new(name, bit, veiled & bit == 0)).collect()
}

pub fn veiled(objects: &[ObjectVisibility]) -> u16 {
    objects.iter().filter(|o| !o.visible).map(|o| o.class).sum()
}

/// Render the Appearance Manager panel (Layers / Objects / Nets).
pub fn render_layers_panel(
    state: &LayersPanelState,
    theme: &Theme,
    on_action: &UiCallback,
) -> impl IntoElement {
    let t = *theme;
    let tab_btn = |id: &'static str, tab: AppearanceTab, glyph: Icon, label: &'static str| {
        let active = state.tab == tab;
        let cb = on_action.clone();
        let fg = if active { theme.text() } else { theme.dim() };
        let ic_color = if active { theme.accent() } else { theme.dim() };
        div()
            .id(id)
            .flex_1()
            .py_1()
            .px_1()
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .gap_1()
            .whitespace_nowrap()
            .cursor_pointer()
            .bg(if active { theme.raise() } else { theme.panel() })
            .border_b_2()
            .border_color(if active { theme.accent() } else { theme.line() })
            .text_size(px(11.0))
            .text_color(fg)
            .hover(|s| s.bg(theme.hover()))
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cb(UiAction::SetAppearanceTab(tab), window, cx);
            })
            .child(icon(glyph).size(px(13.0)).text_color(ic_color))
            .child(label)
    };

    let mut body = div().flex_1().min_h_0().flex().flex_col().overflow_hidden();

    match state.tab {
        AppearanceTab::Layers => {
            // Quick preset buttons
            let mut preset_bar = div()
                .flex()
                .flex_row()
                .gap_1()
                .px_2()
                .py_1()
                .border_b_1()
                .border_color(theme.line())
                .bg(theme.bg());

            for (idx, preset) in [
                LayerPreset::All,
                LayerPreset::FrontOnly,
                LayerPreset::BackOnly,
                LayerPreset::CopperOnly,
                LayerPreset::Assembly,
            ]
            .into_iter()
            .enumerate()
            {
                let cb = on_action.clone();
                preset_bar = preset_bar.child(
                    div()
                        .id(("layer-preset", idx))
                        .px_1()
                        .py(px(2.0))
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .bg(theme.raise())
                        .border_1()
                        .border_color(theme.line())
                        .cursor_pointer()
                        .text_size(px(10.0))
                        .text_color(theme.dim())
                        .hover(|s| s.bg(theme.hover()).text_color(theme.text()))
                        .tooltip(tooltip(format!("Preset: {}", preset.label()), None, t))
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            cb(UiAction::ApplyLayerPreset(preset), window, cx);
                        })
                        .child(preset.label()),
                );
            }
            body = body.child(preset_bar);

            let mut list = div()
                .id("layers-panel-layers-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .py_1();
            for layer in &state.layers {
                let is_active = layer.name == state.active_layer;
                let name_for_active = layer.name.clone();
                let name_for_vis = layer.name.clone();
                let cb_active = on_action.clone();
                let cb_vis = on_action.clone();

                let row = div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px_2()
                    .py(px(3.0))
                    .bg(if is_active {
                        theme.active()
                    } else {
                        theme.panel()
                    })
                    .hover(|s| s.bg(theme.hover()))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                cb_active(
                                    UiAction::SetActiveLayer(name_for_active.clone()),
                                    window,
                                    cx,
                                );
                            })
                            .child(
                                div()
                                    .w(px(12.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .flex_shrink_0()
                                    .when(is_active, |el| {
                                        el.child(
                                            icon(Icon::ChevronRight)
                                                .size(px(12.0))
                                                .text_color(theme.accent()),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .w(px(10.0))
                                    .h(px(10.0))
                                    .flex_shrink_0()
                                    .bg(rgb(layer.color))
                                    .border_1()
                                    .border_color(theme.line()),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(px(11.0))
                                    .text_color(if layer.visible {
                                        theme.text()
                                    } else {
                                        theme.faint()
                                    })
                                    .child(SharedString::from(layer.name.clone())),
                            ),
                    )
                    .child(
                        div()
                            .px_1()
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_shrink_0()
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                cb_vis(
                                    UiAction::ToggleLayerVisibility(name_for_vis.clone()),
                                    window,
                                    cx,
                                );
                            })
                            .child(
                                icon(if layer.visible {
                                    Icon::Eye
                                } else {
                                    Icon::EyeOff
                                })
                                .size(px(14.0))
                                .text_color(if layer.visible {
                                    theme.accent()
                                } else {
                                    theme.faint()
                                }),
                            ),
                    );
                list = list.child(row);
            }
            body = body.child(list);
        }
        AppearanceTab::Objects => {
            let mut list = div()
                .id("layers-panel-objects-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .py_1();
            for obj in &state.objects {
                let name = obj.name.clone();
                let cb = on_action.clone();
                list = list.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .px_2()
                        .py(px(3.0))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.hover()))
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            cb(UiAction::ToggleObjectVisibility(name.clone()), window, cx);
                        })
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(if obj.visible {
                                    theme.text()
                                } else {
                                    theme.faint()
                                })
                                .child(SharedString::from(obj.name.clone())),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    icon(if obj.visible {
                                        Icon::Eye
                                    } else {
                                        Icon::EyeOff
                                    })
                                    .size(px(14.0))
                                    .text_color(if obj.visible {
                                        theme.accent()
                                    } else {
                                        theme.faint()
                                    }),
                                ),
                        ),
                );
            }
            body = body.child(list);
        }
        AppearanceTab::Nets => {
            let mut list = div()
                .id("layers-panel-nets-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .py_1();
            let cb = on_action.clone();
            let hover = theme.hover();
            list = list.child(
                div()
                    .id("open-net-inspector")
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .py(px(3.0))
                    .border_b_1()
                    .border_color(theme.line())
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .text_size(px(10.0))
                    .text_color(theme.accent())
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cb(UiAction::TogglePanel(PanelId::NetInspector), window, cx);
                    })
                    .child(icon(Icon::Nets).size(px(12.0)).text_color(theme.accent()))
                    .child("Lengths, vias and classes"),
            );
            if state.highlighted_net.is_some() {
                let cb = on_action.clone();
                list = list.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .px_2()
                        .py(px(3.0))
                        .border_b_1()
                        .border_color(theme.line())
                        .cursor_pointer()
                        .text_size(px(10.0))
                        .text_color(theme.accent())
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            cb(UiAction::HighlightNet(None), window, cx);
                        })
                        .child(icon(Icon::Close).size(px(12.0)).text_color(theme.accent()))
                        .child("Clear net highlight"),
                );
            }
            if state.nets.is_empty() {
                list = list.child(
                    div()
                        .px_2()
                        .py_2()
                        .text_size(px(11.0))
                        .text_color(theme.faint())
                        .child("No nets loaded"),
                );
            } else {
                for net in &state.nets {
                    let selected = state.highlighted_net.as_deref() == Some(net.name.as_str());
                    let next_net = if selected {
                        None
                    } else {
                        Some(net.name.clone())
                    };
                    let cb = on_action.clone();
                    list = list.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .px_2()
                            .py(px(3.0))
                            .cursor_pointer()
                            .bg(if selected {
                                theme.active()
                            } else {
                                theme.panel()
                            })
                            .hover(|s| s.bg(theme.hover()))
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                cb(UiAction::HighlightNet(next_net.clone()), window, cx);
                            })
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .w(px(8.0))
                                            .h(px(8.0))
                                            .bg(rgb(net.color.unwrap_or(theme.accent))),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(theme.text())
                                            .child(SharedString::from(crate::engine::net_shown(&net.name))),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(theme.faint())
                                    .flex()
                                    .flex_shrink_0()
                                    .gap_2()
                                    .when(net.unrouted > 0, |d| {
                                        d.child(div().text_color(theme.warn()).child(SharedString::from(format!("{} open", net.unrouted))))
                                    })
                                    .child(SharedString::from(match net.pad_count {
                                        1 => "1 pad".into(),
                                        n => format!("{n} pads"),
                                    })),
                            ),
                    );
                }
            }
            body = body.child(list);
        }
    }

    div()
        .w(px(248.0))
        .flex_1()
        .min_h_0()
        .max_h(relative(0.45))
        .flex()
        .flex_col()
        .overflow_hidden()
        .bg(theme.panel())
        .border_l_1()
        .border_color(theme.line())
        .child(
            div()
                .flex()
                .flex_row()
                .child(tab_btn("tab-layers", AppearanceTab::Layers, Icon::Layers, "Layers"))
                .child(tab_btn("tab-objects", AppearanceTab::Objects, Icon::Objects, "Objects"))
                .child(tab_btn("tab-nets", AppearanceTab::Nets, Icon::Nets, "Nets")),
        )
        .child(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_presets_filter_expected_layers() {
        let mut state = LayersPanelState::new_pcb();
        state.apply_preset(LayerPreset::CopperOnly);
        assert!(state.is_layer_visible("F.Cu"));
        assert!(state.is_layer_visible("B.Cu"));
        assert!(state.is_layer_visible("Edge.Cuts"));
        assert!(!state.is_layer_visible("F.SilkS"));
        assert!(!state.is_layer_visible("F.Fab"));

        state.apply_preset(LayerPreset::FrontOnly);
        assert!(state.is_layer_visible("F.Cu"));
        assert!(state.is_layer_visible("F.SilkS"));
        assert!(!state.is_layer_visible("B.Cu"));
        assert!(state.is_layer_visible("Edge.Cuts"));

        state.apply_preset(LayerPreset::All);
        assert!(state.layers.iter().all(|l| l.visible));
    }

    #[test]
    fn activating_hidden_layer_makes_it_visible() {
        let mut state = LayersPanelState::new_pcb();
        state.toggle_layer("B.Cu");
        assert!(!state.is_layer_visible("B.Cu"));
        assert!(state.set_active_layer("B.Cu"));
        assert!(state.is_layer_visible("B.Cu"));
        assert_eq!(state.active_layer, "B.Cu");
    }
}
