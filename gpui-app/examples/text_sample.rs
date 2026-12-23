//! Render the real board canvas under scripts/shots.sh with KICAD_BLOOD set
//! to target/debug/examples/text_sample. No design file or IPC server required.
use gpui::{AppContext, Application, Context, IntoElement, Render, Window, WindowOptions};
use kicad_blood_gpui::canvas::{self, Item, Scene, Shape, Viewport};

struct Sample(Viewport, Scene);
impl Render for Sample {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        canvas::render(&self.0, &self.1)
    }
}
fn main() {
    Application::new().run(|cx| {
        let scene = Scene::new(
            [
                "embedded—reindustrialize",
                "POWER·PROFILER·REV A",
                "±5 µA   10 kΩ   25 °C",
                "~{EN}   V_{ISO}   mm^{2}",
                "电源  測試  漢字  かな",
            ]
            .into_iter()
            .enumerate()
            .map(|(i, s)| Item {
                id: i as u64,
                layer: 0,
                color: if i % 2 == 0 { 0xdef6ffff } else { 0x60ddcfff },
                shape: Shape::Text([0., i as f64 * 3.], s.into(), 1., 0.),
            })
            .collect(),
        );
        let mut view = Viewport::default();
        view.fit([-13., -2., 13., 14.]);
        cx.open_window(WindowOptions::default(), |_, cx| {
            cx.new(|_| Sample(view, scene))
        })
        .unwrap();
        cx.activate(true);
    });
}
