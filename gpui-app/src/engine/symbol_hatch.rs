//! Schematic hatch lines share a sheet-space origin, even on adjacent symbols.
use super::{Shape, XY, outline};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Pattern {
    Forward,
    Reverse,
    Cross,
}

impl Pattern {
    pub(super) fn read(kind: &str) -> Option<Self> {
        match kind {
            "hatch" => Some(Self::Forward),
            "reverse_hatch" => Some(Self::Reverse),
            "cross_hatch" => Some(Self::Cross),
            _ => None,
        }
    }

    pub(super) fn lines(self, shape: &Shape, color: u32) -> Vec<(Shape, u32)> {
        let Some((mut ring, width)) = outline(shape) else {
            return vec![];
        };
        // Make the sampled circle close exactly at the seam.
        if matches!(shape, Shape::Circle(..)) {
            let first = ring[0];
            *ring.last_mut().unwrap() = first;
        }
        let extent = |i: usize| {
            let values = ring.iter().map(|p| p[i]);
            values.clone().fold(f64::NEG_INFINITY, f64::max) - values.fold(f64::INFINITY, f64::min)
        };
        let pen = (width * 500_000.).floor() / 1_000_000.;
        if pen <= 0. {
            return vec![];
        }
        let spacing = (pen * 40.).max(extent(0).max(extent(1)) / 100.);
        let mut result = vec![];
        let slopes: &[f64] = match self {
            Self::Forward => &[-1.],
            Self::Reverse => &[1.],
            Self::Cross => &[1., -1.],
        };
        let mut xs = Vec::new();
        for &slope in slopes {
            let intercept = |[x, y]: XY| y - slope * x;
            let values = ring.iter().copied().map(intercept);
            let first = (values.clone().fold(f64::INFINITY, f64::min) / spacing).ceil() as i64;
            let last = (values.fold(f64::NEG_INFINITY, f64::max) / spacing).floor() as i64;
            for i in first..=last {
                let k = i as f64 * spacing;
                xs.clear();
                for pair in ring.windows(2) {
                    let (a, b) = (pair[0], pair[1]);
                    let (lo, hi) = (intercept(a), intercept(b));
                    // Half-open edges count a shared crossing vertex just once.
                    if (lo > k) != (hi > k) {
                        xs.push(a[0] + (b[0] - a[0]) * ((k - lo) / (hi - lo)));
                    }
                }
                xs.sort_unstable_by(f64::total_cmp);
                for pair in xs.chunks_exact(2) {
                    if pair[1] - pair[0] > 1e-6 {
                        let point = |x| [x, slope * x + k];
                        result.push((Shape::Line(point(pair[0]), point(pair[1]), pen), color));
                    }
                }
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::{Pattern, Shape};

    #[test]
    fn a_symbol_body_keeps_the_hatch_even_without_a_fill_colour() {
        use crate::editors::sexpr::parse;
        let lib =
            parse(r#"(symbol "A" (symbol "A_1_1" (circle (fill (type reverse_hatch)))))"#).unwrap();
        let looks = super::super::body(&lib, 1, 1).unwrap();
        assert_eq!(looks[0][0].hatch, Some(Pattern::Reverse));
        assert!(super::super::body(&lib, 2, 1).is_none());
    }

    #[test]
    fn hatches_share_origin_and_clip_to_a_concave_outline() {
        let s = Shape::Polygon(
            [
                [0., 0.],
                [8., 0.],
                [8., 8.],
                [5., 8.],
                [5., 1.],
                [3., 1.],
                [3., 8.],
                [0., 8.],
            ]
            .into(),
            0.1,
        );
        let lines = Pattern::Cross.lines(&s, 42);
        for (shape, color) in &lines {
            let Shape::Line([x, y], [u, v], w) = *shape else {
                panic!()
            };
            assert_eq!((*color, w), (42, 0.05));
            let slope = (v - y) / (u - x);
            assert!((slope.abs() - 1.).abs() < 1e-8);
            assert!(((y - slope * x) / 2.).fract().abs() < 1e-8);
            if u > 3. && x < 5. {
                // Where this segment enters and leaves the notch, both
                // endpoints must be below the notch's first open row.
                for at in [x.max(3.), u.min(5.)] {
                    assert!(y + (at - x) * slope <= 1. + 1e-8);
                }
            }
        }
        assert_eq!(
            lines.len(),
            Pattern::Forward.lines(&s, 42).len() + Pattern::Reverse.lines(&s, 42).len()
        );
        assert!(!lines.is_empty());
    }
}
