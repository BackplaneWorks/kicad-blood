//! The multi-board schematic alone: `cargo run --example multiboard -- [--light] FILE.kicad_mbsch`.
//! A file it is asked to open is printed.
use gpui::{App, Application, Bounds, Focusable, WindowBounds, WindowOptions, prelude::*, px, size};
use kicad_blood_gpui::{editors::multiboard_view::{MultiBoardEvent, MultiBoardView}, theme::{Theme, ThemePreset}, ui::icons::Assets};

fn main() {
    let path = std::env::args().skip(1).find(|a| !a.starts_with("--")).expect("a .kicad_mbsch file");
    Application::new().with_assets(Assets).run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1500.), px(950.)), cx);
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        cx.open_window(options, |window, cx| {
            let view = MultiBoardView::open(path.as_ref(), cx).unwrap();
            view.focus_handle(cx).focus(window);
            // Nothing else is open here.
            view.update(cx, |v, cx| {
                v.set_unsaved(std::rc::Rc::new(|_| vec![]));
                if std::env::args().any(|a| a == "--light") {
                    v.set_theme(Theme::from_preset(ThemePreset::BackplaneLight), cx);
                }
            });
            cx.subscribe(&view, |view, event, cx| match event {
                MultiBoardEvent::Open { path, beside } => println!("open {} beside={beside}", path.display()),
                MultiBoardEvent::Changed => println!("title {}", view.read(cx).title()),
            }).detach();
            view
        }).unwrap();
    });
}
