//! Interactive renderer integration check. Only the final OS side effects are intercepted.
use super::{Board3dSummary, Event, Viewer3dView};
use anyhow::{Result, bail, ensure};
use gpui::{AppContext, AsyncApp};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

pub async fn check(board: Board3dSummary, out: PathBuf, cx: &mut AsyncApp) -> Result<()> {
    ensure!(
        std::env::var("KICAD_BLOOD_STUDIO_WINDOW").as_deref() != Ok("1")
            && (cfg!(target_os = "macos")
                || std::env::var("KICAD_BLOOD_STUDIO_STREAM").as_deref() == Ok("1")),
        "Set KICAD_BLOOD_STUDIO_STREAM=1 and unset KICAD_BLOOD_STUDIO_WINDOW"
    );
    let (tx, rx) = async_channel::bounded(2);
    let viewer = cx.new(|cx| {
        let mut view = Viewer3dView::new(board);
        view.smoke = Some(tx);
        view.prepare(cx);
        view
    })?;
    let mut means = vec![];
    for step in ["ready", "retry", "top", "copy", "export"] {
        let deadline = Instant::now() + Duration::from_secs(180);
        loop {
            let (ready, status) = viewer.update(cx, |view, cx| -> Result<_> {
                ensure!(
                    view.preparing || view.studio.is_some(),
                    "{}",
                    view.update_error.as_ref().unwrap_or(&view.status)
                );
                if let Some(error) = &view.update_error {
                    bail!("Studio reload failed: {error}");
                }
                let ready = match step {
                    "ready" if view.stream.image.is_some() => {
                        view.finish_preparation(
                            Err(anyhow::anyhow!("simulated update failure")),
                            cx,
                        );
                        ensure!(view.update_error.is_some(), "Lost update failure");
                        view.run_action("copy", cx);
                        view.run_action("export", cx);
                        ensure!(view.stream.copy.is_none(), "Queued stale PNG");
                        view.retry();
                        view.prepare(cx);
                        view.run_action("copy", cx);
                        ensure!(view.stream.copy.is_none(), "Queued PNG during retry");
                        true
                    }
                    "retry" if view.current_scene() => {
                        view.run_action("inspector", cx);
                        ensure!(view.inspector, "Studio panel did not open");
                        view.run_action("top", cx);
                        true
                    }
                    "top" if view.shot == "top" => {
                        view.run_action("copy", cx);
                        true
                    }
                    "copy" | "export" => match rx.try_recv() {
                        Ok(event) => {
                            let bytes = match (step, event) {
                                ("copy", Event::Copy(data)) | ("export", Event::Save(data)) => data,
                                _ => bail!("Unexpected capture response for {step}"),
                            };
                            if step == "copy" {
                                for _ in 0..4 {
                                    view.run_action("brighter", cx);
                                }
                                view.run_action("export", cx);
                            }
                            return Ok((Some(Some(bytes)), String::new()));
                        }
                        Err(async_channel::TryRecvError::Empty) => false,
                        Err(_) => bail!("Studio event channel closed"),
                    },
                    _ => false,
                };
                Ok((ready.then_some(None), view.status.clone()))
            })??;
            if let Some(data) = ready {
                if let Some(bytes) = data {
                    let img = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)?
                        .to_luma8();
                    ensure!(
                        img.width() > 0 && img.height() > 0 && img.iter().min() != img.iter().max(),
                        "Blank PNG"
                    );
                    let mean = img.iter().map(|v| *v as f64).sum::<f64>() / img.len() as f64;
                    means.push(mean);
                    eprintln!("{step}: {:?}, mean luma {mean:.2}", img.dimensions());
                    std::fs::write(out.join(format!("{step}.png")), bytes)?;
                }
                break;
            }
            ensure!(Instant::now() < deadline, "Timed out at {step}: {status}");
            cx.background_executor()
                .timer(Duration::from_millis(40))
                .await;
        }
    }
    ensure!(means[1] > means[0], "Exposure increase had no effect");
    Ok(())
}
