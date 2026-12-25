//! KiCad Selection Filter panel.
//!
//! Controls which item categories participate in click & marquee hit-testing.

use std::collections::BTreeSet;

use gpui::{MouseButton, SharedString, div, prelude::*, px};

use crate::theme::Theme;
use crate::ui::{EditorMode, Icon, UiAction, UiCallback, icon, tooltip};

/// Filterable EDA object categories.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FilterCategory {
    Footprints,
    Pads,
    Tracks,
    Vias,
    Zones,
    Symbols,
    Pins,
    Wires,
    Labels,
    Graphics,
    Text,
    LockedItems,
}

impl FilterCategory {
    pub fn label(self) -> &'static str {
        match self {
            Self::Footprints => "Footprints",
            Self::Pads => "Pads",
            Self::Tracks => "Tracks",
            Self::Vias => "Vias",
            Self::Zones => "Zones",
            Self::Symbols => "Symbols",
            Self::Pins => "Pins",
            Self::Wires => "Wires & Buses",
            Self::Labels => "Labels",
            Self::Graphics => "Graphics",
            Self::Text => "Text",
            Self::LockedItems => "Locked Items",
        }
    }

    pub fn pcb_categories() -> &'static [Self] {
        &[
            Self::Footprints,
            Self::Pads,
            Self::Tracks,
            Self::Vias,
            Self::Zones,
            Self::Graphics,
            Self::Text,
            Self::LockedItems,
        ]
    }

    pub fn schematic_categories() -> &'static [Self] {
        &[
            Self::Symbols,
            Self::Pins,
            Self::Wires,
            Self::Labels,
            Self::Graphics,
            Self::Text,
        ]
    }
}

/// Active selection filter set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectionFilterState {
    enabled: BTreeSet<FilterCategory>,
}

impl Default for SelectionFilterState {
    fn default() -> Self {
        let mut enabled = BTreeSet::new();
        for &cat in FilterCategory::pcb_categories()
            .iter()
            .chain(FilterCategory::schematic_categories().iter())
        {
            if cat != FilterCategory::LockedItems {
                enabled.insert(cat);
            }
        }
        Self { enabled }
    }
}

impl SelectionFilterState {
    pub fn is_enabled(&self, cat: FilterCategory) -> bool {
        self.enabled.contains(&cat)
    }

    pub fn toggle(&mut self, cat: FilterCategory) {
        if !self.enabled.remove(&cat) {
            self.enabled.insert(cat);
        }
    }

    pub fn set_all(&mut self, enable: bool) {
        self.enabled.clear();
        if enable {
            for &cat in FilterCategory::pcb_categories()
                .iter()
                .chain(FilterCategory::schematic_categories().iter())
            {
                self.enabled.insert(cat);
            }
        }
    }

    /// Check whether a hit-test item kind string (e.g. `"track"`, `"pad"`, `"symbol"`) passes.
    pub fn allows_kind(&self, kind: &str, locked: bool) -> bool {
        if locked && !self.is_enabled(FilterCategory::LockedItems) {
            return false;
        }
        let cat = match kind {
            "footprint" => FilterCategory::Footprints,
            "pad" => FilterCategory::Pads,
            "track" | "arc" => FilterCategory::Tracks,
            "via" => FilterCategory::Vias,
            "zone" => FilterCategory::Zones,
            "symbol" | "sheet" => FilterCategory::Symbols,
            "pin" | "sheet_pin" => FilterCategory::Pins,
            "wire" | "bus" | "junction" => FilterCategory::Wires,
            "label" | "global_label" | "hierarchical_label" => FilterCategory::Labels,
            "text" | "fp_text" => FilterCategory::Text,
            _ => FilterCategory::Graphics,
        };
        self.is_enabled(cat)
    }
}

/// Render the Selection Filter dock section.
pub fn render_selection_filter(
    state: &SelectionFilterState,
    mode: EditorMode,
    theme: &Theme,
    on_action: &UiCallback,
) -> impl IntoElement {
    let categories = match mode {
        EditorMode::Schematic | EditorMode::Symbol => FilterCategory::schematic_categories(),
        _ => FilterCategory::pcb_categories(),
    };

    let t = *theme;
    let enabled_count = categories.iter().filter(|&&c| state.is_enabled(c)).count();
    let count_badge = format!("{}/{}", enabled_count, categories.len());
    let cb_all = on_action.clone();
    let cb_none = on_action.clone();

    let mut grid = div()
        .id("selection-filter-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .px_2()
        .py_1()
        .gap(px(2.0));
    for &cat in categories {
        let on = state.is_enabled(cat);
        let cb = on_action.clone();
        grid = grid.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .py(px(2.0))
                .cursor_pointer()
                .hover(|s| s.bg(theme.hover()))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cb(UiAction::ToggleSelectionFilter(cat), window, cx);
                })
                .child(
                    div()
                        .w(px(14.0))
                        .h(px(14.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(if on { theme.accent() } else { theme.bg() })
                        .border_1()
                        .border_color(if on { theme.accent() } else { theme.rule() })
                        .when(on, |el| {
                            el.child(icon(Icon::Check).size(px(11.0)).text_color(theme.on_accent()))
                        }),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(if on { theme.text() } else { theme.faint() })
                        .child(cat.label()),
                ),
        );
    }

    div()
        .w(px(248.0))
        .flex_shrink_0()
        .min_h_0()
        .max_h(px(210.0))
        .flex()
        .flex_col()
        .overflow_hidden()
        .bg(theme.panel())
        .border_l_1()
        .border_t_1()
        .border_color(theme.line())
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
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
                        .gap(px(5.0))
                        .child(icon(Icon::Filter).size(px(13.0)).text_color(theme.accent()))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(theme.text())
                                .child("Selection Filter"),
                        )
                        .child(
                            div()
                                .text_size(px(10.0))
                                .text_color(theme.faint())
                                .child(SharedString::from(count_badge)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_2()
                        .child(
                            div()
                                .id("sel-filter-all")
                                .cursor_pointer()
                                .text_size(px(10.0))
                                .text_color(theme.accent())
                                .tooltip(tooltip("Enable All Filters", None, t))
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    cb_all(UiAction::SetAllSelectionFilters(true), window, cx);
                                })
                                .child("All"),
                        )
                        .child(
                            div()
                                .id("sel-filter-none")
                                .cursor_pointer()
                                .text_size(px(10.0))
                                .text_color(theme.dim())
                                .tooltip(tooltip("Disable All Filters", None, t))
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    cb_none(UiAction::SetAllSelectionFilters(false), window, cx);
                                })
                                .child("None"),
                        ),
                ),
        )
        .child(grid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_filter_blocks_locked_by_default_and_toggles() {
        let mut filter = SelectionFilterState::default();
        assert!(filter.allows_kind("track", false));
        assert!(!filter.allows_kind("track", true));

        filter.toggle(FilterCategory::Tracks);
        assert!(!filter.allows_kind("track", false));

        filter.set_all(true);
        assert!(filter.allows_kind("track", true));
        filter.set_all(false);
        assert!(!filter.allows_kind("pad", false));
    }
}
