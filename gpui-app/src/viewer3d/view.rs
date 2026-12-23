//! Native GPUI 3D PCB Viewer (`Viewer3dView`) backed by Instant 3D + SexyRendr (`wgpu`).
//!
//! Zero wxWidgets, zero continuous repaint loops: renders only on camera input, board changes,
//! or async SexyRendr frame completion.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    div, img, px, rgb, Context, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement, Render, RenderImage, ScrollWheelEvent,
    SharedString, Styled, Window,
};

use super::bridge::{
    capture_3d_png, rasterize_board_bgra, ActorLease3d, Board3dSummary, CaptureReport,
    DeltaDebouncer, RenderRequest, RenderedFrame, SexcrandrBridge,
};
use super::camera::{CameraShot, OrbitCamera, RenderMode, StudioBackdrop};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DragKind {
    Orbit,
    Pan,
}

/// Embeddable GPUI 3D PCB viewer pane.
pub struct Viewer3dView {
    pub board: Board3dSummary,
    pub camera: OrbitCamera,
    pub studio: StudioBackdrop,
    pub mode: RenderMode,
    pub bridge: SexcrandrBridge,
    pub scene_json: Option<PathBuf>,
    pub active_actors: Vec<ActorLease3d>,
    image: Option<Arc<RenderImage>>,
    last_backend: &'static str,
    last_render_ms: f64,
    status_note: Option<String>,
    viewport_px: [u32; 2],
    drag: Option<(DragKind, [f32; 2])>,
    render_ticket: u64,
    debouncer: DeltaDebouncer,
    discovered: bool,
    dirty: bool,
}

impl Default for Viewer3dView {
    fn default() -> Self {
        Self::new(Board3dSummary::demo_board())
    }
}

impl Viewer3dView {
    /// Zero-disk-I/O, zero-rasterization constructor so cold GPUI launch stays well under 150 ms.
    /// Discovery of `backplane-sexcrandr` and `scene.json` runs lazily off the UI thread on first render.
    pub fn new(board: Board3dSummary) -> Self {
        let mut camera = OrbitCamera::default();
        camera.frame_shot(board.center_mm(), board.radius_mm(), CameraShot::Hero);
        Self {
            board,
            camera,
            studio: StudioBackdrop::Dark,
            mode: RenderMode::Instant,
            bridge: SexcrandrBridge::default(),
            scene_json: None,
            active_actors: Vec::new(),
            image: None,
            last_backend: "Instant 3D",
            last_render_ms: 0.0,
            status_note: None,
            viewport_px: [640, 400],
            drag: None,
            render_ticket: 0,
            debouncer: DeltaDebouncer::default(),
            discovered: false,
            dirty: true,
        }
    }

    /// Replace the displayed PCB and re-frame the camera to Hero (e.g. opening a different board).
    pub fn set_board(&mut self, board: Board3dSummary, cx: &mut Context<Self>) {
        self.camera
            .frame_shot(board.center_mm(), board.radius_mm(), CameraShot::Hero);
        self.board = board;
        self.scene_json = None;
        self.discovered = false;
        self.status_note = None;
        self.dirty = true;
        self.ensure_discovered_async(cx);
        cx.notify();
    }

    /// Live-sync board geometry from Blood FFI / 10x IPC / multi-actor delta streams while
    /// preserving the active camera and never interrupting an in-progress drag.
    /// Instant 3D updates immediately; SexyRendr PBR/PathTrace re-renders are debounced (250 ms)
    /// so burst agent edits coalesce into a single GPU pass.
    pub fn sync_board_live(&mut self, board: Board3dSummary, cx: &mut Context<Self>) {
        self.board = board;
        self.dirty = true;
        self.refresh_instant();
        if self.mode != RenderMode::Instant {
            let generation = self.debouncer.note_delta();
            let delay = Duration::from_millis(self.debouncer.debounce_ms);
            cx.spawn(async move |weak, cx| {
                cx.background_executor().timer(delay).await;
                let _ = weak.update(cx, |this, cx| {
                    if this.debouncer.should_fire(generation, this.drag.is_some()) {
                        this.kick_sexcrandr_render(cx);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        cx.notify();
    }

    /// Update the live multi-actor presence list displayed in the 3D status strip.
    pub fn set_active_actors(&mut self, actors: Vec<ActorLease3d>, cx: &mut Context<Self>) {
        if self.active_actors != actors {
            self.active_actors = actors;
            cx.notify();
        }
    }

    /// Programmatic camera control for 10x IPC live camera sync.
    pub fn set_camera_angles(
        &mut self,
        yaw_deg: f32,
        pitch_deg: f32,
        distance_mm: Option<f32>,
        cx: &mut Context<Self>,
    ) {
        self.camera.yaw_deg = yaw_deg.rem_euclid(360.0);
        self.camera.pitch_deg = pitch_deg.clamp(-89.5, 89.5);
        if let Some(d) = distance_mm {
            if d.is_finite() && d > 0.0 {
                self.camera.distance_mm = d.clamp(8.0, 5000.0);
            }
        }
        self.camera.shot = None;
        self.dirty = true;
        self.refresh_for_current_mode(cx);
        cx.notify();
    }

    /// Programmatic 3D PNG capture (used by Export -> 3D Render and 10x IPC `capture_3d`).
    pub fn capture_png(&self, out_png: &std::path::Path, width: u32, height: u32) -> Result<CaptureReport, String> {
        let req = RenderRequest {
            width: width.clamp(64, 3840),
            height: height.clamp(64, 2160),
            camera: self.camera,
            studio: self.studio,
            mode: self.mode,
            samples: if self.mode == RenderMode::SexcrandrPathTrace { 32 } else { 1 },
            scene_json: self.scene_json.clone(),
        };
        capture_3d_png(&self.board, &self.bridge, &req, out_png)
    }

    fn ensure_discovered_async(&mut self, cx: &mut Context<Self>) {
        if self.discovered {
            return;
        }
        self.discovered = true;
        let source_path = self.board.source_path.clone();
        cx.spawn(async move |weak, cx| {
            let (bridge, scene_json) = cx
                .background_executor()
                .spawn(async move {
                    let bridge = SexcrandrBridge::discover();
                    let scene = source_path
                        .as_deref()
                        .and_then(SexcrandrBridge::discover_scene_json);
                    (bridge, scene)
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.bridge = bridge;
                this.scene_json = scene_json;
                cx.notify();
            });
        })
        .detach();
    }

    /// Jump to a preset camera shot.
    pub fn set_shot(&mut self, shot: CameraShot, cx: &mut Context<Self>) {
        self.camera
            .frame_shot(self.board.center_mm(), self.board.radius_mm(), shot);
        self.dirty = true;
        self.refresh_for_current_mode(cx);
    }

    /// Switch between Instant 3D, SexyRendr PBR, and SexyRendr PathTrace.
    pub fn set_mode(&mut self, mode: RenderMode, cx: &mut Context<Self>) {
        self.mode = mode;
        self.status_note = None;
        self.dirty = true;
        self.refresh_for_current_mode(cx);
    }

    /// Cycle studio backdrop (`Dark -> Light -> KiCad`).
    pub fn cycle_studio(&mut self, cx: &mut Context<Self>) {
        self.studio = self.studio.next();
        self.dirty = true;
        self.refresh_for_current_mode(cx);
    }

    fn refresh_for_current_mode(&mut self, cx: &mut Context<Self>) {
        match self.mode {
            RenderMode::Instant => {
                self.render_ticket = self.render_ticket.wrapping_add(1);
                self.refresh_instant();
            }
            RenderMode::SexcrandrRealtime | RenderMode::SexcrandrPathTrace => {
                // Always keep an immediate preview visible while SexyRendr renders off-thread.
                self.refresh_instant();
                self.kick_sexcrandr_render(cx);
            }
        }
    }

    fn refresh_instant(&mut self) {
        let [w, h] = self.viewport_px;
        let frame = rasterize_board_bgra(
            &self.board,
            &self.camera,
            self.studio,
            w.min(960),
            h.min(640),
        );
        self.apply_frame(frame);
        self.dirty = false;
    }

    fn kick_sexcrandr_render(&mut self, cx: &mut Context<Self>) {
        if !self.bridge.is_available() {
            self.status_note = Some("backplane-sexcrandr not found; showing Instant 3D".into());
            return;
        }
        let Some(scene_json) = self.scene_json.clone() else {
            self.status_note =
                Some("No cached .kicad-mcp/sexcrandr scene.json; showing Instant 3D".into());
            return;
        };
        let req = RenderRequest {
            width: self.viewport_px[0].clamp(320, 1280),
            height: self.viewport_px[1].clamp(240, 800),
            camera: self.camera,
            studio: self.studio,
            mode: self.mode,
            samples: if self.mode == RenderMode::SexcrandrPathTrace {
                16
            } else {
                1
            },
            scene_json: Some(scene_json),
        };
        self.render_ticket = self.render_ticket.wrapping_add(1);
        let ticket = self.render_ticket;
        let bridge = self.bridge.clone();
        self.status_note = Some(format!("Rendering {}...", self.mode.label()));
        cx.spawn(async move |weak, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { bridge.render_headless(&req) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.render_ticket != ticket {
                    return;
                }
                match res {
                    Ok(frame) => {
                        this.status_note = None;
                        this.apply_frame(frame);
                    }
                    Err(err) => {
                        this.status_note = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_frame(&mut self, frame: RenderedFrame) {
        self.last_backend = frame.backend;
        self.last_render_ms = frame.elapsed.as_secs_f64() * 1000.0;
        if let Some(buf) = image::RgbaImage::from_raw(frame.width, frame.height, frame.bgra) {
            self.image = Some(Arc::new(RenderImage::new(vec![image::Frame::new(buf)])));
        }
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let kind = match event.button {
            MouseButton::Left => DragKind::Orbit,
            MouseButton::Middle | MouseButton::Right => DragKind::Pan,
            _ => return,
        };
        let x: f32 = event.position.x.into();
        let y: f32 = event.position.y.into();
        self.drag = Some((kind, [x, y]));
        cx.notify();
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let Some((kind, prev)) = self.drag else {
            return;
        };
        let x: f32 = event.position.x.into();
        let y: f32 = event.position.y.into();
        let dx = x - prev[0];
        let dy = y - prev[1];
        if dx.abs() < 0.25 && dy.abs() < 0.25 {
            return;
        }
        self.drag = Some((kind, [x, y]));
        match kind {
            DragKind::Orbit => self.camera.orbit(dx, dy),
            DragKind::Pan => self.camera.pan(dx, dy, self.viewport_px[1] as f32),
        }
        self.refresh_instant();
        cx.notify();
    }

    fn on_mouse_up(&mut self, _event: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            let had_live_delta = self.debouncer.take_pending_after_drag();
            if self.mode != RenderMode::Instant && (had_live_delta || self.bridge.is_available()) {
                self.kick_sexcrandr_render(cx);
            }
            cx.notify();
        }
    }

    fn on_scroll(&mut self, event: &ScrollWheelEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let dy: f32 = match event.delta {
            gpui::ScrollDelta::Lines(p) => p.y,
            gpui::ScrollDelta::Pixels(p) => {
                let py: f32 = p.y.into();
                py / 32.0
            }
        };
        let factor = if dy > 0.0 { 0.88 } else { 1.14 };
        self.camera.zoom(factor);
        self.refresh_instant();
        cx.notify();
    }
}

impl Render for Viewer3dView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.discovered {
            self.ensure_discovered_async(cx);
        }
        if self.dirty {
            self.refresh_instant();
        }

        let [bw, bh] = self.board.dimensions_mm();
        let sexcrandr_ready = self.bridge.is_available() && self.scene_json.is_some();

        // Top toolbar (square corners, minimal copy per Backplane desktop conventions).
        let mut toolbar = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .h(px(30.0))
            .px(px(8.0))
            .bg(rgb(0x161922))
            .border_b_1()
            .border_color(rgb(0x282d3a))
            .text_xs()
            .text_color(rgb(0xd4d9e4));

        // Left: Camera preset buttons.
        let mut shot_bar = div().flex().flex_row().items_center().gap(px(4.0));
        for &shot in CameraShot::TOOLBAR_PRESETS {
            let active = self.camera.shot == Some(shot);
            shot_bar = shot_bar.child(
                div()
                    .px(px(6.0))
                    .py(px(2.0))
                    .bg(if active { rgb(0x2d4a7c) } else { rgb(0x1f2430) })
                    .border_1()
                    .border_color(if active { rgb(0x4b78c7) } else { rgb(0x2d3342) })
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.set_shot(shot, cx);
                            cx.notify();
                        }),
                    )
                    .child(shot.label()),
            );
        }

        // Right: Mode selector + Studio + Pop Out.
        let mut right_bar = div().flex().flex_row().items_center().gap(px(4.0));
        for mode in [
            RenderMode::Instant,
            RenderMode::SexcrandrRealtime,
            RenderMode::SexcrandrPathTrace,
        ] {
            let active = self.mode == mode;
            right_bar = right_bar.child(
                div()
                    .px(px(6.0))
                    .py(px(2.0))
                    .bg(if active { rgb(0x23533a) } else { rgb(0x1f2430) })
                    .border_1()
                    .border_color(if active { rgb(0x3a9464) } else { rgb(0x2d3342) })
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.set_mode(mode, cx);
                            cx.notify();
                        }),
                    )
                    .child(mode.label()),
            );
        }

        right_bar = right_bar.child(
            div()
                .px(px(6.0))
                .py(px(2.0))
                .bg(rgb(0x1f2430))
                .border_1()
                .border_color(rgb(0x2d3342))
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.cycle_studio(cx);
                        cx.notify();
                    }),
                )
                .child(format!("Studio: {}", self.studio.label())),
        );

        if sexcrandr_ready {
            right_bar = right_bar.child(
                div()
                    .px(px(6.0))
                    .py(px(2.0))
                    .bg(rgb(0x2b3347))
                    .border_1()
                    .border_color(rgb(0x465578))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            if let Some(scene) = this.scene_json.as_deref() {
                                let shot = this.camera.shot.unwrap_or(CameraShot::Hero);
                                if let Err(e) = this.bridge.spawn_interactive(scene, shot, this.studio) {
                                    this.status_note = Some(e);
                                    cx.notify();
                                }
                            }
                        }),
                    )
                    .child("Pop Out"),
            );
        }

        toolbar = toolbar.child(shot_bar).child(right_bar);

        // Center: Interactive 3D image viewport.
        let mut viewport = div()
            .flex_1()
            .size_full()
            .bg(rgb(0x10131a))
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::on_mouse_up))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::on_mouse_up))
            .on_scroll_wheel(cx.listener(Self::on_scroll));

        if let Some(render_img) = self.image.clone() {
            viewport = viewport.child(img(render_img).size_full());
        } else {
            viewport = viewport.child(
                div()
                    .text_sm()
                    .text_color(rgb(0x8a93a6))
                    .child("No 3D frame rendered"),
            );
        }

        // Bottom status strip (includes live co-editing actor badges when active).
        let actors_suffix = if self.active_actors.is_empty() {
            String::new()
        } else {
            let names: Vec<&str> = self.active_actors.iter().map(|a| a.actor.as_str()).collect();
            format!("  |  Live: {}", names.join(", "))
        };
        let status_left = format!(
            "{}  |  {:.1} x {:.1} mm  |  {} parts, {} pads, {} tracks{}",
            self.board.name,
            bw,
            bh,
            self.board.components.len(),
            self.board.pads.len(),
            self.board.tracks.len(),
            actors_suffix
        );
        let status_right = if let Some(note) = &self.status_note {
            note.clone()
        } else {
            format!(
                "{} ({:.1} ms)  |  yaw {:.0}° pitch {:.0}° dist {:.0}mm",
                self.last_backend,
                self.last_render_ms,
                self.camera.yaw_deg,
                self.camera.pitch_deg,
                self.camera.distance_mm
            )
        };

        let footer = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .h(px(22.0))
            .px(px(8.0))
            .bg(rgb(0x13161e))
            .border_t_1()
            .border_color(rgb(0x282d3a))
            .text_xs()
            .text_color(rgb(0x9aa4b8))
            .child(SharedString::from(status_left))
            .child(SharedString::from(status_right));

        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(0x10131a))
            .child(toolbar)
            .child(viewport)
            .child(footer)
    }
}
