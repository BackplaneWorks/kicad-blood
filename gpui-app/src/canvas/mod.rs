//! GPUI drawing surface. Input belongs to the embedding pane so that menus,
//! keyboard focus and tools can share one editor state.
mod paint;
/// Newstroke advance in multiples of the requested text height.
pub use paint::text_width;
mod view;
use gpui::{ContentMask, IntoElement, Styled, canvas};
pub use view::{Rect, Viewport, XY};

pub fn render(view: &Viewport, scene: &Scene) -> impl IntoElement + use<> {
    let measured = view.clone();
    let view = view.clone();
    let scene = scene.clone();
    canvas(
        move |bounds, _, _| {
            let frame = [
                bounds.origin.x,
                bounds.origin.y,
                bounds.size.width,
                bounds.size.height,
            ]
            .map(|p| f32::from(p) as f64);
            measured.measure(frame);
            frame
        },
        move |bounds, frame, w, _| {
            w.with_content_mask(Some(ContentMask { bounds }), |w| {
                w.paint_quad(gpui::fill(bounds, gpui::rgb(0x10161e)));
                paint::draw(w, &view, &scene, frame);
            });
        },
    )
    .size_full()
}

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

/// World units are mm. Angles are in degrees, positive counter-clockwise
/// (KiCad rotation). A zero stroke on a closed contour requests solid fill.
#[derive(Clone, Debug)]
pub enum Shape {
    Line(XY, XY, f64),
    Circle(XY, f64, f64),
    Polygon(Vec<XY>, f64),
    Text(XY, String, f64, f64),
    Rect(XY, XY, f64, f64),
    Arc(XY, f64, f64, f64, f64),
}

#[derive(Clone, Debug)]
pub struct Item {
    pub id: u64,
    pub layer: i32,
    /// RRGGBBAA
    pub color: u32,
    pub shape: Shape,
}

fn union([x, y, r, b]: Rect, [a, c, d, e]: Rect) -> Rect {
    [x.min(a), y.min(c), r.max(d), b.max(e)]
}
fn pad([x, y, r, b]: Rect, h: f64) -> Rect {
    [x - h, y - h, r + h, b + h]
}
fn at([x, y]: XY) -> Rect {
    [x, y, x, y]
}
impl Item {
    pub fn bounds(&self) -> Rect {
        match &self.shape {
            Shape::Line(a, b, w) => pad(union(at(*a), at(*b)), w * 0.5),
            Shape::Circle(p, r, w) | Shape::Arc(p, r, _, _, w) => pad(at(*p), r + w * 0.5),
            Shape::Polygon(v, w) => pad(
                v.iter().copied().map(at).reduce(union).unwrap_or_default(),
                w * 0.5,
            ),
            Shape::Text(p, s, h, _) => pad(at(*p), h * (paint::text_width(s) * 0.5 + 1.)),
            Shape::Rect([x, y], [w, h], angle, _) => {
                let (s, c) = angle.to_radians().sin_cos();
                let u = 0.5 * (w * c.abs() + h * s.abs());
                let v = 0.5 * (h * c.abs() + w * s.abs());
                [x - u, y - v, x + u, y + v]
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Scene {
    items: Arc<[Item]>,
    boxes: Arc<[Rect]>,
    bounds: Option<Rect>,
    pub hidden: HashSet<i32>,
    pub selected: HashSet<u64>,
    pub overlay: Vec<Item>,
    pub colors: HashMap<i32, u32>,
}
impl Scene {
    pub fn new(items: Vec<Item>) -> Self {
        let boxes: Arc<[Rect]> = items.iter().map(Item::bounds).collect();
        let bounds = boxes.iter().copied().reduce(union);
        Self {
            items: items.into(),
            boxes,
            bounds,
            ..Self::default()
        }
    }
    pub fn items(&self) -> &[Item] {
        &self.items
    }
    pub fn bounds(&self) -> Rect {
        self.bounds.unwrap_or([-50., -50., 50., 50.])
    }
    pub fn selection_bounds(&self) -> Option<Rect> {
        self.items
            .iter()
            .zip(self.boxes.iter())
            .filter(|(i, _)| self.selected.contains(&i.id))
            .map(|(_, b)| *b)
            .reduce(union)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selection_includes_every_piece_of_a_pad() {
        let item = |shape| Item {
            id: 1,
            layer: 0,
            color: 0xffffffff,
            shape,
        };
        let mut scene = Scene::new(vec![
            item(Shape::Rect([2., 3.], [4., 2.], 90., 0.2)),
            item(Shape::Circle([2., 3.], 0.5, 0.)),
        ]);
        assert!(scene.selection_bounds().is_none());
        scene.selected.insert(1);
        let b = scene.selection_bounds().unwrap();
        for (x, want) in b.into_iter().zip([1., 1., 3., 5.]) {
            assert!((x - want).abs() < 1e-8);
        }
    }
}
