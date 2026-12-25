//! GPUI owner of the interactive studio. Only one preparation runs per pane.
#[path = "stream.rs"]
pub(super) mod stream;
use super::{
    bridge::*,
    camera::*,
    native::{Event, Studio},
};
use gpui::{prelude::*, *};

#[cfg(feature = "studio-smoke")]
#[path = "stream_smoke.rs"]
pub mod stream_smoke;

pub struct Viewer3dView {
    #[cfg(feature = "studio-smoke")]
    smoke: Option<async_channel::Sender<Event>>,
    pub(crate) theme: crate::theme::Theme,
    board: Board3dSummary,
    studio: Option<Studio>,
    ready: bool,
    preparing: bool,
    dirty: bool,
    force_refresh: bool,
    update_error: Option<String>,
    status: String,
    focus: Option<FocusHandle>,
    hint: Option<(&'static str, &'static str)>,
    shot: String,
    inspector: bool,
    ortho: bool,
    layers: [bool; 4],
    stream: stream::Panel,
}

impl Viewer3dView {
    pub fn new(board: Board3dSummary) -> Self {
        Self {
            #[cfg(feature = "studio-smoke")]
            smoke: None,
            theme: Default::default(),
            board,
            studio: None,
            ready: false,
            preparing: false,
            dirty: true,
            force_refresh: false,
            update_error: None,
            status: String::new(),
            focus: None,
            hint: None,
            shot: "hero".into(),
            inspector: false,
            ortho: false,
            layers: [true, true, true, false],
            stream: Default::default(),
        }
    }
    pub fn sync_board_live(&mut self, board: Board3dSummary, cx: &mut Context<Self>) {
        if self.board != board || self.studio.is_none() {
            self.board = board;
            self.dirty = true;
        }
        cx.notify();
    }
    /// Builds the picture anew from the files, also when the board's own text is the same: an assembly's
    /// boards are files of their own.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.retry();
        cx.notify();
    }
    pub fn hide(&mut self) {
        self.focus = None;
        self.stream.cancel_drag();
        self.hint = None;
        if let Some(s) = &mut self.studio {
            s.hide();
        }
    }
    // A failed update leaves the last good picture visible. It must not
    // become exportable again just because the preparation task ended.
    fn current_scene(&self) -> bool {
        !self.dirty && !self.preparing && self.update_error.is_none()
    }

    fn retry(&mut self) {
        self.force_refresh = true;
        self.dirty = true;
    }

    pub fn capture_png(
        &self,
        path: &std::path::Path,
        width: u32,
        height: u32,
    ) -> Result<CaptureReport, String> {
        let req = RenderRequest {
            width,
            height,
            mode: RenderMode::SexcrandrRealtime,
            samples: 16,
            camera: OrbitCamera::default(),
            studio: StudioBackdrop::Dark,
            scene_json: self
                .studio
                .as_ref()
                .filter(|_| self.current_scene())
                .map(|s| s.scene.manifest.clone()),
        };
        capture_3d_png(&self.board, &SexcrandrBridge::discover(), &req, path)
    }
    fn prepare(&mut self, cx: &mut Context<Self>) {
        if self.preparing || !self.dirty {
            return;
        }
        self.dirty = false;
        self.preparing = true;
        self.update_error = None;
        self.status = "Preparing board…".into();
        let board = self.board.clone();
        let (tx, rx) = async_channel::bounded(8);
        let previous = if std::mem::take(&mut self.force_refresh) {
            None
        } else {
            self.studio.as_ref().and_then(|s| s.scene.snapshot.clone())
        };
        let task = cx.background_executor().spawn(async move {
            Scene::prepare_with_progress(
                &board,
                SexcrandrBridge::discover(),
                previous,
                move |message| {
                    let _ = tx.try_send(message);
                },
            )
        });
        cx.spawn(async move |this, cx| {
            while let Ok(message) = rx.recv().await {
                let _ = this.update(cx, |this, cx| {
                    if !this.dirty {
                        this.status = message.into();
                        cx.notify();
                    }
                });
            }
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.finish_preparation(result, cx);
                cx.notify();
            });
        })
        .detach();
    }
    fn finish_preparation(&mut self, result: anyhow::Result<Scene>, cx: &mut Context<Self>) {
        self.preparing = false;
        if !self.dirty {
            self.status.clear();
            if let Err(e) = result.and_then(|scene| self.show(scene, cx)) {
                self.update_error = Some(format!("{e:#}"));
            }
        }
    }

    fn show(&mut self, scene: Scene, cx: &mut Context<Self>) -> anyhow::Result<()> {
        if let Some(s) = &mut self.studio {
            return s.reload(scene);
        }
        let (studio, events) = Studio::start(scene)?;
        self.layers = [true, true, true, false];
        self.stream = Default::default();
        self.inspector = false;
        if studio.stream {
            cx.on_release(|this, cx| this.stream.release(cx)).detach();
        }
        self.studio = Some(studio);
        self.status = "5 of 5 · Starting the 3D viewer…".into();
        cx.spawn(async move |this, cx| {
            while let Ok(event) = events.recv().await {
                if this
                    .update(cx, |this, cx| {
                        let event = match event {
                            Event::Png(data) => this.stream.png(data),
                            other => other,
                        };
                        if !matches!(
                            event,
                            Event::State(..) | Event::Escape | Event::Loaded | Event::Frame(..)
                        ) {
                            this.status.clear();
                        }
                        #[cfg(feature = "studio-smoke")]
                        if let Some(tx) = &this.smoke {
                            if matches!(event, Event::Copy(_) | Event::Save(_) | Event::Failed) {
                                let _ = tx.try_send(event);
                                return;
                            }
                        }
                        match event {
                            Event::Loaded => {
                                if let Some(studio) = &mut this.studio {
                                    studio.loaded();
                                }
                            }
                            Event::Png(_) => unreachable!(),
                            Event::Frame(image, ortho, shot, samples) => {
                                if !this.ready {
                                    this.status.clear();
                                }
                                this.ready = true;
                                this.ortho = ortho;
                                this.shot = shot;
                                this.stream.release(cx);
                                this.stream.image = Some(image);
                                this.stream.samples = samples;
                            }
                            Event::Refresh => this.retry(),
                            Event::Escape => {
                                if this.inspector {
                                    if let Some(s) = &this.studio {
                                        s.action("inspector");
                                    }
                                }
                            }
                            Event::State(ortho, inspector, shot) => {
                                this.ortho = ortho;
                                this.inspector = inspector;
                                this.shot = shot;
                            }
                            Event::Ready => this.ready = true,
                            Event::Closed => {
                                this.stream.release(cx);
                                this.studio = None;
                                this.ready = false;
                                this.status = "SexyRendr stopped".into();
                            }
                            Event::Busy => this.status = "Rendering PNG…".into(),
                            Event::Failed => this.status = "PNG render failed".into(),
                            Event::Copy(bytes) => cx.write_to_clipboard(ClipboardItem::new_image(
                                &Image::from_bytes(ImageFormat::Png, bytes),
                            )),
                            Event::Save(bytes) => {
                                let path = this
                                    .board
                                    .source_path
                                    .as_deref()
                                    .unwrap_or(std::path::Path::new("board.kicad_pcb"));
                                let suggested = path.with_extension("png");
                                let prompt = cx.prompt_for_new_path(
                                    path.parent().unwrap_or(std::path::Path::new(".")),
                                    suggested.file_name().and_then(|n| n.to_str()),
                                );
                                cx.spawn(async move |this, cx| {
                                    let result = match prompt.await {
                                        Ok(Ok(None)) => return,
                                        Ok(Ok(Some(path))) => {
                                            cx.background_executor()
                                                .spawn(async move {
                                                    std::fs::write(&path, bytes).map_err(|e| {
                                                        format!("{}: {e}", path.display())
                                                    })
                                                })
                                                .await
                                        }
                                        Ok(Err(e)) => Err(e.to_string()),
                                        Err(e) => Err(e.to_string()),
                                    };
                                    if let Err(e) = result {
                                        let _ = this.update(cx, |this, cx| {
                                            this.status = format!("Cannot save PNG: {e}");
                                            cx.notify();
                                        });
                                    }
                                })
                                .detach();
                            }
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Ok(())
    }
}

impl Render for Viewer3dView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.prepare(cx);
        if self.focus.is_none() {
            let focus = cx.focus_handle();
            focus.focus(window);
            self.focus = Some(focus);
        }
        let weak = cx.weak_entity();
        let mut root = div()
            .track_focus(self.focus.as_ref().unwrap())
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                let k = &event.keystroke;
                if k.modifiers.control
                    || k.modifiers.alt
                    || k.modifiers.platform
                    || k.modifiers.shift
                {
                    return;
                }
                if k.key == "enter"
                    && !this.preparing
                    && (this.studio.is_none() || this.update_error.is_some())
                {
                    this.retry();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if this.studio.is_none() {
                    return;
                }
                let action = match k.key.as_str() {
                    "0" => "hero",
                    "1" => "top",
                    "2" => "bottom",
                    "3" => "front",
                    "4" => "right",
                    "5" => "back",
                    "6" => "left",
                    "f" | "home" => "fit",
                    "b" => "flip",
                    "o" => "ortho",
                    "h" => "inspector",
                    "escape" if this.inspector => "inspector",
                    _ => return,
                };
                this.run_action(action, cx);
                cx.stop_propagation();
            }))
            .flex()
            .flex_col()
            .size_full()
            .bg(self.theme.canvas_bg())
            .text_color(self.theme.text())
            .text_sm();
        if self.ready {
            root = root.child(self.controls(cx));
        }
        let message = self.update_error.as_deref().unwrap_or(&self.status);
        if !message.is_empty() {
            use crate::ui::icons::{Icon, icon};
            let t = self.theme;
            if self.ready {
                root = if self.update_error.is_some() {
                    root.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_3()
                            .py_2()
                            .child(self.retry_button(cx))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .child(format!("Showing previous board. {message}")),
                            ),
                    )
                } else {
                    root.child(div().px_3().py_2().child(message.to_owned()))
                };
            } else {
                let retry = !self.preparing && self.studio.is_none();
                let title = if retry {
                    "SexyRendr unavailable"
                } else {
                    "SexyRendr"
                };
                let panel =
                    div()
                        .w_full()
                        .max_w(px(460.))
                        .p_5()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .bg(t.panel())
                        .border_1()
                        .border_color(t.line())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .text_lg()
                                .child(icon(Icon::View3d).size(px(24.)).text_color(t.accent()))
                                .child(title),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .w_full()
                                .flex()
                                .flex_wrap()
                                .gap_x(px(4.))
                                .text_color(t.text())
                                .children(message.split_whitespace().map(|word| {
                                    div().max_w_full().truncate().child(word.to_owned())
                                })),
                        )
                        .when(retry, |d| {
                            d.child(div().flex().child(self.retry_button(cx)))
                        });
                root = root.child(
                    div()
                        .id("studio-status")
                        .size_full()
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .items_center()
                        .p_3()
                        .child(
                            div()
                                .my_auto()
                                .w_full()
                                .flex()
                                .justify_center()
                                .flex_none()
                                .child(panel),
                        ),
                );
            }
        }
        if self.ready && self.studio.as_ref().is_some_and(|s| s.stream) {
            if self.inspector {
                root = root.child(self.stream_controls(cx));
            }
            root = root.child(self.stream_canvas(cx));
        } else if self.ready && self.studio.as_ref().is_some_and(Studio::standalone) {
            use crate::ui::icons::{Icon, icon};
            root = root.child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .child(
                        icon(Icon::View3d)
                            .size(px(32.))
                            .text_color(self.theme.accent()),
                    )
                    .child("SexyRendr is open in a separate window")
                    .child(
                        div()
                            .text_color(self.theme.dim())
                            .child("Use the toolbar here or adjust the camera in the 3D window."),
                    ),
            );
        } else if self.ready {
            root = root.child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            if let Some(s) = &mut this.studio {
                                if let Err(e) = s.place(bounds, window) {
                                    this.ready = false;
                                    this.status = e.to_string();
                                    this.studio = None;
                                    cx.notify();
                                }
                            }
                        });
                    },
                )
                .flex_1()
                .w_full(),
            );
        }
        root
    }
}

impl Viewer3dView {
    fn retry_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        use crate::ui::icons::{Icon, icon, tooltip};
        let t = self.theme;
        div()
            .id("retry-studio")
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .bg(t.active())
            .text_color(t.accent())
            .cursor_pointer()
            .hover(move |d| d.bg(t.hover()))
            .child(icon(Icon::Refresh).text_color(t.accent()))
            .child("Retry")
            .tooltip(tooltip("Retry 3D preparation", "Enter", &t))
            .on_click(cx.listener(|this, _, _, cx| {
                this.retry();
                cx.notify();
            }))
    }

    fn controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::ui::icons::{Icon::*, icon};
        let theme = self.theme;
        let mut bar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .bg(theme.panel())
            .border_b_1()
            .border_color(theme.line())
            .text_size(px(12.))
            .text_color(theme.text());
        let buttons = [
            ("hero", ViewIso, "Iso", "0"),
            ("top", ViewTop, "Top", "1"),
            ("bottom", ViewBottom, "Bottom", "2"),
            ("front", ViewFront, "Front", "3"),
            ("right", ViewRight, "Right", "4"),
            ("back", ViewBack, "Back", "5"),
            ("left", ViewLeft, "Left", "6"),
            ("fit", ZoomFit, "Fit", "F"),
            ("flip", FlipBoard, "Flip", "B"),
            ("ortho", Model3d, "Orthographic", "O"),
            ("components", Objects, "Components", ""),
            ("mask", Material, "Solder mask", ""),
            ("silk", Text, "Silkscreen", ""),
            ("copper", Layers, "Copper only", ""),
            ("inspector", Light, "Studio", "H"),
            ("copy", Copy, "Copy PNG", ""),
            ("export", Save, "Save PNG", ""),
        ];
        for (index, (action, symbol, label, key)) in buttons.into_iter().enumerate() {
            if matches!(action, "copy" | "export") && !self.current_scene() {
                continue;
            }
            let active = match action {
                "ortho" => self.ortho,
                "inspector" => self.inspector,
                _ if (10..14).contains(&index) => self.layers[index - 10],
                _ => action == self.shot,
            };
            let fg = if active { theme.accent() } else { theme.text() };
            let button = div()
                .id(("studio", index))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .h(px(28.))
                .min_w(px(28.))
                .gap_1()
                .cursor_pointer()
                .when(active, |d| d.bg(theme.active()))
                .hover(move |d| d.bg(theme.hover()))
                // GPUI floating tips below this strip would be obscured by the native child.
                .on_hover(cx.listener(move |this, hover: &bool, _, cx| {
                    if *hover {
                        this.hint = Some((label, key));
                    } else if this.hint == Some((label, key)) {
                        this.hint = None;
                    }
                    cx.notify();
                }))
                .child(icon(symbol).text_color(fg))
                .when(index >= 14, |b| b.px_2().child(label))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.run_action(action, cx);
                }));
            if matches!(index, 7 | 10 | 14 | 15) {
                bar = bar.child(div().mx_1().w(px(1.)).h(px(16.)).bg(theme.line()));
            }
            bar = bar.child(button);
        }
        let (label, key) = self.hint.unwrap_or(("SexyRendr", ""));
        bar.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .w(px(142.))
                .px_2()
                .text_color(theme.dim())
                .child(label)
                .when(!key.is_empty(), |d| {
                    d.child(
                        div()
                            .border_1()
                            .border_color(theme.rule())
                            .px_1()
                            .child(key),
                    )
                }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Board3dSummary, Viewer3dView};
    #[test]
    fn stale_scene_stays_unavailable_for_png_until_retry_succeeds() {
        let mut view = Viewer3dView::new(Board3dSummary::from_text("(kicad_pcb)").unwrap());
        assert!(!view.current_scene());
        view.dirty = false;
        view.preparing = true;
        assert!(!view.current_scene());
        view.preparing = false;
        view.update_error = Some("Scene preparation failed".into());
        view.status.clear();
        assert!(!view.current_scene());
        view.retry();
        assert!(view.force_refresh);
        assert!(!view.current_scene());
        view.dirty = false;
        view.update_error = None;
        assert!(view.current_scene());
    }
}
