//! Compact Review Focus legend banner for Intermediate Review Views (`review-view`).
//!
//! Displays focused nets with their assigned high-contrast colors, focused footprint/symbol
//! references, expandable click-to-jump LLM callout notes, background dimming level, and a
//! one-click "Clear Focus (Esc)" action while keeping the canvas underneath fully editable.

use gpui::{MouseButton, SharedString, div, prelude::*, px, rgb};

use crate::theme::Theme;
use crate::ui::{Icon, UiAction, UiCallback, icon, tooltip};

/// Standard background dimming presets cycled by the banner control.
pub const REVIEW_DIM_STEPS: &[f32] = &[0.18, 0.35, 0.65];

/// Nets shown by name, so that the banner leaves the drawing visible.
const MOST_NETS: usize = 8;

/// A single focused net shown as a color-coded pill in the legend banner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewBannerNet {
    pub name: String,
    /// `0xRRGGBB` color matching the canvas net highlight.
    pub color_rgb: u32,
    pub visible: bool,
    /// Connections still to be routed.
    pub unrouted: usize,
}

/// A single LLM callout note listed in the expandable callout drawer.
#[derive(Debug, Clone, PartialEq)]
pub struct ReviewBannerCallout {
    pub id: u64,
    pub label: String,
    pub anchor: Option<String>,
    pub x_mm: f64,
    pub y_mm: f64,
    /// `0xRRGGBB` badge accent color.
    pub color_rgb: u32,
}

/// Pure UI state for the Review Focus legend banner.
#[derive(Debug, Clone, PartialEq)]
pub struct ReviewBannerState {
    pub active: bool,
    pub title: Option<String>,
    pub nets: Vec<ReviewBannerNet>,
    pub refs: Vec<String>,
    pub callouts: Vec<ReviewBannerCallout>,
    pub missing: Vec<String>,
    pub dim_others: f32,
    pub callouts_expanded: bool,
    pub selected_callout: Option<u64>,
}

impl Default for ReviewBannerState {
    fn default() -> Self {
        Self {
            active: false,
            title: None,
            nets: Vec::new(),
            refs: Vec::new(),
            callouts: Vec::new(),
            missing: Vec::new(),
            dim_others: REVIEW_DIM_STEPS[0],
            callouts_expanded: false,
            selected_callout: None,
        }
    }
}

impl ReviewBannerState {
    /// Populate banner state from resolved focus data and activate the banner.
    pub fn set_from_resolved(
        &mut self,
        title: Option<String>,
        nets: Vec<(String, u32)>,
        refs: Vec<String>,
        callouts: Vec<ReviewBannerCallout>,
        missing: Vec<String>,
        dim_others: f32,
    ) {
        self.active = true;
        self.title = title.filter(|t| !t.trim().is_empty());
        self.nets = nets
            .into_iter()
            .map(|(name, color_rgb)| ReviewBannerNet {
                name,
                color_rgb: color_rgb & 0x00ff_ffff,
                visible: true,
                unrouted: 0,
            })
            .collect();
        self.refs = refs;
        self.callouts = callouts;
        self.missing = missing;
        self.dim_others = dim_others.clamp(0.05, 1.0);
        self.callouts_expanded = false;
        self.selected_callout = None;
    }

    /// Deactivate and clear all review focus legend entries.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Toggle whether a focused net is emphasized. Returns `true` if the net existed.
    pub fn toggle_net(&mut self, name: &str) -> bool {
        if let Some(net) = self.nets.iter_mut().find(|n| n.name == name) {
            net.visible = !net.visible;
            true
        } else {
            false
        }
    }

    /// Cycle background dimming through `REVIEW_DIM_STEPS` and return the new value.
    pub fn cycle_dim(&mut self) -> f32 {
        let next = REVIEW_DIM_STEPS
            .iter()
            .position(|&d| (d - self.dim_others).abs() < 0.03)
            .map(|i| REVIEW_DIM_STEPS[(i + 1) % REVIEW_DIM_STEPS.len()])
            .unwrap_or(REVIEW_DIM_STEPS[0]);
        self.dim_others = next;
        next
    }

    /// Toggle the expandable callouts list drawer.
    pub fn toggle_callouts_drawer(&mut self) {
        self.callouts_expanded = !self.callouts_expanded;
    }

    /// Human-readable dimming percentage (e.g. `"18%"`).
    pub fn dim_percent(&self) -> u32 {
        (self.dim_others.clamp(0.0, 1.0) * 100.0).round() as u32
    }
}

/// Render the compact Review Focus legend banner when active.
pub fn render_review_banner(
    state: &ReviewBannerState,
    use_mils: bool,
    theme: &Theme,
    on_action: &UiCallback,
) -> impl IntoElement {
    if !state.active {
        return div();
    }

    let t = *theme;
    let heading = state
        .title
        .clone()
        .unwrap_or_else(|| "Review Focus".to_string());

    let mut chips = div()
        .flex()
        .flex_row()
        .items_center()
        .flex_wrap()
        .min_w_0()
        .gap_1();

    for (idx, net) in state.nets.iter().enumerate().take(MOST_NETS) {
        let (name, shown) = (net.name.clone(), crate::engine::net_shown(&net.name));
        let cb = on_action.clone();
        let tip = if net.visible {
            format!("Hide net {shown} in review focus")
        } else {
            format!("Show net {shown} in review focus")
        };
        chips = chips.child(
            div()
                .id(("review-net-pill", idx))
                .px(px(6.0))
                .py(px(2.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .flex_shrink_0()
                .whitespace_nowrap()
                .cursor_pointer()
                .bg(if net.visible {
                    theme.panel()
                } else {
                    theme.bg()
                })
                .border_1()
                .border_color(if net.visible {
                    rgb(net.color_rgb)
                } else {
                    theme.line()
                })
                .text_size(px(10.0))
                .text_color(if net.visible {
                    theme.text()
                } else {
                    theme.faint()
                })
                .hover(|s| s.bg(theme.hover()))
                .tooltip(tooltip(tip, None, t))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cb(UiAction::ToggleReviewNet(name.clone()), window, cx);
                })
                .child(
                    div()
                        .w(px(8.0))
                        .h(px(8.0))
                        .flex_shrink_0()
                        .bg(if net.visible {
                            rgb(net.color_rgb)
                        } else {
                            theme.faint()
                        }),
                )
                .child(SharedString::from(shown))
                .when(net.unrouted > 0, |d| {
                    d.child(div().text_color(theme.warn()).child(SharedString::from(format!("{} unrouted", net.unrouted))))
                }),
        );
    }
    if state.nets.len() > MOST_NETS {
        let more = format!("+{} nets", state.nets.len() - MOST_NETS);
        chips = chips.child(div().px_1().text_size(px(10.0)).text_color(theme.faint()).child(SharedString::from(more)));
    }

    for r in state.refs.iter().take(12) {
        chips = chips.child(
            div()
                .px(px(5.0))
                .py(px(2.0))
                .flex_shrink_0()
                .whitespace_nowrap()
                .bg(theme.bg())
                .border_1()
                .border_color(theme.rule())
                .text_size(px(10.0))
                .text_color(theme.dim())
                .child(SharedString::from(r.clone())),
        );
    }
    if state.refs.len() > 12 {
        chips = chips.child(
            div()
                .px_1()
                .text_size(px(10.0))
                .text_color(theme.faint())
                .child(SharedString::from(format!("+{} refs", state.refs.len() - 12))),
        );
    }

    if !state.missing.is_empty() {
        let missing_tip = format!("Not found: {}", state.missing.join(", "));
        chips = chips.child(
            div()
                .id("review-missing-pill")
                .px(px(5.0))
                .py(px(2.0))
                .flex()
                .flex_row()
                .items_center()
                .gap_1()
                .flex_shrink_0()
                .whitespace_nowrap()
                .bg(theme.bg())
                .border_1()
                .border_color(theme.warn())
                .text_size(px(10.0))
                .text_color(theme.warn())
                .tooltip(tooltip(missing_tip, None, t))
                .child(icon(Icon::Warning).size(px(11.0)).text_color(theme.warn()))
                .child(SharedString::from(format!(
                    "{} missing",
                    state.missing.len()
                ))),
        );
    }

    let cb_callouts = on_action.clone();
    let cb_dim = on_action.clone();
    let cb_zoom = on_action.clone();
    let cb_clear = on_action.clone();

    let mut bar = div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .bg(theme.raise())
        .border_b_1()
        .border_color(theme.accent())
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .px_2()
                .py(px(4.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .min_w_0()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(5.0))
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .text_size(px(11.0))
                                .text_color(theme.accent())
                                .child(
                                    icon(Icon::HighlightNet)
                                        .size(px(14.0))
                                        .text_color(theme.accent()),
                                )
                                .child(SharedString::from(heading)),
                        )
                        .child(chips),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .flex_shrink_0()
                        .gap_1()
                        .when(!state.callouts.is_empty(), |el| {
                            let label = if state.callouts.len() == 1 {
                                "1 note".to_string()
                            } else {
                                format!("{} notes", state.callouts.len())
                            };
                            el.child(
                                div()
                                    .id("review-toggle-callouts")
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_1()
                                    .cursor_pointer()
                                    .whitespace_nowrap()
                                    .bg(if state.callouts_expanded {
                                        theme.active()
                                    } else {
                                        theme.panel()
                                    })
                                    .border_1()
                                    .border_color(if state.callouts_expanded {
                                        theme.accent()
                                    } else {
                                        theme.line()
                                    })
                                    .text_size(px(10.0))
                                    .text_color(theme.text())
                                    .hover(|s| s.bg(theme.hover()))
                                    .tooltip(tooltip("Toggle Review Callout Notes", None, t))
                                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                        cb_callouts(UiAction::ToggleReviewCallouts, window, cx);
                                    })
                                    .child(
                                        icon(if state.callouts_expanded {
                                            Icon::ChevronUp
                                        } else {
                                            Icon::ChevronDown
                                        })
                                        .size(px(11.0))
                                        .text_color(theme.accent()),
                                    )
                                    .child(SharedString::from(label)),
                            )
                        })
                        .child(
                            div()
                                .id("review-cycle-dim")
                                .px(px(6.0))
                                .py(px(2.0))
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .cursor_pointer()
                                .whitespace_nowrap()
                                .bg(theme.panel())
                                .border_1()
                                .border_color(theme.line())
                                .text_size(px(10.0))
                                .text_color(theme.dim())
                                .hover(|s| s.bg(theme.hover()).text_color(theme.text()))
                                .tooltip(tooltip(
                                    "Cycle Background Dimming (18% / 35% / 65%)",
                                    None,
                                    t,
                                ))
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    cb_dim(UiAction::CycleReviewDim, window, cx);
                                })
                                .child(
                                    icon(Icon::Contrast)
                                        .size(px(11.0))
                                        .text_color(theme.dim()),
                                )
                                .child(SharedString::from(format!("{}%", state.dim_percent()))),
                        )
                        .child(
                            div()
                                .id("review-zoom-focus")
                                .p(px(3.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .bg(theme.panel())
                                .border_1()
                                .border_color(theme.line())
                                .hover(|s| s.bg(theme.hover()))
                                .tooltip(tooltip("Zoom to Review Focus", None, t))
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    cb_zoom(UiAction::ZoomToReviewFocus, window, cx);
                                })
                                .child(
                                    icon(Icon::ZoomSelection)
                                        .size(px(12.0))
                                        .text_color(theme.text()),
                                ),
                        )
                        .child(
                            div()
                                .id("review-clear-focus")
                                .px(px(6.0))
                                .py(px(2.0))
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .cursor_pointer()
                                .whitespace_nowrap()
                                .bg(theme.panel())
                                .border_1()
                                .border_color(theme.rule())
                                .text_size(px(10.0))
                                .text_color(theme.text())
                                .hover(|s| s.bg(theme.hover()).border_color(theme.accent()))
                                .tooltip(tooltip("Clear Review Focus", Some("Esc"), t))
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    cb_clear(UiAction::ClearReviewFocus, window, cx);
                                })
                                .child(icon(Icon::Close).size(px(11.0)).text_color(theme.dim()))
                                .child("Clear Focus (Esc)"),
                        ),
                ),
        );

    if state.callouts_expanded && !state.callouts.is_empty() {
        let mut list = div()
            .id("review-callouts-scroll")
            .max_h(px(128.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .bg(theme.panel())
            .border_t_1()
            .border_color(theme.line());

        for c in &state.callouts {
            let selected = state.selected_callout == Some(c.id);
            let id = c.id;
            let x_mm = c.x_mm;
            let y_mm = c.y_mm;
            let cb = on_action.clone();
            let coord = if use_mils {
                format!("({:.1}, {:.1}) mil", x_mm / 0.0254, y_mm / 0.0254)
            } else {
                format!("({:.2}, {:.2}) mm", x_mm, y_mm)
            };
            list = list.child(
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
                        cb(UiAction::FocusReviewCallout { id, x_mm, y_mm }, window, cx);
                    })
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .min_w_0()
                            .gap_2()
                            .child(
                                div()
                                    .w(px(7.0))
                                    .h(px(7.0))
                                    .flex_shrink_0()
                                    .bg(rgb(c.color_rgb)),
                            )
                            .when_some(c.anchor.clone(), |el, anchor| {
                                el.child(
                                    div()
                                        .px_1()
                                        .flex_shrink_0()
                                        .bg(theme.bg())
                                        .border_1()
                                        .border_color(theme.line())
                                        .text_size(px(10.0))
                                        .text_color(theme.accent())
                                        .child(SharedString::from(anchor)),
                                )
                            })
                            .child(
                                div()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(px(11.0))
                                    .text_color(theme.text())
                                    .child(SharedString::from(c.label.clone())),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_size(px(10.0))
                            .text_color(theme.dim())
                            .child(SharedString::from(coord)),
                    ),
            );
        }
        bar = bar.child(list);
    }

    bar
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_banner_state_sets_toggles_and_clears() {
        let mut state = ReviewBannerState::default();
        assert!(!state.active);
        assert_eq!(state.dim_percent(), 18);

        state.set_from_resolved(
            Some("USB Diff Pair Check".into()),
            vec![("USB_D+".into(), 0x22d3ee), ("USB_D-".into(), 0xfbbf24)],
            vec!["U1".into(), "J1".into()],
            vec![ReviewBannerCallout {
                id: 1,
                label: "Check 90 ohm spacing near J1".into(),
                anchor: Some("J1".into()),
                x_mm: 12.5,
                y_mm: 4.0,
                color_rgb: 0x22d3ee,
            }],
            vec!["NONEXISTENT_NET".into()],
            0.18,
        );
        assert!(state.active);
        assert_eq!(state.nets.len(), 2);
        assert!(state.nets[0].visible);
        assert!(state.toggle_net("USB_D+"));
        assert!(!state.nets[0].visible);
        assert!(!state.toggle_net("OTHER"));

        assert_eq!(state.cycle_dim(), 0.35);
        assert_eq!(state.dim_percent(), 35);
        assert_eq!(state.cycle_dim(), 0.65);
        assert_eq!(state.cycle_dim(), 0.18);

        state.toggle_callouts_drawer();
        assert!(state.callouts_expanded);

        state.clear();
        assert!(!state.active);
        assert!(state.nets.is_empty());
        assert!(state.callouts.is_empty());
    }
}
