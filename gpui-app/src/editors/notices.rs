use super::*;
use crate::ui::icons::{Icon, icon, icon_button};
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
                    .gap_1()
                    .p_1()
                    .child(icon(Icon::Agent).text_color(theme.accent()))
                    .child(
                        div()
                            .text_color(theme.text())
                            .truncate()
                            .child(format!("{} · Edit {}", last.actor, last.kind)),
                    )
                    .child(
                        icon_button(
                            "merge-review",
                            if self.expanded {
                                Icon::ChevronUp
                            } else {
                                Icon::ChevronDown
                            },
                            if self.expanded {
                                "Collapse edit history"
                            } else {
                                "Review agent edits"
                            },
                            "",
                            self.expanded,
                            theme,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(s) = this.sheets.get_mut(&mode) {
                                s.review.expanded ^= true;
                            }
                            cx.notify();
                        })),
                    )
                    .child(
                        icon_button(
                            "merge-dismiss",
                            Icon::Close,
                            "Dismiss until the next edit notice",
                            "",
                            false,
                            theme,
                        )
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
                let (symbol, color) = match n.kind.as_str() {
                    "dropped" => (Icon::Error, theme.danger()),
                    "rebased" => (Icon::Check, theme.ok()),
                    _ => (Icon::Clock, theme.warn()),
                };
                div()
                    .border_t_1()
                    .border_color(theme.line())
                    .p_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_color(color)
                            .child(icon(symbol).text_color(color))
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

/// Run alone under a private X display with KB_TEST_BOARD. Only the in-memory
/// session is edited. The test checks that reading the panel leaves the
/// actor's notice intact and that a complete frame reaches the window.
#[cfg(all(test, target_os = "linux"))]
#[::core::prelude::v1::test]
#[ignore = "requires a real board, Blood library and private display"]
fn deferred_review_window() {
    let path = PathBuf::from(std::env::var_os("KB_TEST_BOARD").unwrap());
    let (mut doc, scene, layers, unrouted, picture) = Sheet::load(&path, None).unwrap();
    let (id, uuid) = scene
        .items()
        .iter()
        .find_map(|item| {
            doc.uuid(item.id)
                .ok()
                .filter(|u| !u.is_empty())
                .map(|u| (item.id, u))
        })
        .unwrap();
    let before = doc.text().unwrap();
    doc.hold(id, true).unwrap();
    let request = uuid.clone();
    std::thread::spawn(move || agents::test_delete_held(&request))
        .join()
        .unwrap();
    assert_eq!(doc.text().unwrap(), before);
    let history = doc.merge_history();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].kind, "deferred");
    assert_eq!(history[0].item, uuid);
    assert_eq!(
        doc.notices(Some("agent-layout"), false).unwrap()[0]["item"],
        uuid
    );
    let shown = Rc::new(Cell::new(false));
    let check = shown.clone();
    Application::new()
        .with_assets(crate::ui::icons::Assets)
        .run(move |cx| {
            let window = cx
                .open_window(WindowOptions::default(), |w, cx| {
                    cx.new(|cx| {
                        let mut pane = KicadBloodPane::new(
                            Options {
                                started: Instant::now(),
                                path: None,
                                socket: None,
                                timings: false,
                            },
                            w,
                            cx,
                        );
                        let mut sheet = Sheet::new((doc, scene, layers, unrouted, picture));
                        sheet.review.expanded = true;
                        let [left, top, right, bottom] = sheet.scene.bounds();
                        let (w, h) = (right - left, bottom - top);
                        for (actor, x, y, operation) in [
                            ("agent-power", 0.20, 0.34, "Routing"),
                            ("agent-rf", 0.57, 0.63, "Placing"),
                        ] {
                            let a = left + x * w;
                            let b = top + y * h;
                            sheet
                                .shared
                                .lease(
                                    actor,
                                    actor,
                                    [a, b, a + w * 0.19, b + h * 0.18],
                                    vec![],
                                    operation,
                                )
                                .unwrap();
                        }
                        pane.sheets.insert(EditorMode::Pcb, sheet);
                        pane.enter(EditorMode::Pcb, cx);
                        pane
                    })
                })
                .unwrap();
            cx.activate(true);
            cx.spawn(async move |cx| {
                cx.background_executor().timer(Duration::from_secs(5)).await;
                let _ = cx.update(|cx| {
                    let verified = window
                        .update(cx, |pane, _, _| {
                            let sheet = pane.sheets.get_mut(&EditorMode::Pcb).unwrap();
                            let notices = sheet.doc.notices(Some("agent-layout"), true).unwrap();
                            sheet.review.rows == history
                                && sheet.view.frame_stats().first_complete.is_some()
                                && sheet.scene.presence.len() == 2
                                && sheet.mirrored.len() == 2
                                && notices[0]["item"] == uuid
                        })
                        .unwrap();
                    check.set(verified);
                    cx.quit();
                });
            })
            .detach();
        });
    assert!(shown.get());
}
