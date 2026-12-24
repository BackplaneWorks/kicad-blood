//! Points of what is drawn that a click can take instead of the grid: ends, middles, corners and
//! centres.
use super::{Item, Scene, Shape, XY, class};

fn at_angle([x, y]: XY, r: f64, degrees: f64) -> XY {
    let (s, c) = degrees.to_radians().sin_cos();
    [x + r * c, y - r * s]
}
fn middle(a: XY, b: XY) -> XY {
    [(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.]
}

/// Centres are worked out from rounded outlines, which leaves them a nanometre or two off.
fn tidy(v: f64) -> f64 {
    let round = (v * 1e4).round() / 1e4;
    if (v - round).abs() < 3e-6 { round } else { v }
}

/// The points of one shape. `class` tells pads and vias, which only have a centre.
fn points(item: &Item, class: u16) -> Vec<XY> {
    if class & (class::PADS | class::VIAS) != 0 {
        let [x, y, r, b] = item.bounds();
        return vec![[(x + r) / 2., (y + b) / 2.]];
    }
    match &item.shape {
        Shape::Line(a, b, _) if class & class::TRACKS != 0 => vec![*a, *b],
        Shape::Line(a, b, _) => vec![*a, *b, middle(*a, *b)],
        Shape::Circle(c, r, _) => [0., 90., 180., 270.].map(|d| at_angle(*c, *r, d)).into_iter().chain([*c]).collect(),
        Shape::Arc(c, r, start, sweep, _) => vec![*c, at_angle(*c, *r, *start), at_angle(*c, *r, start + sweep), at_angle(*c, *r, start + sweep / 2.)],
        Shape::Rect(c, [w, h], angle, _) => {
            let (s, k) = angle.to_radians().sin_cos();
            let turned = |u: f64, v: f64| [c[0] + k * u * w / 2. + s * v * h / 2., c[1] - s * u * w / 2. + k * v * h / 2.];
            [(0., 0.), (-1., -1.), (1., -1.), (1., 1.), (-1., 1.)].map(|(u, v)| turned(u, v)).to_vec()
        }
        Shape::Polygon(v, _) => v.to_vec(),
        Shape::Text(..) | Shape::Strokes(..) => vec![],
    }
}

impl Scene {
    /// The nearest such point within `reach` of `at`, of what is shown.
    pub fn anchor(&self, at: XY, reach: f64) -> Option<XY> {
        let mut best = (reach, None);
        for (i, (item, [x, y, r, b])) in self.items.iter().zip(self.boxes.iter()).enumerate() {
            if at[0] < x - reach || at[0] > r + reach || at[1] < y - reach || at[1] > b + reach {
                continue;
            }
            let class = self.classes.get(i).copied().unwrap_or(0);
            // A fill's edge follows other things, and nobody measures from it. An outline is a line.
            let fill = class & class::ZONES != 0 && matches!(item.shape, Shape::Polygon(_, w) if w == 0.);
            if fill || !self.shows(i) {
                continue;
            }
            for p in points(item, class) {
                let far = (p[0] - at[0]).hypot(p[1] - at[1]);
                if far < best.0 {
                    best = (far, Some(p));
                }
            }
        }
        best.1.map(|p| p.map(tidy))
    }
}

#[cfg(test)]
mod tests {
    use super::{Item, Scene, Shape, XY};

    #[test]
    fn a_click_takes_the_nearest_point() {
        let item = |layer, shape| Item { id: 1, layer, color: 0, shape };
        let mut scene = Scene::new(vec![
            item(0, Shape::Line([0., 0.], [10., 0.], 0.2)),
            item(1, Shape::Arc([20., 0.], 5., 0., 90., 0.1)),
            item(1, Shape::Rect([40., 0.], [4., 2.], 90., 0.)),
        ]);
        let near = |s: &Scene, at: XY| s.anchor(at, 0.5).map(|p| p.map(|v| (v * 1e6).round() / 1e6 + 0.));
        assert_eq!(near(&scene, [9.8, 0.1]), Some([10., 0.]));
        assert_eq!(near(&scene, [5.1, 0.2]), Some([5., 0.]));
        assert_eq!(near(&scene, [3., 0.]), None);
        // An arc turns towards the top of the screen.
        assert_eq!(near(&scene, [20.1, -5.1]), Some([20., -5.]));
        // Lying on its side it is two wide and four high.
        assert_eq!(near(&scene, [41.1, 2.1]), Some([41., 2.]));
        assert_eq!([126.999999, 68.99, 1.23456].map(super::tidy), [127., 68.99, 1.23456]);
        scene.hidden.insert(0);
        assert_eq!(near(&scene, [9.8, 0.1]), None);
    }
}
