//! In-pane SexyRendr surface on platforms without cross-process child windows.
use super::{Event, Viewer3dView};
use gpui::{prelude::*, *};
use std::{io::Read, sync::Arc};

pub(in crate::viewer3d) fn read_frame(header: &str, input: &mut impl Read) -> Option<Event> {
    let mut fields = header.split_whitespace().skip(1);
    let count: usize = fields.next()?.parse().ok()?;
    let width: u32 = fields.next()?.parse().ok()?;
    let height: u32 = fields.next()?.parse().ok()?;
    let samples = fields.next()?.parse().ok()?;
    let ortho = fields.next()? == "1";
    let shot = fields.next()?.to_owned();
    if !(1..=16 * 1024 * 1024).contains(&count)
        || !(1..=2560).contains(&width)
        || !(1..=1600).contains(&height)
    {
        return None;
    }
    let mut jpeg = vec![0; count];
    input.read_exact(&mut jpeg).ok()?;
    let mut reader =
        image::ImageReader::with_format(std::io::Cursor::new(jpeg), image::ImageFormat::Jpeg);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(width);
    limits.max_image_height = Some(height);
    reader.limits(limits);
    let mut pixels = reader.decode().ok()?.into_rgba8();
    if pixels.dimensions() != (width, height) {
        return None;
    }
    for p in pixels.pixels_mut() {
        p.0.swap(0, 2);
    }
    Some(Event::Frame(
        Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])),
        ortho,
        shot,
        samples,
    ))
}

#[derive(Default)]
pub(super) struct Panel {
    pub image: Option<Arc<RenderImage>>,
    pub samples: u32,
    bounds: Bounds<Pixels>,
    size: (u32, u32),
    drag: Option<Point<Pixels>>,
    pub(super) copy: Option<bool>,
    flip: bool,
    ev: i32,
    aperture: i32,
    light: bool,
    preview: bool,
}

impl Panel {
    pub fn cancel_drag(&mut self) {
        self.drag = None;
    }
    pub fn release(&mut self, cx: &mut App) {
        if let Some(old) = self.image.take() {
            cx.drop_image(old, None);
        }
    }
    pub fn png(&mut self, data: Option<Vec<u8>>) -> Event {
        match (self.copy.take(), data) {
            (Some(true), Some(bytes)) => Event::Copy(bytes),
            (Some(false), Some(bytes)) => Event::Save(bytes),
            _ => Event::Failed,
        }
    }
}

impl Viewer3dView {
    pub(super) fn run_action(&mut self, action: &'static str, cx: &mut Context<Self>) {
        if matches!(action, "copy" | "export") && !self.current_scene() {
            return;
        }
        let Some(s) = self.studio.as_ref() else {
            return;
        };
        let layer = ["components", "mask", "silk", "copper"]
            .iter()
            .position(|key| *key == action);
        if let Some(i) = layer {
            self.layers[i] ^= true;
        }
        if !s.stream {
            s.action(action);
        } else if let Some(i) = layer {
            s.send(format!("set {action} {}", self.layers[i] as u8));
        } else {
            let panel = &mut self.stream;
            match action {
                "copy" | "export" => {
                    if panel.copy.is_some() {
                        return;
                    }
                    let Some(path) = s
                        .png
                        .to_str()
                        .filter(|p| !p.contains(['\r', '\n']) && p.len() < 16378)
                    else {
                        self.status = "Invalid PNG path".into();
                        cx.notify();
                        return;
                    };
                    panel.copy = Some(action == "copy");
                    self.status = "Rendering PNG…".into();
                    s.send(format!("png {path}"));
                }
                "inspector" => self.inspector ^= true,
                "flip" => {
                    panel.flip ^= true;
                    s.send(format!("set flip {}", panel.flip as u8));
                }
                "ortho" => {
                    self.ortho ^= true;
                    s.send(format!("set ortho {}", self.ortho as u8));
                }
                "fit" => s.action("fit"),
                "darker" | "brighter" => {
                    panel.ev =
                        (panel.ev + if action == "brighter" { 1 } else { -1 }).clamp(-16, 16);
                    s.send(format!("exposure {}", panel.ev as f32 / 4.));
                }
                "open" | "close" => {
                    panel.aperture =
                        (panel.aperture + if action == "close" { 1 } else { -1 }).clamp(-16, 14);
                    s.send(format!("aperture {}", 18 + panel.aperture));
                }
                "background" => {
                    panel.light ^= true;
                    s.send(format!("background {}", panel.light as u8));
                }
                "preview" => {
                    panel.preview ^= true;
                    s.send(format!("set realtime {}", panel.preview as u8));
                }
                _ => s.send(format!("shot {action}")),
            }
        }
        cx.notify();
    }
    pub(super) fn stream_canvas(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let weak = cx.weak_entity();
        let mut surface = div().flex_1().min_h_0().w_full().overflow_hidden();
        for button in [MouseButton::Left, MouseButton::Right, MouseButton::Middle] {
            surface = surface
                .on_mouse_down(
                    button,
                    cx.listener(|this, e: &MouseDownEvent, _, cx| {
                        this.stream.drag = Some(e.position);
                        cx.stop_propagation();
                    }),
                )
                .on_mouse_up(button, cx.listener(|this, _, _, _| this.stream.drag = None));
        }
        surface
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, _| {
                let Some(button) = e.pressed_button else {
                    this.stream.drag = None;
                    return;
                };
                let Some(origin) = &mut this.stream.drag else {
                    return;
                };
                let previous = std::mem::replace(origin, e.position);
                let Some(studio) = &this.studio else {
                    return;
                };
                let d = e.position - previous;
                let (x, y) = (f32::from(d.x), f32::from(d.y));
                let h = f32::from(this.stream.bounds.size.height).max(1.);
                if button != MouseButton::Left || e.modifiers.shift {
                    studio.send(format!("pan {} {}", x / h, y / h));
                } else if e.modifiers.alt {
                    studio.send(format!("roll {x}"));
                } else {
                    studio.send(format!("orbit {x} {y}"));
                }
            }))
            .on_scroll_wheel(cx.listener(|this, e: &ScrollWheelEvent, _, cx| {
                let Some(studio) = &this.studio else {
                    return;
                };
                let b = this.stream.bounds;
                let h = f32::from(b.size.height).max(1.);
                let p = e.position - b.center();
                let dy = match e.delta {
                    ScrollDelta::Lines(d) => d.y * 40.,
                    ScrollDelta::Pixels(d) => f32::from(d.y),
                };
                let z = 1.004f32.powf(dy.clamp(-200., 200.));
                studio.send(format!(
                    "zoom {z} {} {}",
                    f32::from(p.x) / h,
                    f32::from(p.y) / h
                ));
                cx.stop_propagation();
            }))
            .child(
                canvas(
                    |_, _, _| {},
                    move |b, _, w, cx| {
                        let _ = weak.update(cx, |this, _| {
                            let panel = &mut this.stream;
                            panel.bounds = b;
                            let width = f32::from(b.size.width);
                            let height = f32::from(b.size.height);
                            if width <= 1. || height <= 1. {
                                return;
                            }
                            let scale = w.scale_factor().min(2560. / width).min(1600. / height);
                            let size = (
                                ((width * scale).round() as u32).max(128),
                                ((height * scale).round() as u32).max(128),
                            );
                            if panel.size != size {
                                panel.size = size;
                                if let Some(studio) = &this.studio {
                                    studio.send(format!("size {} {}", size.0, size.1));
                                }
                            }
                            if let Some(frame) = &panel.image {
                                let _ =
                                    w.paint_image(b, Default::default(), frame.clone(), 0, false);
                            }
                        });
                    },
                )
                .size_full(),
            )
    }
    pub(super) fn stream_controls(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        use crate::ui::icons::{Icon, icon};
        let t = self.theme;
        let p = &self.stream;
        let mut row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .bg(t.panel())
            .px_2()
            .py_1()
            .text_size(px(12.));
        for (n, (key, symbol, label, active)) in [
            ("darker", Icon::Minus, "Exposure".to_owned(), false),
            (
                "brighter",
                Icon::Plus,
                format!("{:+.2} EV", p.ev as f32 / 4.),
                false,
            ),
            ("open", Icon::Minus, "Aperture".to_owned(), false),
            ("close", Icon::Plus, format!("f/{}", 18 + p.aperture), false),
            ("background", Icon::Light, "Background".to_owned(), p.light),
            ("preview", Icon::Eye, "Realtime only".to_owned(), p.preview),
        ]
        .into_iter()
        .enumerate()
        {
            row = row.child(
                div()
                    .id(("studio-setting", n))
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .h(px(26.))
                    .cursor_pointer()
                    .bg(if active { t.active() } else { t.raise() })
                    .hover(move |s| s.bg(t.hover()))
                    .child(icon(symbol).text_color(t.text()))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| this.run_action(key, cx))),
            );
        }
        let quality = if p.samples == 0 {
            "Preview".to_string()
        } else {
            format!("{} samples", p.samples)
        };
        row.child(div().text_color(t.dim()).child(quality)).child(
            div()
                .text_color(t.dim())
                .child("Drag to orbit · Shift to pan · Alt to roll"),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Event, read_frame};
    #[test]
    fn frames_are_bounded_and_do_not_consume_the_next_message() {
        let mut data = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut data)
            .encode(&[255, 0, 0], 1, 1, image::ExtendedColorType::Rgb8)
            .unwrap();
        let header = format!("frame {} 1 1 32 1 top", data.len());
        data.extend_from_slice(b"loaded\n");
        let mut input = data.as_slice();
        let Some(Event::Frame(img, true, shot, 32)) = read_frame(&header, &mut input) else {
            panic!()
        };
        assert_eq!(shot, "top");
        assert!(img.as_bytes(0).unwrap()[2] > 245);
        assert_eq!(input, b"loaded\n");
        assert!(read_frame("frame 4294967295 1 1 0 0 hero", &mut input).is_none());
        assert!(read_frame(&header, &mut input).is_none());
    }
}
