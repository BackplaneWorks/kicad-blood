//! How a run of tracks changes when one of its segments or corners is dragged: KiCad's
//! `LINE::dragSegment45` and `LINE::dragCorner45`, so that everything stays at 45 or 90 degrees.
use crate::editors::tools::elbow45;
use crate::engine::XY;

/// On the nanometre.
pub(super) fn nm(p: XY) -> XY {
    p.map(|v| (v * 1e6).round() / 1e6)
}
fn same(a: XY, b: XY) -> bool {
    away(a, b) < 2e-6
}
fn away(a: XY, b: XY) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// One of the eight ways a track runs: 0 is up, then clockwise. `None` for no length.
type Dir = Option<u8>;
fn dir(a: XY, b: XY) -> Dir {
    (!same(a, b)).then(|| ((b[0] - a[0]).atan2(a[1] - b[1]).to_degrees() / 45.).round().rem_euclid(8.) as u8)
}
fn turned(d: u8, by: i8) -> u8 {
    (d as i8 + by).rem_euclid(8) as u8
}
fn step(d: u8) -> XY {
    [[0., -1.], [1., -1.], [1., 0.], [1., 1.], [0., 1.], [-1., 1.], [-1., 0.], [-1., -1.]][usize::from(d)]
}
/// Eighths of a turn between two ways, 0 to 4.
fn between(a: u8, b: u8) -> u8 {
    let d = a.abs_diff(b);
    d.min(8 - d)
}
fn obtuse(a: Dir, b: Dir) -> bool {
    matches!((a, b), (Some(a), Some(b)) if between(a, b) == 1)
}

type Seg = [XY; 2];
/// Where two runs meet, taken as endless lines or as they are.
fn meet(a: Seg, b: Seg, endless: bool) -> Option<XY> {
    let (u, v) = ([a[1][0] - a[0][0], a[1][1] - a[0][1]], [b[1][0] - b[0][0], b[1][1] - b[0][1]]);
    let (lu, lv) = (u[0].hypot(u[1]), v[0].hypot(v[1]));
    let det = u[0] * v[1] - u[1] * v[0];
    if lu < 1e-6 || lv < 1e-6 || det.abs() < 1e-7 * lu * lv {
        return None;
    }
    let w = [b[0][0] - a[0][0], b[0][1] - a[0][1]];
    let (s, t) = ((w[0] * v[1] - w[1] * v[0]) / det, (w[0] * u[1] - w[1] * u[0]) / det);
    let on = |t: f64, long: f64| (-1e-6 / long..=1. + 1e-6 / long).contains(&t);
    (endless || on(s, lu) && on(t, lv)).then(|| nm([a[0][0] + s * u[0], a[0][1] + s * u[1]]))
}
fn off(p: XY, s: Seg) -> f64 {
    let (u, w) = ([s[1][0] - s[0][0], s[1][1] - s[0][1]], [p[0] - s[0][0], p[1] - s[0][1]]);
    let long = u[0].hypot(u[1]);
    if long < 1e-6 { away(p, s[0]) } else { ((u[0] * w[1] - u[1] * w[0]) / long).abs() }
}

/// How far `p` is from a run between its two ends.
pub(super) fn off_run(p: XY, [a, b]: Seg) -> f64 {
    let u = [b[0] - a[0], b[1] - a[1]];
    let long = u[0] * u[0] + u[1] * u[1];
    let t = if long > 0. { (((p[0] - a[0]) * u[0] + (p[1] - a[1]) * u[1]) / long).clamp(0., 1.) } else { 0. };
    away(p, [a[0] + t * u[0], a[1] + t * u[1]])
}

/// Without points that are no corners.
pub(super) fn plain(points: impl IntoIterator<Item = XY>) -> Vec<XY> {
    let mut out: Vec<XY> = vec![];
    for p in points.into_iter().map(nm) {
        while let [.., a, b] = out[..] {
            let ahead = (b[0] - a[0]) * (p[0] - b[0]) + (b[1] - a[1]) * (p[1] - b[1]) > 0.;
            if same(b, p) || !(ahead && off(b, [a, p]) < 1.1e-6) {
                break;
            }
            out.pop();
        }
        if !out.last().is_some_and(|q| same(*q, p)) {
            out.push(p);
        }
    }
    out
}

/// Beside a neighbour that runs the same way, the segment comes to lie in one line with it.
fn beside(line: &[XY], at: usize, to: XY, reach: f64) -> XY {
    let way = |i: usize| dir(line[i], line[i + 1]);
    let mut best = (reach, to);
    for i in [at.checked_sub(2), Some(at + 2)].into_iter().flatten().filter(|i| i + 1 < line.len()) {
        let far = off(to, [line[i], line[i + 1]]);
        if way(i) == way(at) && reach > 0. && (far < best.0 || far == reach) {
            best = (far, line[i]);
        }
    }
    best.1
}

/// Where the slope begins that leads to end `end` of segment `at` when that is dragged:
/// at the end itself when that stays, else at the far end of the slope there is.
pub(super) fn slope_from(line: &[XY], at: usize, end: usize) -> Option<XY> {
    let own = dir(line[at], line[at + 1])?;
    let near = if end == 0 { at.checked_sub(1) } else { Some(at + 1).filter(|i| i + 1 < line.len()) };
    let Some(i) = near else { return Some(line[at + end]) };
    match between(dir(line[i], line[i + 1])?, own) {
        0 => Some(line[at + end]),
        1 | 4 => Some(line[i + end]),
        _ => None,
    }
}
/// `line` with segment `at` dragged so that it runs through `to`.
pub(super) fn segment(line: &[XY], at: usize, to: XY, reach: f64) -> Vec<XY> {
    segment_later(line, at, to, reach, [0.; 2])
}
/// The same, with the slopes at its ends set off so much later: it goes straight on up to there.
pub(super) fn segment_later(line: &[XY], at: usize, to: XY, reach: f64, by: [f64; 2]) -> Vec<XY> {
    let last = line.len() - 2;
    let Some(way) = dir(line[at], line[at + 1]) else { return line.to_vec() };
    let to = beside(line, at, to, reach);
    let [a, b] = [line[at], line[at + 1]];
    // The runs before and after it. One that goes the same way stays, and a new one comes between.
    let mut before = if at == 0 { [a, a] } else { [line[at - 1], a] };
    let mut after = if at == last { [b, b] } else { [b, line[at + 2]] };
    let mut into = dir(before[0], before[1]).unwrap_or(turned(way, -1));
    let mut out_of = dir(after[0], after[1]).unwrap_or(turned(way, 1));
    if into == way {
        (into, before) = (turned(way, -1), [a, a]);
    }
    if out_of == way {
        (out_of, after) = (turned(way, 1), [b, b]);
    }
    // Held at a point of its own, a slope sets off from there.
    let long = away(a, b);
    let mut set_off = |end: usize, ends: &mut Seg, d: &mut u8| {
        let from = slope_from(line, at, end).filter(|_| by[end] > 0.)?;
        let on = (1. - 2. * end as f64) * by[end] / long;
        *ends = [nm([from[0] + (b[0] - a[0]) * on, from[1] + (b[1] - a[1]) * on]); 2];
        *d = turned(way, 1);
        Some(from)
    };
    let held = [set_off(0, &mut before, &mut into), set_off(1, &mut after, &mut out_of)];
    let along = |p: XY, d: u8| [p, [p[0] + step(d)[0], p[1] + step(d)[1]]];
    let sides = |p: XY| [along(p, turned(way, -1)), along(p, turned(way, 1))];
    let bends = |d: u8| matches!(between(d, way), 1 | 4);
    let first = match at {
        0 if held[0].is_none() => { let [l, r] = sides(a); [r, l] }
        _ if bends(into) => sides(before[0]),
        _ => [along(a, into); 2],
    };
    let second = if at == last && held[1].is_none() {
        let [l, r] = sides(b);
        [r, l]
    } else if bends(out_of) {
        sides(after[1])
    } else {
        [along(b, out_of); 2]
    };
    let now = along(to, way);
    let mut best: Option<(f64, Vec<XY>)> = None;
    for f in first {
        for s in second {
            let (Some(p), Some(q)) = (meet(now, f, true), meet(now, s, true)) else { continue };
            let (one, three) = ([before[0], p], [q, after[1]]);
            let knee = meet(one, after, false).or_else(|| meet(three, before, false)).or_else(|| meet(one, three, false));
            let path = match knee {
                Some(k) => vec![before[0], k, after[1]],
                None => vec![before[0], p, q, after[1]],
            };
            let long = path.windows(2).map(|w| away(w[0], w[1])).sum::<f64>();
            if best.as_ref().is_none_or(|b| long < b.0 - 1e-6) {
                best = Some((long, path));
            }
        }
    }
    let Some((_, middle)) = best else { return line.to_vec() };
    plain(line[..at].iter().copied().chain(held[0]).chain(middle).chain(held[1]).chain(line[at + 2..].iter().copied()))
}

/// From the start of `line` to `to`, keeping as much of it as goes on without a sharp bend.
fn led(line: &[XY], to: XY) -> Vec<XY> {
    let trace = |from: XY, diagonal: bool| std::iter::once(from).chain(elbow45(from, to, !diagonal)).collect::<Vec<_>>();
    let slanted = |d: Dir| d.is_some_and(|d| d % 2 == 1);
    match line {
        [] => return vec![to],
        [only] => return trace(*only, false),
        [a, b] => return trace(*a, slanted(dir(*b, *a))),
        _ => {}
    }
    for i in (0..line.len() - 1).rev() {
        let way = dir(line[i], line[i + 1]);
        let path = trace(line[i], slanted(way));
        if path.len() < 2 {
            continue;
        }
        let sets_off = dir(path[0], path[1]);
        if sets_off == way || i > 0 && obtuse(sets_off, dir(line[i - 1], line[i])) {
            return line[..i].iter().copied().chain(path).collect();
        }
    }
    let n = line.len();
    trace(line[0], slanted(dir(line[n - 2], line[n - 1])))
}

/// The same, but coming in like `last`, where that can be done.
fn led_like(line: &[XY], to: XY, last: Dir) -> Vec<XY> {
    let comes_in = |path: &[XY]| path.len() > 1 && dir(path[path.len() - 2], path[path.len() - 1]) == last;
    let plainly = led(line, to);
    if comes_in(&plainly) {
        return plainly;
    }
    for i in (0..line.len().saturating_sub(1)).rev() {
        let way = dir(line[i], line[i + 1]);
        for straight_first in [true, false] {
            let path: Vec<XY> = std::iter::once(line[i]).chain(elbow45(line[i], to, straight_first)).collect();
            let sets_off = path.get(1).and_then(|p| dir(path[0], *p));
            if comes_in(&path) && (sets_off == way || i > 0 && obtuse(sets_off, dir(line[i - 1], line[i]))) {
                return line[..i].iter().copied().chain(path).collect();
            }
        }
    }
    plainly
}
/// Lines dragged together by their last points: the first one to `to`, the others beside it as far
/// aside as they were, up to a line across it. As in KiCad, a last bit of the first one shorter than
/// `short` does not tell the direction.
pub(super) fn ends(lines: &[&[XY]], to: XY, reach: f64, short: f64) -> Vec<Vec<XY>> {
    let tail = |l: &[XY]| [l[l.len() - 2], l[l.len() - 1]];
    let unit = |[a, b]: Seg| { let l = away(a, b).max(1e-9); [(b[0] - a[0]) / l, (b[1] - a[1]) / l] };
    let first = corner(lines[0], lines[0].len() - 1, to, reach);
    let was = tail(lines[0]);
    if first.len() < 2 {
        return lines.iter().map(|l| l.to_vec()).collect();
    }
    let mut now = tail(&first);
    if dir(now[0], now[1]) != dir(was[0], was[1]) && away(now[0], now[1]) < short {
        now = was;
    }
    let (u, v, end) = (unit(was), unit(now), first[first.len() - 1]);
    let beside = |line: &&[XY]| {
        let p = line[line.len() - 1];
        let far = (p[1] - was[1][1]) * u[0] - (p[0] - was[1][0]) * u[1];
        let path = led_like(line, nm([end[0] - far * v[1], end[1] + far * v[0]]), dir(now[0], now[1]));
        let own = tail(line);
        let w = unit(own);
        let (along, long) = (w[0] * v[0] + w[1] * v[1], away(own[0], own[1]));
        let on = ((end[0] - p[0]) * v[0] + (end[1] - p[1]) * v[1]) / along;
        // No room to turn yet: it ends on its own line, level with the first one.
        if short == 0. && along > 0.1 && on > -long && dir(path[path.len() - 2], path[path.len() - 1]) != dir(now[0], now[1]) {
            return plain(line[..line.len() - 1].iter().copied().chain([nm([p[0] + on * w[0], p[1] + on * w[1]])]));
        }
        plain(path)
    };
    let others: Vec<_> = lines[1..].iter().map(beside).collect();
    std::iter::once(first).chain(others).collect()
}
/// Whether lines that end like `a` and `b` can be dragged together by their ends.
pub(super) fn end_alike(a: Seg, b: Seg) -> bool {
    dir(a[0], a[1]).zip(dir(b[0], b[1])).is_some_and(|(a, b)| between(a, b) < 3)
}

/// Whether a line runs over itself, other than from one run to the next.
pub(super) fn crosses_itself(line: &[XY]) -> bool {
    let runs: Vec<Seg> = line.windows(2).map(|w| [w[0], w[1]]).collect();
    (2..runs.len()).any(|i| (0..i - 1).any(|j| meet(runs[i], runs[j], false).is_some()))
}

/// `line` with corner `at` at `to`, at whatever angle.
pub(super) fn free(line: &[XY], at: usize, to: XY) -> Vec<XY> {
    let mut line = line.to_vec();
    line[at] = to;
    plain(line)
}

/// `line` with corner `at`, which may be an end, dragged to `to`.
pub(super) fn corner(line: &[XY], at: usize, to: XY, reach: f64) -> Vec<XY> {
    // Near where two runs would meet at 45 degrees, right there.
    let around: Vec<Seg> = (at.saturating_sub(2)..(at + 3).min(line.len() - 1)).map(|i| [line[i], line[i + 1]]).collect();
    let mut best = (reach, to);
    for (i, a) in around.iter().enumerate() {
        for b in around[..i].iter().filter(|b| obtuse(dir(a[0], a[1]), dir(b[0], b[1]))) {
            if let Some(p) = meet(*a, *b, true).filter(|p| away(*p, to) < best.0) {
                best = (away(p, to), p);
            }
        }
    }
    let to = best.1;
    let back = |line: &[XY]| led(&line.iter().rev().copied().collect::<Vec<_>>(), to).into_iter().rev().collect::<Vec<_>>();
    if at == 0 {
        plain(back(line))
    } else if at == line.len() - 1 {
        plain(led(line, to))
    } else {
        plain(led(&line[..=at], to).into_iter().chain(back(&line[at..])))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_segment_slides_between_its_neighbours() {
        // Up, across, down with 45 degree corners.
        let line = [[0., 0.], [0., -4.], [2., -6.], [8., -6.], [10., -4.], [10., 0.]];
        assert_eq!(segment(&line, 2, [5., -5.], 0.), [[0., 0.], [0., -4.], [1., -5.], [9., -5.], [10., -4.], [10., 0.]]);
        assert_eq!(segment(&line, 2, [5., -7.], 0.), [[0., 0.], [0., -4.], [3., -7.], [7., -7.], [10., -4.], [10., 0.]]);
        // Too far for a flat piece: the two slopes meet.
        assert_eq!(segment(&line, 2, [5., -20.], 0.), [[0., 0.], [0., -4.], [5., -9.], [10., -4.], [10., 0.]]);
    }
    #[test]
    fn an_end_that_is_held_gets_a_slope() {
        assert_eq!(segment(&[[0., 0.], [10., 0.]], 0, [5., 2.], 0.), [[0., 0.], [2., 2.], [8., 2.], [10., 0.]]);
        // At a right angle the neighbour only grows longer.
        assert_eq!(segment(&[[0., 0.], [10., 0.], [10., 9.]], 0, [5., 2.], 0.), [[0., 0.], [2., 2.], [10., 2.], [10., 9.]]);
    }
    #[test]
    fn a_corner_goes_where_it_is_dragged() {
        let line = [[0., 0.], [10., 0.], [10., 10.]];
        let out = corner(&line, 1, [12., -1.], 0.);
        assert!(out.contains(&[12., -1.]) && out.first() == Some(&[0., 0.]) && out.last() == Some(&[10., 10.]), "{out:?}");
        let ways = out.windows(2).all(|w| { let d = [w[1][0] - w[0][0], w[1][1] - w[0][1]]; d[0].abs() < 1e-9 || d[1].abs() < 1e-9 || (d[0].abs() - d[1].abs()).abs() < 1e-9 });
        assert!(ways, "{out:?}");
        // The loose end of a track.
        assert_eq!(corner(&[[0., 0.], [10., 0.]], 1, [12., 1.], 0.), [[0., 0.], [11., 0.], [12., 1.]]);
        assert_eq!(corner(&[[0., 0.], [10., 0.]], 0, [-2., 1.], 0.), [[-2., 1.], [-1., 0.], [10., 0.]]);
        assert_eq!(corner(&[[0., 0.], [10., 0.]], 1, [0., 0.], 0.).len(), 1);
    }
    #[test]
    fn beside_a_neighbour_it_snaps_into_line() {
        let line = [[0., 0.], [5., 0.], [6., -1.], [10., -1.], [11., 0.], [15., 0.]];
        assert_eq!(segment(&line, 2, [8., -0.1], 0.125), [[0., 0.], [15., 0.]]);
        assert_eq!(segment(&line, 2, [8., -0.1], 0.05).len(), 6);
    }
}
