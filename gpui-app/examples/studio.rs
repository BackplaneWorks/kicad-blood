//! Smoke-test the embedded studio with a real PCB, independently of the Blood FFI.
//! cargo run --example studio -- board.kicad_pcb
use gpui::{Application, WindowOptions, prelude::*};
use kicad_blood_gpui::{
    ui::icons::Assets,
    viewer3d::{Board3dSummary, Viewer3dView},
};

fn main() -> anyhow::Result<()> {
    let path = std::env::args_os()
        .skip(1)
        .find(|arg| arg != "--timings")
        .ok_or_else(|| anyhow::anyhow!("Pass a .kicad_pcb file"))?;
    let board = Board3dSummary::from_kicad_pcb(std::path::Path::new(&path))?;
    Application::new().with_assets(Assets).run(move |cx| {
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit()
            }
        })
        .detach();
        cx.open_window(WindowOptions::default(), move |_, cx| {
            cx.new(|_| Viewer3dView::new(board))
        })
        .expect("Open studio window");
        cx.activate(true);
    });
    Ok(())
}
