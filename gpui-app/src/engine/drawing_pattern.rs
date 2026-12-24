//! DXF stores each family of parallel lines with its rotation and scale
//! already applied. In its own coordinates y is the line number, x is the
//! distance along that line from the start of the dash pattern.
use super::*;

pub(super) fn lines(
    data: &[Pair],
    map: &Map,
    rings: &[Vec<Bit>],
    limit: usize,
) -> Option<Vec<Shape>> {
    let mut polygons = vec![];
    for ring in rings {
        let mut points = vec![];
        for bit in ring {
            bit.flat(0.001, &mut points);
            if points.len() > MOST {
                return None;
            }
        }
        if points.len() < 3 {
            return None;
        }
        polygons.push(points);
    }
    let mut out = vec![];
    let mut count = 0;
    let mut budget = MOST * 8;
    for family in sections(data, 53) {
        count += 1;
        let angle = number(family, 53)?.to_radians();
        let frame = map.after(Map([
            angle.cos(),
            angle.sin(),
            number(family, 45)?,
            number(family, 46)?,
            number(family, 43)?,
            number(family, 44)?,
        ]));
        let Map([a, b, c, d, ox, oy]) = frame;
        let det = a * d - b * c;
        if !det.is_finite() || det == 0. {
            return None;
        }
        let project = |[x, y]: XY| {
            [
                (d * (x - ox) - c * (y - oy)) / det,
                (a * (y - oy) - b * (x - ox)) / det,
            ]
        };
        let dash: Vec<f64> = family
            .iter()
            .filter(|p| p.0 == 49)
            .map(|p| p.1.parse().ok())
            .collect::<Option<_>>()?;
        if dash.len() != whole(family, 79) as usize {
            return None;
        }
        let period: f64 = dash.iter().map(|v| v.abs()).sum();
        if !dash.is_empty() && (!period.is_finite() || period == 0.) {
            return None;
        }

        let mut cuts = BTreeMap::<i64, Vec<f64>>::new();
        for polygon in &polygons {
            let mut prev = project(*polygon.last()?);
            for &point in polygon {
                let next = project(point);
                let ([x, y], [u, v]) = if prev[1] < next[1] {
                    (prev, next)
                } else {
                    (next, prev)
                };
                prev = next;
                budget = budget.checked_sub(1)?;
                // Stop before allocating a row per crossing for an unusably dense pattern.
                if !y.is_finite() || !v.is_finite() || v - y > MOST as f64 {
                    return None;
                }
                // Half-open edges count shared vertices only once.
                for row in y.ceil() as i64..v.ceil() as i64 {
                    budget = budget.checked_sub(1)?;
                    let at = x + (row as f64 - y) / (v - y) * (u - x);
                    if !at.is_finite() {
                        return None;
                    }
                    cuts.entry(row).or_default().push(at);
                }
            }
        }
        for (row, mut xs) in cuts {
            if xs.len() % 2 != 0 {
                return None;
            }
            xs.sort_unstable_by(f64::total_cmp);
            let mut emit = |from: f64, to: f64| {
                if (to - from) * a.hypot(b) > 1e-9 {
                    if out.len() >= limit {
                        return None;
                    }
                    let at = |x| frame.at([x, row as f64]);
                    out.push(Shape::Bit(Bit::Line(at(from), at(to))));
                }
                Some(())
            };
            for pair in xs.chunks_exact(2) {
                let (left, right) = (pair[0], pair[1]);
                if dash.is_empty() {
                    emit(left, right)?;
                    continue;
                }
                // Resume the same dash phase after a cutout or an island.
                let mut start = (left / period).floor() * period;
                while start < right {
                    let mut x = start;
                    for &step in &dash {
                        budget = budget.checked_sub(1)?;
                        // KiCad strokes have round ends. A very short stroke
                        // represents the zero-length dot in a DXF pattern.
                        if step >= 0. {
                            emit(
                                x.max(left),
                                (x + step.max(0.000001 / a.hypot(b))).min(right),
                            )?
                        }
                        x += step.abs();
                    }
                    if start + period <= start {
                        return None;
                    }
                    start += period;
                }
            }
        }
    }
    (count > 0 && count == whole(data, 78)).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    const BOUNDARY: &str = "70 0 91 2 92 3 73 1 93 4 10 0 20 0 10 10 20 0 10 10 20 6 10 0 20 6 92 2 73 1 93 4 10 3 20 1 10 7 20 1 10 7 20 5 10 3 20 5 75 0 78 1 53 0 43 0 44 3 45 0";
    fn read(end: &str) -> Drawing {
        let s = format!("0 SECTION 2 ENTITIES 0 HATCH {BOUNDARY} {end} 0 ENDSEC 0 EOF")
            .replace(' ', "\n");
        super::super::super::read(s.as_bytes(), 1.).unwrap()
    }
    #[test]
    fn hole_does_not_restart_dash() {
        let d = read("46 10 79 2 49 2 49 -2");
        let mut lines = vec![];
        for p in d.pieces {
            let Shape::Bit(Bit::Line(a, b)) = p.shape else {
                panic!()
            };
            assert!(!p.filled);
            lines.push((a, b));
        }
        assert_eq!(lines, vec![([0., -3.], [2., -3.]), ([8., -3.], [10., -3.])]);
    }
    #[test]
    fn zero_spacing_is_rejected() {
        let d = read("46 0 79 0");
        assert_eq!(d.left_out.len(), 1);
        assert!(d.pieces.is_empty());
    }
}

#[test]
#[ignore = "KB_DXF_PAIRS stems with -bin.dxf files and .lines from ezdxf hatch_entity(jiggle_origin=False), y negated"]
fn compare_hatch_lines() {
    for stem in std::env::split_paths(&std::env::var_os("KB_DXF_PAIRS").unwrap()) {
        let d = Drawing::open(Path::new(&format!("{}-bin.dxf", stem.display())), 1.).unwrap();
        let mut expected: Vec<_> = std::fs::read_to_string(stem.with_extension("lines"))
            .unwrap()
            .lines()
            .map(|s| {
                let v: Vec<f64> = s.split_whitespace().map(|x| x.parse().unwrap()).collect();
                ([v[0], v[1]], [v[2], v[3]])
            })
            .collect();
        assert_eq!(d.pieces.len(), expected.len());
        let mut max_error = 0f64;
        for piece in d.pieces {
            let Shape::Bit(Bit::Line(a, b)) = piece.shape else {
                panic!()
            };
            let (idx, dist) = expected
                .iter()
                .map(|&(c, d)| far(a, c).max(far(b, d)).min(far(a, d).max(far(b, c))))
                .enumerate()
                .min_by(|x, y| x.1.total_cmp(&y.1))
                .unwrap();
            expected.swap_remove(idx);
            max_error = max_error.max(dist);
        }
        println!("{}: worst endpoint delta {max_error} mm", stem.display());
        assert!(max_error < 0.05);
    }
}
