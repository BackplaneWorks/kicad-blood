//! GPUI owner of the interactive studio. Only one preparation runs per pane.
use super::{
    bridge::*,
    camera::*,
    native::{Event, Studio},
};
use gpui::{prelude::*, *};

pub struct Viewer3dView {
    pub(crate) theme: crate::theme::Theme,
    board: Board3dSummary,
    studio: Option<Studio>,
    ready: bool,
    preparing: bool,
    dirty: bool,
    status: String,
}

impl Viewer3dView {
    pub fn new(board: Board3dSummary) -> Self {
        Self {
            theme: Default::default(),
            board,
            studio: None,
            ready: false,
            preparing: false,
            dirty: true,
            status: String::new(),
        }
    }
    pub fn sync_board_live(&mut self, board: Board3dSummary, cx: &mut Context<Self>) {
        if self.board != board || self.studio.is_none() {
            self.board = board;
            self.dirty = true;
        }
        cx.notify();
    }
    pub fn hide(&mut self) {
        if let Some(s) = &mut self.studio {
            s.hide();
        }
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
                .filter(|_| !self.dirty && !self.preparing)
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
        self.status = "Preparing board…".into();
        let board = self.board.clone();
        let task = cx
            .background_executor()
            .spawn(async move { Scene::prepare(&board, SexcrandrBridge::discover()) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.preparing = false;
                if !this.dirty {
                    this.status.clear();
                    if let Err(e) = result.and_then(|scene| this.show(scene, cx)) {
                        this.status = format!("{e:#}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn show(&mut self, scene: Scene, cx: &mut Context<Self>) -> anyhow::Result<()> {
        if let Some(s) = &mut self.studio {
            return s.reload(scene);
        }
        let (studio, events) = Studio::start(scene)?;
        self.studio = Some(studio);
        self.status = "Starting SexyRendr…".into();
        cx.spawn(async move |this, cx| {
            while let Ok(event) = events.recv().await {
                if this
                    .update(cx, |this, cx| {
                        this.status.clear();
                        match event {
                            Event::Ready => this.ready = true,
                            Event::Closed => {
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
                                    if let Ok(Ok(Some(path))) = prompt.await {
                                        let result = cx
                                            .background_executor()
                                            .spawn(async move { std::fs::write(path, bytes) })
                                            .await;
                                        if let Err(e) = result {
                                            let _ = this.update(cx, |this, cx| {
                                                this.status = e.to_string();
                                                cx.notify();
                                            });
                                        }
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.prepare(cx);
        let weak = cx.weak_entity();
        let mut root = div()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(0x111318))
            .text_color(rgb(0xdde2eb))
            .text_sm();
        if !self.status.is_empty() {
            root = root.child(
                div()
                    .px_3()
                    .py_2()
                    .child(format!("SexyRendr   {}", self.status))
                    .when(!self.preparing && self.studio.is_none(), |d| {
                        d.child(
                            div()
                                .id("retry-studio")
                                .cursor_pointer()
                                .child("Retry")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.dirty = true;
                                    cx.notify();
                                })),
                        )
                    }),
            );
        }
        if self.ready {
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
