//! KiCad Properties Inspector panel.
//!
//! Displays selected item metadata (reference, value, footprint/symbol, layer, net,
//! geometry, flags) and emits `UiAction::SetProperty` on interactive edits.

use gpui::{MouseButton, SharedString, div, prelude::*, px};

use crate::theme::Theme;
use crate::ui::{Icon, UiAction, UiCallback, icon, tooltip};

/// Typed value for a property field in the inspector.
#[derive(Debug, Clone, PartialEq)]
pub enum PropertyValue {
    Text(String),
    NumberMm(f64),
    AngleDeg(f64),
    Bool(bool),
    Choice { current: String, options: Vec<String> },
}

impl PropertyValue {
    pub fn display(&self, use_mils: bool) -> String {
        match self {
            Self::Text(s) => {
                if s.is_empty() {
                    "—".to_string()
                } else {
                    s.clone()
                }
            }
            Self::NumberMm(v) => {
                if use_mils {
                    format!("{:.2} mil", v / 0.0254)
                } else {
                    format!("{:.3} mm", v)
                }
            }
            Self::AngleDeg(deg) => format!("{:.1}°", deg),
            Self::Bool(b) => {
                if *b {
                    "Yes".to_string()
                } else {
                    "No".to_string()
                }
            }
            Self::Choice { current, .. } => current.clone(),
        }
    }

    /// Current editable string for fields that open an inline prompt on click (`Text` / `NumberMm`).
    pub fn prompt_seed(&self) -> Option<String> {
        match self {
            Self::Text(s) => Some(s.clone()),
            Self::NumberMm(v) => Some(format!("{:.3}", v)),
            _ => None,
        }
    }

    /// Cycle boolean, angle (+90°), or choice values on click.
    pub fn next_value(&self) -> Option<Self> {
        match self {
            Self::Bool(b) => Some(Self::Bool(!b)),
            Self::AngleDeg(deg) => Some(Self::AngleDeg((*deg + 90.0) % 360.0)),
            Self::Choice { current, options } if !options.is_empty() => {
                let idx = options
                    .iter()
                    .position(|o| o == current)
                    .map(|i| (i + 1) % options.len())
                    .unwrap_or(0);
                Some(Self::Choice {
                    current: options[idx].clone(),
                    options: options.clone(),
                })
            }
            _ => None,
        }
    }
}

/// A single row in the Properties Inspector.
#[derive(Debug, Clone, PartialEq)]
pub struct PropertyField {
    pub group: String,
    pub key: String,
    pub label: String,
    pub value: PropertyValue,
    pub read_only: bool,
}

impl PropertyField {
    pub fn text(
        group: impl Into<String>,
        key: impl Into<String>,
        label: impl Into<String>,
        val: impl Into<String>,
    ) -> Self {
        Self {
            group: group.into(),
            key: key.into(),
            label: label.into(),
            value: PropertyValue::Text(val.into()),
            read_only: false,
        }
    }

    pub fn mm(
        group: impl Into<String>,
        key: impl Into<String>,
        label: impl Into<String>,
        val: f64,
    ) -> Self {
        Self {
            group: group.into(),
            key: key.into(),
            label: label.into(),
            value: PropertyValue::NumberMm(val),
            read_only: false,
        }
    }

    pub fn flag(
        group: impl Into<String>,
        key: impl Into<String>,
        label: impl Into<String>,
        val: bool,
    ) -> Self {
        Self {
            group: group.into(),
            key: key.into(),
            label: label.into(),
            value: PropertyValue::Bool(val),
            read_only: false,
        }
    }
}

/// Summary header for the currently inspected selection.
#[derive(Debug, Clone, PartialEq)]
pub struct SelectedItemSummary {
    pub id: u64,
    pub kind: String,
    pub title: String,
    pub selection_count: usize,
    /// The items it was read from.
    pub selection: Vec<u64>,
}

/// State of the Properties Inspector panel.
#[derive(Debug, Clone, Default)]
pub struct PropertiesPanelState {
    pub selected: Option<SelectedItemSummary>,
    pub fields: Vec<PropertyField>,
}

impl PropertiesPanelState {
    pub fn clear(&mut self) {
        self.selected = None;
        self.fields.clear();
    }

    pub fn set_selection(&mut self, summary: SelectedItemSummary, fields: Vec<PropertyField>) {
        self.selected = Some(summary);
        self.fields = fields;
    }

    pub fn grouped_fields(&self) -> Vec<(&str, Vec<&PropertyField>)> {
        let mut groups: Vec<(&str, Vec<&PropertyField>)> = Vec::new();
        for field in &self.fields {
            if let Some((_, list)) = groups.iter_mut().find(|(g, _)| *g == field.group.as_str()) {
                list.push(field);
            } else {
                groups.push((field.group.as_str(), vec![field]));
            }
        }
        groups
    }
}

/// Render the Properties Inspector panel.
pub fn render_properties_panel(
    state: &PropertiesPanelState,
    use_mils: bool,
    theme: &Theme,
    on_action: &UiCallback,
) -> impl IntoElement {
    let mut panel = div()
        .w(px(248.0))
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .overflow_hidden()
        .bg(theme.panel())
        .border_l_1()
        .border_t_1()
        .border_color(theme.line());

    let t = *theme;
    let header_title = match &state.selected {
        Some(sel) if sel.selection_count > 1 => {
            format!("Properties · {} selected", sel.selection_count)
        }
        Some(sel) if sel.title.is_empty() => sel.kind.clone(),
        Some(sel) => format!("{} · {}", sel.kind, sel.title),
        None => "Properties".to_string(),
    };

    panel = panel.child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(5.0))
            .px_2()
            .py_1()
            .bg(theme.raise())
            .border_b_1()
            .border_color(theme.line())
            .overflow_hidden()
            .whitespace_nowrap()
            .text_size(px(11.0))
            .text_color(theme.text())
            .child(icon(Icon::Properties).size(px(13.0)).text_color(theme.accent()))
            .child(SharedString::from(header_title)),
    );

    let Some(sel) = &state.selected else {
        return panel.child(
            div()
                .px_2()
                .py_3()
                .text_size(px(11.0))
                .text_color(theme.faint())
                .child("Select a symbol, footprint, track, pad, or via to inspect properties."),
        );
    };

    let item_id = sel.id;
    let mut list = div()
        .id("properties-panel-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col();

    let mut field_idx = 0usize;
    for (group_name, fields) in state.grouped_fields() {
        list = list.child(
            div()
                .px_2()
                .py(px(3.0))
                .bg(theme.bg())
                .border_b_1()
                .border_color(theme.line())
                .text_size(px(10.0))
                .text_color(theme.faint())
                .child(SharedString::from(group_name.to_uppercase())),
        );

        for field in fields {
            let idx = field_idx;
            field_idx += 1;
            let mut value_str = field.value.display(use_mils);
            if field.label == "Net" {
                value_str = crate::engine::net_shown(&value_str);
            }
            let next = if field.read_only {
                None
            } else {
                field.value.next_value()
            };
            let prompt_seed = if field.read_only || next.is_some() {
                None
            } else {
                field.value.prompt_seed()
            };
            let interactive = next.is_some() || prompt_seed.is_some();

            let mut val_el = div()
                .id(("prop-val", idx))
                .px_1()
                .py(px(1.0))
                .min_w_0()
                .truncate()
                .text_size(px(11.0))
                .text_color(if interactive {
                    theme.accent()
                } else {
                    theme.text()
                });

            if let Some(next_val) = next {
                let key = field.key.clone();
                let cb = on_action.clone();
                val_el = val_el
                    .cursor_pointer()
                    .bg(theme.raise())
                    .border_1()
                    .border_color(theme.line())
                    .hover(|s| s.bg(theme.hover()).border_color(theme.accent()))
                    .tooltip(tooltip(format!("Cycle {}", field.label), None, t))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cb(
                            UiAction::SetProperty {
                                item_id,
                                key: key.clone(),
                                value: next_val.clone(),
                            },
                            window,
                            cx,
                        );
                    });
            } else if let Some(seed) = prompt_seed {
                let key = field.key.clone();
                let cb = on_action.clone();
                val_el = val_el
                    .cursor_pointer()
                    .bg(theme.raise())
                    .border_1()
                    .border_color(theme.line())
                    .hover(|s| s.bg(theme.hover()).border_color(theme.accent()))
                    .tooltip(tooltip(format!("Edit {}", field.label), None, t))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cb(
                            UiAction::EditProperty {
                                item_id,
                                key: key.clone(),
                                value: seed.clone(),
                            },
                            window,
                            cx,
                        );
                    });
            }

            list = list.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_2()
                    .py(px(3.0))
                    .border_b_1()
                    .border_color(theme.bg())
                    .child(
                        div()
                            .flex_shrink_0()
                            .max_w(px(150.0))
                            .truncate()
                            .text_size(px(11.0))
                            .text_color(theme.dim())
                            .child(SharedString::from(field.label.clone())),
                    )
                    .child(val_el.child(SharedString::from(value_str))),
            );
        }
    }

    panel.child(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn property_value_formats_mm_and_mils_and_cycles() {
        let len = PropertyValue::NumberMm(2.54);
        assert_eq!(len.display(false), "2.540 mm");
        assert_eq!(len.display(true), "100.00 mil");

        let rot = PropertyValue::AngleDeg(270.0);
        assert_eq!(rot.next_value(), Some(PropertyValue::AngleDeg(0.0)));

        let layer = PropertyValue::Choice {
            current: "F.Cu".into(),
            options: vec!["F.Cu".into(), "B.Cu".into()],
        };
        assert_eq!(
            layer.next_value(),
            Some(PropertyValue::Choice {
                current: "B.Cu".into(),
                options: vec!["F.Cu".into(), "B.Cu".into()],
            })
        );
        assert_eq!(
            PropertyValue::Text("10k".into()).prompt_seed(),
            Some("10k".into())
        );
        assert_eq!(
            PropertyValue::NumberMm(2.54).prompt_seed(),
            Some("2.540".into())
        );
        assert_eq!(PropertyValue::Bool(true).prompt_seed(), None);
    }

    #[test]
    fn properties_group_preserves_insertion_order() {
        let mut state = PropertiesPanelState::default();
        state.set_selection(
            SelectedItemSummary {
                id: 7,
                kind: "Footprint".into(),
                title: "R1".into(),
                selection_count: 1,
                selection: vec![7],
            },
            vec![
                PropertyField::text("General", "ref", "Reference", "R1"),
                PropertyField::mm("Geometry", "x", "X", 10.0),
                PropertyField::text("General", "val", "Value", "10k"),
            ],
        );
        let groups = state.grouped_fields();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].0, "General");
        assert_eq!(groups[0].1.len(), 2);
        assert_eq!(groups[1].0, "Geometry");
    }
}
