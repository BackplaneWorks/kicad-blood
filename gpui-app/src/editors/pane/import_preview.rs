//! A fitted view of the converted graphics, before the user begins placement.
use super::*;
use std::{cell::OnceCell, rc::Rc, time::Duration};

struct Image {
    scene: canvas::Scene,
    view: canvas::Viewport,
}

// Dropping the form or settling another edit invalidates the weak ticket.
// The worker never receives the open document or any GPUI state.
#[derive(Default)]
pub(super) struct Cache(OnceCell<Rc<OnceCell<Result<Image, String>>>>);

struct Request {
    drawing: Arc<Drawing>,
    layers: Option<Sexpr>,
    targets: HashMap<String, String>,
    origin: [f64; 2],
    scale: f64,
    width: f64,
    gap: f64,
}
impl Request {
    fn new(form: &Form) -> Option<Self> {
        form.brought.outcome.as_ref()?.as_ref().ok()?;
        let drawing = form.brought.drawing.as_ref()?.as_ref().ok()?.clone();
        let targets = drawing
            .layers()
            .into_iter()
            .filter_map(|layer| Some((layer.clone(), form.goes_to(&layer)?)))
            .collect();
        let ([x, y, r, b], scale) = form.import_size().ok()?;
        let layers = if form.brought.board {
            Some(form.brought.layer_table.clone()?)
        } else {
            None
        };
        Some(Self {
            drawing,
            layers,
            targets,
            origin: [(x + r) / 2., (y + b) / 2.],
            scale,
            width: form.size(WIDTH).ok()?,
            gap: form.size(GAP).ok()?,
        })
    }
    fn build(self) -> Result<Vec<canvas::Item>, String> {
        let board = self.layers.is_some();
        let made = self.drawing.items(&Manner {
            board,
            origin: self.origin,
            scale: self.scale,
            width: self.width,
            gap: self.gap,
            layer: &|name| self.targets.get(name).cloned(),
            group: None,
        })?;
        let text = clipboard(made.items, self.layers.map(|layers| ("20260306", layers)));
        let clip = crate::engine::glimpse(&text, board)?;
        if clip.shapes.is_empty() {
            return Err("No visible graphics".into());
        }
        Ok(clip.shapes)
    }
}

impl Form {
    pub(in super::super) fn import_preview(
        &self,
        t: &Theme,
        cx: &mut Context<KicadBloodPane>,
    ) -> Option<Div> {
        let cache = &self.brought.preview.0;
        if cache.get().is_none() {
            let request = Request::new(self)?;
            let ticket = Rc::downgrade(cache.get_or_init(Default::default));
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                if ticket.strong_count() == 0 {
                    return;
                }
                let result = cx
                    .background_executor()
                    .spawn(async move { request.build() })
                    .await;
                let Some(slot) = ticket.upgrade() else { return };
                let _ = this.update(cx, |_, cx| {
                    let _ = slot.set(result.map(|items| {
                        let scene = canvas::Scene::new(items);
                        let mut view = canvas::Viewport::default();
                        view.grid_mm = 0.;
                        view.fit(scene.bounds());
                        Image { scene, view }
                    }));
                    cx.notify();
                });
            })
            .detach();
        }
        let frame = div()
            .w_full()
            .h(px(158.))
            .max_h(relative(0.3))
            .flex_shrink_0()
            .overflow_hidden()
            .border_b_1()
            .border_color(t.rule())
            .flex()
            .items_center()
            .justify_center()
            .text_color(t.dim());
        Some(match cache.get()?.get() {
            None => frame.child("Preparing preview…"),
            Some(Err(e)) => frame.child(div().px_3().child(format!("Preview unavailable · {e}"))),
            Some(Ok(image)) => frame.child(canvas::render_themed(&image.view, &image.scene, t)),
        })
    }
}
