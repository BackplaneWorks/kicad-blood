//! Shows every icon at 16, 20 and 24 px in a dark and a light theme: `cargo run --example icons`.
use gpui::{
    App, Application, Bounds, Context, Window, WindowBounds, WindowOptions, div, prelude::*, px,
    size,
};
use kicad_blood_gpui::{
    theme::{Theme, ThemePreset},
    ui::icons::{Assets, Icon, icon, icon_button},
};

struct Sheet;

impl Render for Sheet {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().id("gallery").size_full().overflow_y_scroll().child(
            div().flex().w_full().min_h(window.viewport_size().height).children(
                [
                    ("dark", ThemePreset::BackplaneDark),
                    ("light", ThemePreset::BackplaneLight),
                ]
                .map(|(id, preset)| {
                    let t = Theme::from_preset(preset);
                    div()
                        .id(id)
                        .flex()
                        .flex_wrap()
                        .content_start()
                        .w_1_2()
                        .p_2()
                        .bg(t.panel())
                        .text_color(t.dim())
                        .text_size(px(9.))
                        .children(Icon::ALL.iter().enumerate().map(|(i, &image)| {
                            div()
                                .w(px(104.))
                                .h(px(52.))
                                .flex_none()
                                .flex()
                                .flex_col()
                                .overflow_hidden()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .child(icon_button(
                                            ("icon", i),
                                            image,
                                            image.name(),
                                            "",
                                            i % 9 == 0,
                                            &t,
                                        ))
                                        .child(icon(image).size(px(20.)).text_color(t.text()))
                                        .child(icon(image).size(px(24.)).text_color(t.accent())),
                                )
                                .child(image.name())
                        }))
                }),
            ),
        )
    }
}

fn main() {
    Application::new().with_assets(Assets).run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1900.), px(1000.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        };
        cx.open_window(options, |_, cx| cx.new(|_| Sheet)).unwrap();
    });
}
