//! The symbol or footprint editor alone: `cargo run --example library -- FILE [KEY ...]`.
//! Keys (`ctrl-t`, `a`) are pressed one after another once it is open.
use gpui::{App, Application, Bounds, Focusable, Keystroke, WindowBounds, WindowOptions, prelude::*, px, size};
use kicad_blood_gpui::{editors::library::{LibDoc, LibraryEditor}, ui::icons::Assets};

fn main() {
    let mut args = std::env::args().skip(1).filter(|a| a != "--timings");
    let path = args.next().expect("a .kicad_sym or .kicad_mod file");
    let keys: Vec<Keystroke> = std::env::var("KEYS").unwrap_or_default().split_whitespace()
        .map(str::to_string).chain(args).map(|k| Keystroke::parse(&k).expect("a key")).collect();
    let doc = LibDoc::open(path.as_ref()).unwrap();
    Application::new().with_assets(Assets).run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1500.), px(950.)), cx);
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        cx.open_window(options, |window, cx| {
            let editor = cx.new(|cx| LibraryEditor::new(doc, cx));
            editor.focus_handle(cx).focus(window);
            window.spawn(cx, async move |cx| {
                cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
                for key in keys {
                    let _ = cx.update(|window, cx| window.dispatch_keystroke(key, cx));
                }
            }).detach();
            editor
        }).unwrap();
    });
}
