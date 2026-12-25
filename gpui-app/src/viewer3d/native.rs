//! Native child windows, separate Studio windows and in-pane SexyRendr streams.
use super::bridge::Scene;
use anyhow::{Context, Result, ensure};
use gpui::{Bounds, Pixels, Window};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, Stdio},
    sync::{Arc, mpsc},
};

// The stream acknowledges a load asynchronously. Retain both its locator
// and its source assets until then, without retaining old board text.
type SceneDirs = (Arc<tempfile::TempDir>, Option<Arc<tempfile::TempDir>>);

pub struct Studio {
    child: Child,
    commands: mpsc::Sender<String>,
    pub scene: Scene,
    #[cfg(any(target_os = "linux", windows))]
    dock: Option<platform::Dock>,
    visible: bool,
    standalone: bool,
    pub stream: bool,
    pub png: std::path::PathBuf,
    pending: std::collections::VecDeque<SceneDirs>,
}

pub enum Event {
    Ready,
    Frame(std::sync::Arc<gpui::RenderImage>, bool, String, u32),
    Loaded,
    Png(Option<Vec<u8>>),
    State(bool, bool, String),
    Refresh,
    Escape,
    Busy,
    Copy(Vec<u8>),
    Save(Vec<u8>),
    Failed,
    Closed,
}

impl Studio {
    pub fn start(scene: Scene) -> Result<(Self, async_channel::Receiver<Event>)> {
        let mut cmd = scene.bridge.command()?;
        let png = scene.dir.path().join("studio.png");
        let standalone =
            std::env::var_os("KICAD_BLOOD_STUDIO_WINDOW").as_deref() == Some("1".as_ref());
        let stream = !standalone
            && (!cfg!(any(target_os = "linux", windows))
                || std::env::var_os("KICAD_BLOOD_STUDIO_STREAM").as_deref() == Some("1".as_ref()));
        if stream {
            cmd.arg("--serve");
        } else if standalone {
            cmd.env("BACKPLANE_STUDIO_LIVE", "1");
        } else {
            #[cfg(target_os = "linux")]
            cmd.env("SDL_VIDEODRIVER", "x11");
            cmd.env("BACKPLANE_SEXCRANDR_EMBED", "1")
                .env("BACKPLANE_STUDIO_COPY", &png);
        }
        let mut child = cmd
            .arg("--scene")
            .arg(&scene.manifest)
            .args(["--width", "960", "--height", "640"])
            .current_dir(scene.dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut input = child.stdin.take().unwrap();
        let output = child.stdout.take().unwrap();
        let (commands, rx) = mpsc::channel::<String>();
        std::thread::spawn(move || {
            for line in rx {
                if input.write_all(line.as_bytes()).is_err() {
                    break;
                }
            }
        });
        let (tx, events) = async_channel::bounded(if stream { 2 } else { 16 });
        if standalone {
            tx.try_send(Event::Ready).ok();
        }
        let scratch = scene.dir.clone();
        let output_png = png.clone();
        std::thread::spawn(move || {
            let _scratch = scratch;
            let png = output_png;
            let mut reader = BufReader::new(output);
            let mut line = String::new();
            loop {
                line.clear();
                if !matches!(reader.read_line(&mut line), Ok(n) if n > 0) {
                    break;
                }
                let line = line.trim_end();

                let event = match line {
                    x if stream && x.starts_with("frame ") => {
                        let Some(frame) = super::view::stream::read_frame(x, &mut reader) else {
                            break;
                        };
                        frame
                    }
                    "loaded" if stream => Event::Loaded,
                    "png ok" | "png failed" if stream => {
                        let data = if line == "png ok" {
                            std::fs::read(&png).ok()
                        } else {
                            None
                        };
                        let _ = std::fs::remove_file(&png);
                        Event::Png(data.filter(|p| p.starts_with(b"\x89PNG\r\n\x1a\n")))
                    }
                    "window" => Event::Ready,
                    "refresh" => Event::Refresh,
                    "escape" => Event::Escape,
                    x if x.starts_with("state ") => {
                        let mut fields = x.split_whitespace().skip(1);
                        Event::State(
                            fields.next() == Some("1"),
                            fields.next() == Some("1"),
                            fields.next().unwrap_or("custom").to_owned(),
                        )
                    }
                    "busy" => Event::Busy,
                    "failed" => Event::Failed,
                    "snapshot" | "copied" => match std::fs::read(&png) {
                        Ok(bytes) if bytes.starts_with(b"\x89PNG\r\n\x1a\n") => {
                            let _ = std::fs::remove_file(&png);
                            if line == "snapshot" {
                                Event::Save(bytes)
                            } else {
                                Event::Copy(bytes)
                            }
                        }
                        _ => Event::Failed,
                    },
                    _ => continue,
                };
                if tx.send_blocking(event).is_err() {
                    return;
                }
            }
            let _ = tx.send_blocking(Event::Closed);
        });
        Ok((
            Self {
                child,
                commands,
                scene,
                #[cfg(any(target_os = "linux", windows))]
                dock: None,
                visible: false,
                standalone,
                stream,
                png,
                pending: Default::default(),
            },
            events,
        ))
    }
    pub fn send(&self, line: String) {
        let _ = self.commands.send(format!("{line}\n"));
    }
    pub fn loaded(&mut self) {
        self.pending.pop_front();
    }
    pub fn standalone(&self) -> bool {
        self.standalone
    }
    pub fn action(&self, command: &'static str) {
        let command = if self.standalone && command == "inspector" {
            "studio"
        } else {
            command
        };
        let _ = self.commands.send(format!("{command}\n"));
    }
    pub fn reload(&mut self, scene: Scene) -> Result<()> {
        let path = scene.manifest.to_str().context("Invalid scene path")?;
        ensure!(
            !path.contains(['\r', '\n']) && path.len() < 16378,
            "Unsupported scene path"
        );
        self.commands.send(format!("load {path}\n"))?;
        let previous = std::mem::replace(&mut self.scene, scene);
        if self.stream {
            self.pending
                .push_back((previous.dir, previous.snapshot.map(|s| s.dir.clone())));
        }
        Ok(())
    }
    pub fn hide(&mut self) {
        if self.stream || self.standalone || !self.visible {
            return;
        }
        #[cfg(any(target_os = "linux", windows))]
        if let Some(dock) = &self.dock {
            dock.hide();
        }
        self.visible = false;
        let _ = self.commands.send("0".into());
    }
    pub fn place(&mut self, b: Bounds<Pixels>, window: &Window) -> Result<()> {
        if self.standalone {
            return Ok(());
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        let _ = (b, window);
        #[cfg(any(target_os = "linux", windows))]
        {
            if self.dock.is_none() {
                self.dock = Some(platform::Dock::adopt(self.child.id(), window)?);
            }
            let scale = window.scale_factor();
            if self.dock.as_mut().unwrap().place(b, scale, !self.visible)? {
                let config = serde_json::json!({"scale":scale,"drag":["rotate","pan","pan","pan","rotate","rotate"],"wheel":["zoom","zoom","zoom","zoom"]});
                self.commands.send(format!("bindings {config}\n"))?;
            }
        }
        if !self.visible {
            self.commands.send("1".into())?;
            self.visible = true;
        }
        Ok(())
    }
}
impl Drop for Studio {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(windows)]
#[path = "win32.rs"]
mod platform;

#[cfg(any(target_os = "linux", windows))]
fn physical_rect(b: Bounds<Pixels>, scale: f32) -> Result<[i32; 4]> {
    let [x, y, r, d] =
        [b.left(), b.top(), b.right(), b.bottom()].map(|p| (f32::from(p) * scale).round());
    ensure!(
        [x, y, r, d]
            .iter()
            .all(|n| n.is_finite() && n.abs() < 32768.),
        "Invalid studio bounds"
    );
    Ok([
        x as i32,
        y as i32,
        (r - x).max(1.) as i32,
        (d - y).max(1.) as i32,
    ])
}

#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use x11rb::{
        connection::Connection,
        protocol::xproto::{AtomEnum, ConfigureWindowAux, ConnectionExt},
        rust_connection::RustConnection,
    };
    pub struct Dock {
        conn: RustConnection,
        id: u32,
        last: Option<[i32; 4]>,
        scale: f32,
    }
    // While the pointer is above SDL the X server routes keys there, even
    // with the GPUI parent focused. SDL ignores modified keys in embedded
    // mode. Relay those to the editor without grabbing desktop shortcuts.
    fn forward_shortcuts(child: u32, parent: u32) -> Result<()> {
        use x11rb::protocol::{
            Event,
            xproto::{ChangeWindowAttributesAux, EventMask, KeyButMask},
        };
        let (conn, _) = x11rb::connect(None)?;
        conn.change_window_attributes(
            child,
            &ChangeWindowAttributesAux::new().event_mask(
                EventMask::KEY_PRESS | EventMask::KEY_RELEASE | EventMask::STRUCTURE_NOTIFY,
            ),
        )?
        .check()?;
        std::thread::spawn(move || {
            while let Ok(event) = conn.wait_for_event() {
                let (mut key, mask) = match event {
                    Event::DestroyNotify(_) => break,
                    Event::KeyPress(k) => (k, EventMask::KEY_PRESS),
                    Event::KeyRelease(k) => (k, EventMask::KEY_RELEASE),
                    _ => continue,
                };
                if key.response_type & 0x80 != 0
                    || !key
                        .state
                        .intersects(KeyButMask::MOD1 | KeyButMask::CONTROL | KeyButMask::MOD4)
                {
                    continue;
                }
                key.event = parent;
                key.child = child;
                if conn.send_event(false, parent, mask, key).is_err() || conn.flush().is_err() {
                    break;
                }
            }
        });
        Ok(())
    }
    impl Dock {
        pub fn adopt(pid: u32, window: &gpui::Window) -> Result<Self> {
            let parent = match HasWindowHandle::window_handle(window)
                .map_err(|e| anyhow::anyhow!("{e}"))?
                .as_raw()
            {
                RawWindowHandle::Xlib(w) => w.window as u32,
                RawWindowHandle::Xcb(w) => w.window.get(),
                _ => anyhow::bail!("SexyRendr docking requires X11"),
            };
            let (conn, screen) = x11rb::connect(None)?;
            let root = conn.setup().roots[screen].root;
            let atom = conn.intern_atom(false, b"_NET_WM_PID")?.reply()?.atom;
            let children = conn.query_tree(root)?.reply()?.children;
            let id = children
                .into_iter()
                .rev()
                .find(|&id| {
                    conn.get_property(false, id, atom, AtomEnum::CARDINAL, 0, 1)
                        .ok()
                        .and_then(|c| c.reply().ok())
                        .and_then(|v| v.value32()?.next())
                        == Some(pid)
                })
                .context("SexyRendr window unavailable")?;
            conn.reparent_window(id, parent, 0, 0)?.check()?;
            forward_shortcuts(id, parent)?;
            Ok(Self {
                conn,
                id,
                last: None,
                scale: 0.,
            })
        }
        pub fn hide(&self) {
            let _ = self.conn.unmap_window(self.id);
            let _ = self.conn.flush();
        }
        pub fn place(&mut self, b: Bounds<Pixels>, s: f32, show: bool) -> Result<bool> {
            let rect = physical_rect(b, s)?;
            let [x, y, width, height] = rect;
            if self.last != Some(rect) || show {
                self.conn.configure_window(
                    self.id,
                    &ConfigureWindowAux::new()
                        .x(x)
                        .y(y)
                        .width(width as u32)
                        .height(height as u32),
                )?;
                if show {
                    self.conn.map_window(self.id)?;
                }
                self.conn.flush()?;
                self.last = Some(rect);
            }
            Ok(std::mem::replace(&mut self.scale, s) != s)
        }
    }
}

#[cfg(all(test, any(target_os = "linux", windows)))]
#[test]
fn native_child_edges_match_at_fractional_scales() {
    use gpui::{point, px, size};
    let b = Bounds::new(point(px(1.), px(35.)), size(px(801.), px(517.)));
    assert_eq!(physical_rect(b, 1.).unwrap(), [1, 35, 801, 517]);
    assert_eq!(physical_rect(b, 1.25).unwrap(), [1, 44, 1002, 646]);
    assert_eq!(physical_rect(b, 1.5).unwrap(), [2, 53, 1201, 775]);
    assert!(physical_rect(b, f32::NAN).is_err());
}
