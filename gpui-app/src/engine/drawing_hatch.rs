//! DXF hatch paths in the entity's object coordinate system.
//! Reject a broken boundary as a whole: omitting one loop could fill a hole.
use super::*;

#[path = "drawing_pattern.rs"]
mod pattern;

pub(super) fn read(data: &[Pair], map: &Map, limit: usize) -> Result<Vec<Shape>, &'static str> {
    if whole(data, 450) != 0 {
        return Err("gradient hatches");
    }
    let boundaries = rings(data, map).ok_or("invalid or unsupported hatch boundaries")?;
    if whole(data, 70) == 1 {
        return Ok(vec![Shape::Area(boundaries, true)]);
    }
    pattern::lines(data, map, &boundaries, limit).ok_or("invalid or overly dense hatch patterns")
}

// Each boundary and each edge starts with its own group marker.
fn sections<'a>(data: &'a [Pair<'a>], code: i32) -> impl Iterator<Item = &'a [Pair<'a>]> {
    let mut starts = data
        .iter()
        .enumerate()
        .filter_map(move |(i, p)| (p.0 == code).then_some(i))
        .peekable();
    std::iter::from_fn(move || {
        let start = starts.next()?;
        Some(&data[start..starts.peek().copied().unwrap_or(data.len())])
    })
}

fn rings(data: &[Pair], map: &Map) -> Option<Vec<Vec<Bit>>> {
    let style = whole(data, 75);
    let count = whole(data, 91);
    let end = data.iter().position(|p| p.0 == 75)?;
    let mut out = vec![];
    let mut seen = 0;
    for path in sections(&data[..end], 92) {
        seen += 1;
        let flags = whole(path, 92);
        // Outer style includes external contours and their first islands.
        // Ignore style includes only external contours.
        match style {
            0 => (),
            1 if flags & (1 | 16) != 0 => (),
            2 if flags & 1 != 0 => (),
            1 | 2 => continue,
            _ => return None,
        }
        let bits = if flags & 2 != 0 {
            polyline(path, map)?
        } else {
            edges(path, map)?
        };
        if bits.is_empty()
            || bits.iter().zip(bits.iter().cycle().skip(1)).any(|(a, b)| {
                let gap = far(a.ends()[1], b.ends()[0]);
                !gap.is_finite() || gap > 0.001
            })
        {
            return None;
        }
        out.push(bits);
    }
    (seen == count && !out.is_empty()).then_some(out)
}

fn point(data: &[Pair], code: i32) -> Option<XY> {
    Some([number(data, code)?, number(data, code + 10)?])
}
fn polyline(path: &[Pair], map: &Map) -> Option<Vec<Bit>> {
    let mut vertices = vec![];
    for &(code, value) in path {
        match code {
            10 => vertices.push(([value.parse::<f64>().ok()?, 0.], 0., false)),
            20 => {
                let v = vertices.last_mut()?;
                v.0[1] = value.parse().ok()?;
                v.2 = true;
            }
            42 => vertices.last_mut()?.1 = value.parse().ok()?,
            _ => (),
        }
    }
    if vertices.len() < 2
        || vertices.len() != whole(path, 93) as usize
        || vertices.iter().any(|v| !v.2)
    {
        return None;
    }
    let mut bits = vec![];
    let n = if whole(path, 73) == 1 {
        vertices.len()
    } else {
        vertices.len() - 1
    };
    for i in 0..n {
        let (a, bulge, _) = vertices[i];
        segment(a, vertices[(i + 1) % vertices.len()].0, bulge, map, |b| {
            bits.push(b)
        });
    }
    Some(bits)
}

fn edges(path: &[Pair], map: &Map) -> Option<Vec<Bit>> {
    let mut bits = vec![];
    let mut edges = 0;
    for edge in sections(path, 72) {
        edges += 1;
        let kind = whole(edge, 72);
        match kind {
            1 => bits.push(Bit::Line(
                map.at(point(edge, 10)?),
                map.at(point(edge, 11)?),
            )),
            2 | 3 => {
                let center = point(edge, 10)?;
                let size = number(edge, 40).filter(|v| *v > 0.)?;
                let (major, ratio) = if kind == 2 {
                    ([size, 0.], 1.)
                } else {
                    (point(edge, 11)?, size)
                };
                // Clockwise hatch angles are measured towards the negative minor axis.
                let sign = if whole(edge, 73) == 1 { 1. } else { -1. };
                let minor = [-major[1] * ratio * sign, major[0] * ratio * sign];
                let param = |deg: f64| {
                    let a = deg.to_radians();
                    a.sin().atan2(a.cos() * ratio)
                };
                let a = param(number(edge, 50)?);
                let b = param(number(edge, 51)?);
                let mut turn = (b - a).rem_euclid(TAU);
                if turn < 1e-10 {
                    turn = TAU;
                }
                // Split full circles, whose coincident ends cannot define a three-point arc.
                let steps = if turn > PI { 2 } else { 1 };
                let step = turn / steps as f64;
                for i in 0..steps {
                    for shape in round(center, major, minor, Some((a + i as f64 * step, step)), map)
                    {
                        let Shape::Bit(bit) = shape else { return None };
                        bits.push(bit);
                    }
                }
            }
            4 => {
                // HATCH spline edges use different tags for degree and weights.
                let tags: Vec<_> = edge
                    .iter()
                    .map(|&(code, v)| {
                        (
                            match code {
                                94 => 71,
                                42 => 41,
                                _ => code,
                            },
                            v,
                        )
                    })
                    .collect();
                for bit in spline(&tags)? {
                    bits.push(bit.map(|p| map.at(p)))
                }
            }
            _ => return None,
        }
    }
    (edges == whole(path, 93)).then_some(bits)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn read_hatch(body: &str) -> Drawing {
        let s = format!("0 SECTION 2 ENTITIES 0 HATCH 8 F.SilkS {body} 0 ENDSEC 0 EOF")
            .replace(' ', "\n");
        super::super::read(s.as_bytes(), 1.).unwrap()
    }
    const RECT: &str = "92 3 72 0 73 1 93 4 10 0 20 0 10 10 20 0 10 10 20 10 10 0 20 10 97 0";
    const HOLE: &str = "92 16 93 1 72 2 10 5 20 5 40 2 50 0 51 360 73 0 97 0";
    #[test]
    fn solid_with_round_cutout() {
        for (style, expected) in [(0, 100. - 4. * PI), (1, 100. - 4. * PI), (2, 100.)] {
            let d = read_hatch(&format!("70 1 91 2 {RECT} {HOLE} 75 {style}"));
            let Shape::Area(ref rings, true) = d.pieces[0].shape else {
                panic!()
            };
            let polygons = filled(rings, true);
            assert_eq!(polygons.len(), 1);
            let ring = &polygons[0];
            let area = ring
                .iter()
                .zip(ring.iter().cycle().skip(1))
                .map(|(a, b)| a[0] * b[1] - a[1] * b[0])
                .sum::<f64>()
                .abs()
                / 2.;
            assert!((area - expected).abs() < 0.06, "{area}");
        }
    }
    #[test]
    fn semicircle_closed_by_a_line_or_a_spline() {
        let arc = "72 2 10 0 20 0 40 5 50 0 51 180 73 0";
        let line = "72 1 10 -5 20 0 11 5 21 0";
        let spline = "72 4 94 2 73 0 74 0 95 6 96 3 40 0 40 0 40 0 40 1 40 1 40 1 10 -5 20 0 10 0 20 0 10 5 20 0 97 0";
        for end in [line, spline] {
            let d = read_hatch(&format!("70 1 91 1 92 1 93 2 {arc} {end} 97 0 75 0"));
            let [x, y, r, b] = d.area(|_| true).unwrap();
            assert!(x < -4.99 && y.abs() < 0.001 && r > 4.99 && b > 4.99);
        }
    }
    #[test]
    fn open_cutout_and_pattern_are_never_filled() {
        for body in [
            format!("70 1 91 2 {RECT} 92 16 93 1 72 1 10 0 20 0 11 1 21 1 75 0"),
            format!("70 0 91 1 {RECT} 75 0"),
        ] {
            let d = read_hatch(&body);
            assert!(d.pieces.is_empty());
            assert_eq!(d.left_out.values().sum::<usize>(), 1);
        }
    }
}
