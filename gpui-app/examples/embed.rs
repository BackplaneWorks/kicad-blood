//! Run a real GPUI host with an embedded editor and no IPC socket.
//! cargo run --example embed -- FILE.kicad_pcb GND
//! Use a disposable board or schematic. The smoke test changes only the
//! camera and review state, then exits. Set KB_EMBED_HOLD_MS for screenshots.
//! The comment key (;) prints what the host is handed.
use gpui::{
    App, Application, Bounds, Context, Entity, Window, WindowBounds, WindowOptions, div,
    prelude::*, px, size,
};
use kicad_blood_gpui::{
    editors::pane::{KicadBloodPane, Options, comment::CommentKey},
    ipc::{IpcClient, IpcCommand, IpcContext},
    ui::icons::Assets,
};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

struct Host(Entity<KicadBloodPane>);

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .px_3()
                    .py_1()
                    .bg(gpui::rgb(0x203343))
                    .text_color(gpui::white())
                    .child("Embedded editor   /   In-process review"),
            )
            .child(div().flex_1().min_h_0().child(self.0.clone()))
    }
}

fn check(client: IpcClient, path: PathBuf, net: String) -> Result<(), String> {
    let timeout = Duration::from_secs(30);
    let ctx = IpcContext {
        actor: Some("agent:embed-test".into()),
        document: Some(path.to_str().ok_or("Expected a UTF-8 path")?.to_owned()),
        ..Default::default()
    };
    if client.call(IpcCommand::Ping, timeout)? != "pong" {
        return Err("Ping failed".into());
    }
    client.call(IpcCommand::Open { path }, timeout)?;
    let request = |name: &str, params: Value| {
        client.call_with(
            IpcCommand::Raw {
                cmd: name.into(),
                params,
            },
            ctx.clone(),
            timeout,
        )
    };
    let frame = |after: u64| {
        let start = Instant::now();
        loop {
            let stats = request("GetReviewFocus", json!({"frame_stats_only":true}))?;
            let id = stats["presented"].as_u64().ok_or("Missing frame counter")?;
            if stats["complete"] == true && id > after {
                eprintln!("{stats}");
                break Ok(id);
            }
            if start.elapsed() > timeout {
                break Err(format!("No complete frame after {after}: {stats}"));
            }
            thread::sleep(Duration::from_millis(25));
        }
    };
    let initial = request("GetReviewFocus", json!({}))?;
    if !initial["seq"].is_number() || !initial["spec"].is_null() {
        return Err("Expected a fresh document with no active review".into());
    }
    let before = frame(0)?;
    let focus = request("SetReviewFocus", json!({"spec":{"nets":[net]}}))?;
    frame(before)?;
    let state = request("GetReviewFocus", json!({}))?;
    if state["spec"]["nets"] != json!([net]) || focus["matched_nets"] != json!([net]) {
        return Err(format!("Unexpected review result: {focus}"));
    }
    eprintln!("Review presented: {net}");
    if let Some(ms) = std::env::var("KB_EMBED_HOLD_MS")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        thread::sleep(Duration::from_millis(ms));
    }
    let reviewed = frame(0)?;
    request("ClearReviewFocus", json!({}))?;
    frame(reviewed)?;
    let cleared = request("GetReviewFocus", json!({}))?;
    if !cleared["spec"].is_null() || cleared["seq"] != initial["seq"] {
        return Err(format!("Unexpected state after clear: {cleared}"));
    }
    Ok(())
}

fn main() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    let path = PathBuf::from(args.next().ok_or("Expected a board or schematic")?)
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let net = args
        .next()
        .unwrap_or_else(|| "GND".into())
        .into_string()
        .map_err(|_| "Invalid net name")?;
    let (result, done) = mpsc::channel();
    Application::new()
        .with_assets(Assets)
        .run(move |cx: &mut App| {
            let bounds = Bounds::centered(None, size(px(1500.), px(950.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            };
            cx.open_window(options, |window, cx| {
                let options = Options {
                    started: Instant::now(),
                    path: None,
                    socket: None,
                    timings: false,
                };
                let pane = cx.new(|cx| KicadBloodPane::new(options, window, cx));
                cx.subscribe(&pane, |_, key: &CommentKey, _| eprintln!("Comment key: {}", json!(key))).detach();
                let client = pane.read(cx).client();
                // Calls wait for the pane's UI thread. Run them on a separate
                // thread, leaving GPUI and its background workers free to draw.
                let (tx, rx) = async_channel::bounded(1);
                thread::spawn(move || {
                    let _ = tx.send_blocking(check(client, path, net));
                });
                cx.spawn(async move |cx| {
                    let checked = rx
                        .recv()
                        .await
                        .unwrap_or_else(|_| Err("Host worker stopped".into()));
                    let _ = result.send(checked);
                    let _ = cx.update(|cx| cx.quit());
                })
                .detach();
                cx.new(|_| Host(pane))
            })
            .expect("open host window");
            cx.activate(true);
        });
    done.try_recv()
        .map_err(|_| "Host closed before review finished")?
}
