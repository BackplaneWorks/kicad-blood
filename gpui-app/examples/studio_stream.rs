//! KICAD_BLOOD_STUDIO_STREAM=1 cargo run --features studio-smoke --example studio_stream -- BOARD.kicad_pcb NEW_DIRECTORY
//! Requires the packaged SexyRendr and Blood CLI. Runs on the GPUI main thread,
//! without a window, clipboard mutation, native file chooser, or editor IPC.
use kicad_blood_gpui::viewer3d::{Board3dSummary, view::stream_smoke};
fn main() -> anyhow::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let board = args.next().expect("board path");
    let out = args.next().expect("new output directory");
    let board = Board3dSummary::from_kicad_pcb(std::path::Path::new(&board))?;
    std::fs::create_dir(&out)?;
    gpui::Application::headless().run(move |cx| {
        cx.spawn(async move |cx| {
            let result = stream_smoke::check(board, out.into(), cx).await;
            eprintln!("Studio stream: {result:?}");
            // Flush released entities (including the Studio child) before exiting.
            // macOS headless uses CFRunLoopRun, without an NSApplication to quit.
            let _ = cx.update(|_| ());
            std::process::exit(if result.is_ok() { 0 } else { 1 });
        })
        .detach();
    });
    anyhow::bail!("GPUI exited before the Studio check finished")
}
