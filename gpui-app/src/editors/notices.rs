use super::*;
use agents::MergeNotice;

#[derive(Default)]
pub(super) struct Review {
    rows: Vec<MergeNotice>,
    expanded: bool,
    dismissed: bool,
}

impl Review {
    pub(super) fn update(&mut self, rows: Vec<MergeNotice>) {
        if self.rows != rows {
            self.rows = rows;
            self.dismissed = false;
        }
    }

    pub(super) fn panel(
        &self,
        mode: EditorMode,
        theme: &Theme,
        cx: &mut Context<KicadBloodPane>,
    ) -> Option<impl IntoElement + use<>> {
        let last = self.rows.last()?;
        if self.dismissed {
            return None;
        }
        let mut panel = div()
            .absolute()
            .top_2()
            .right_2()
            .max_w_full()
            .bg(theme.raise())
            .border_1()
            .border_color(theme.line())
            .text_sm()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .p_2()
                    .child(
                        div()
                            .text_color(theme.text())
                            .truncate()
                            .child(format!("{} · Edit {}", last.actor, last.kind)),
                    )
                    .child(
                        div()
                            .id("merge-review")
                            .cursor_pointer()
                            .text_color(theme.accent())
                            .child(if self.expanded { "Collapse" } else { "Review" })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(s) = this.sheets.get_mut(&mode) {
                                    s.review.expanded ^= true;
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("merge-dismiss")
                            .cursor_pointer()
                            .text_color(theme.dim())
                            .child("Dismiss")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(s) = this.sheets.get_mut(&mode) {
                                    s.review.dismissed = true;
                                    s.review.expanded = false;
                                }
                                cx.notify();
                            })),
                    ),
            );
        if self.expanded {
            let rows = self.rows.iter().rev().map(|n| {
                let color = match n.kind.as_str() {
                    "dropped" => theme.danger(),
                    "rebased" => theme.ok(),
                    _ => theme.warn(),
                };
                div()
                    .border_t_1()
                    .border_color(theme.line())
                    .p_2()
                    .child(
                        div()
                            .text_color(color)
                            .child(format!("{} · {} · rev {}", n.actor, n.kind, n.revision)),
                    )
                    .child(div().text_color(theme.dim()).child(n.item.clone()))
            });
            panel = panel.child(
                div()
                    .id("merge-history")
                    .max_h(px(240.))
                    .overflow_y_scroll()
                    .children(rows),
            );
        }
        Some(panel)
    }
}
