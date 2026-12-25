use gpui::{App, Application, Bounds, PromptLevel, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};
use kicad_blood_gpui::editors::pane::{KicadBloodPane, Options, Preload};
use std::{path::PathBuf, time::Instant};

const USAGE: &str = "kicad-blood [--ipc SOCKET] [--timings] [--exit-after SECONDS] [FILE.kicad_pro|.kicad_sch|.kicad_pcb|.kicad_mbsch|.kicad_mbasm|.gbr|.gbrjob|.drl]";

fn main() {
    let started = Instant::now();
    // SAFETY: nothing has started a thread yet.
    #[cfg(target_os = "linux")]
    unsafe {
        kicad_blood_gpui::gpus::narrow()
    };
    env_logger::init();
    let mut options = Options { started, path: None, socket: None, timings: false };
    let mut exit_after = None;
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--ipc") => options.socket = args.next().map(PathBuf::from),
            Some("--timings") => options.timings = true,
            Some("--exit-after") => exit_after = args.next().and_then(|s| s.to_str()?.parse::<f64>().ok()),
            Some("-h" | "--help") => return println!("{USAGE}"),
            Some(flag) if flag.starts_with('-') => {
                eprintln!("Unknown option {flag}\n{USAGE}");
                std::process::exit(2);
            }
            _ => options.path = Some(std::path::absolute(&arg).unwrap_or(arg.into())),
        }
    }
    let early = options.path.clone().map(|p| Preload::start(p, None));
    Application::new()
        .with_assets(kicad_blood_gpui::ui::icons::Assets)
        .run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1500.), px(950.)), cx);
        let window = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions { title: Some("KiCad".into()), ..Default::default() }),
            ..Default::default()
        };
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let opened = cx.open_window(window, |window, cx| {
            let pane = cx.new(|cx| KicadBloodPane::preloaded(options, early, window, cx));
            let editor = pane.downgrade();
            window.on_window_should_close(cx, move |window, cx| {
                let Some(pane) = editor.upgrade() else { return true };
                let unsaved = pane.update(cx, |p, cx| p.unsaved(cx));
                if unsaved.is_empty() {
                    return true;
                }
                let names: Vec<_> = unsaved.iter().map(|p| p.display().to_string()).collect();
                let answer = window.prompt(
                    PromptLevel::Warning,
                    "Save changes before closing?",
                    Some(&names.join("\n")),
                    &["Save", "Discard", "Cancel"],
                    cx,
                );
                cx.spawn(async move |cx| {
                    let choice = answer.await.unwrap_or(2);
                    let _ = cx.update(|cx| match choice {
                        0 if pane.update(cx, |p, cx| p.save_all(cx)).is_ok() => cx.quit(),
                        1 => cx.quit(),
                        _ => {}
                    });
                })
                .detach();
                false
            });
            pane
        });
        if let Err(e) = opened {
            eprintln!("Could not open a window: {e}");
            cx.quit();
        }
        cx.activate(true);
        if let Some(seconds) = exit_after {
            cx.spawn(async move |cx| {
                cx.background_executor().timer(std::time::Duration::from_secs_f64(seconds)).await;
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        }
    });
}
