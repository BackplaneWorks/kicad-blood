//! Dragging a curved track: it stays tangent to what it joins, and gets the radius at which it runs
//! through the cursor, as KiCad's `LINE::DragArc` does it.
use super::*;

const CLOSE: f64 = 5e-4;

fn sub(a: XY, b: XY) -> XY {
    [a[0] - b[0], a[1] - b[1]]
}
fn dot(a: XY, b: XY) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn cross(a: XY, b: XY) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn at(p: XY, u: XY, t: f64) -> XY {
    [p[0] + u[0] * t, p[1] + u[1] * t]
}
fn unit(v: XY) -> Option<XY> {
    let long = v[0].hypot(v[1]);
    (long > 1e-9).then(|| [v[0] / long, v[1] / long])
}

/// The corner that an arc rounds off.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Bend {
    corner: XY,
    /// Which way its two sides go from there.
    sides: [XY; 2],
    /// Its ends now, and the far ends of the straight tracks that go on from them.
    pub ends: [XY; 2],
    pub on: [Option<XY>; 2],
}
/// The arc with the cursor somewhere.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Bent {
    Arc([XY; 3]),
    /// Nothing is left of it: its sides meet here.
    Corner(XY),
}

impl Bend {
    /// `next` is where the straight track at each end goes on to. It is taken along when it is in
    /// line with the arc there.
    pub fn new([a, m, b]: [XY; 3], next: [Option<XY>; 2]) -> R<Self> {
        let (u, v) = (sub(m, a), sub(b, a));
        let det = 2. * cross(u, v);
        if det.abs() < 1e-9 {
            return Err("This arc is as good as straight".into());
        }
        let c = [a[0] + (v[1] * dot(u, u) - u[1] * dot(v, v)) / det, a[1] + (u[0] * dot(v, v) - v[0] * dot(u, u)) / det];
        // The middle lies on the same side of the chord as the centre when it is more than half a circle.
        if cross(v, sub(m, a)) * cross(v, sub(c, a)) >= 0. || dot(sub(a, c), sub(b, c)) < -0.9998 * dot(sub(a, c), sub(a, c)) {
            return Err("An arc of half a circle or more cannot be dragged".into());
        }
        let mut on = [None, None];
        let mut lines = [(a, [0.; 2]), (b, [0.; 2])];
        for (k, p) in [a, b].into_iter().enumerate() {
            let r = sub(p, c);
            let mut out = unit([-r[1], r[0]]).ok_or("An arc without a radius")?;
            // Away from the arc.
            if dot(out, sub(m, p)) > 0. {
                out = [-out[0], -out[1]];
            }
            if let Some((far, way)) = next[k].and_then(|far| Some((far, unit(sub(far, p))?))) && dot(way, out) > 0. && cross(way, out).abs() < 1f64.to_radians().sin() {
                (on[k], out) = (Some(far), way);
            }
            lines[k] = (p, out);
        }
        let [(p, u), (q, v)] = lines;
        let det = cross(u, v);
        if det.abs() < 1e-6 {
            return Err("The two sides of this arc are parallel".into());
        }
        Ok(Self { corner: at(p, u, cross(sub(q, p), v) / det), sides: [u, v], ends: [a, b], on })
    }
    /// The arc that runs through `to`, or as near to it as its sides let it.
    pub fn through(&self, to: XY) -> Bent {
        let [u, v] = self.sides;
        let Some(half) = unit([u[0] + v[0], u[1] + v[1]]) else { return Bent::Corner(self.corner) };
        // Along a side for each step along the line halfway between them, and the radius.
        let (along, round) = (dot(u, half), cross(u, half).abs());
        let most = [0, 1].map(|k| dot(sub(self.on[k].unwrap_or(self.ends[k]), self.corner), self.sides[k])).into_iter().fold(f64::MAX, f64::min).max(0.);
        let mut p = sub(to, self.corner);
        // Into the triangle between the corner and the farthest ends.
        let [a, b] = [[0.; 2], [u[0] * most, u[1] * most]];
        let c = [v[0] * most, v[1] * most];
        let turn = cross(sub(b, a), sub(c, a)).signum();
        if [(a, b), (b, c), (c, a)].iter().any(|(s, e)| cross(sub(*e, *s), sub(p, *s)) * turn < 0.) {
            let near = |s: XY, e: XY| {
                let w = sub(e, s);
                at(s, w, (dot(sub(p, s), w) / dot(w, w).max(1e-18)).clamp(0., 1.))
            };
            let far = |q: &XY| dot(sub(p, *q), sub(p, *q));
            p = [near(a, b), near(b, c), near(c, a)].into_iter().min_by(|x, y| far(x).total_cmp(&far(y))).unwrap_or(p);
        }
        let (ahead, all) = (dot(p, half), dot(p, p));
        let step = (ahead + (ahead * ahead - along * along * all).max(0.).sqrt()) / (along * along);
        let long = (step * along).min(most);
        let step = long / along;
        let [s, e] = [at(self.corner, u, long), at(self.corner, v, long)];
        if sub(s, e)[0].hypot(sub(s, e)[1]) <= CLOSE {
            return Bent::Corner(self.corner);
        }
        // An end that all but reaches the next corner is there.
        let snap = |k: usize, p: XY| match self.on[k].unwrap_or(self.ends[k]) {
            q if sub(p, q)[0].hypot(sub(p, q)[1]) <= CLOSE => q,
            _ => drag_shapes::nm(p),
        };
        Bent::Arc([snap(0, s), drag_shapes::nm(at(self.corner, half, step * (1. - round))), snap(1, e)])
    }
    /// Everything as one line of short straight runs, from what is fixed on one side to the other.
    pub fn line(&self, bent: Bent) -> Vec<XY> {
        let fixed = [0, 1].map(|k| self.on[k].unwrap_or(self.ends[k]));
        let mut out = vec![fixed[0]];
        match bent {
            Bent::Corner(p) => out.push(drag_shapes::nm(p)),
            Bent::Arc(points) => out.extend(curve(points)),
        }
        out.push(fixed[1]);
        out.dedup_by(|a, b| sub(*a, *b)[0].hypot(sub(*a, *b)[1]) < 1e-6);
        out
    }
}

/// A stretch of a line that partly runs along an arc.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Stretch {
    Straight([XY; 2]),
    Arc([XY; 3]),
}
/// What of a line lies on this arc, whose short runs it has, as arcs again; the rest as it is.
pub(super) fn stretches(line: &[XY], arc: [XY; 3]) -> Vec<Stretch> {
    let on = curve(arc);
    let same = |p: XY, q: XY| sub(p, q)[0].hypot(sub(p, q)[1]) < 1.5e-6;
    let place = |p: XY| on.iter().position(|q| same(*q, p));
    let mut out = vec![];
    let mut i = 0;
    while i + 1 < line.len() {
        // As far as it goes from one of its points to the next.
        let first = place(line[i]);
        let mut far = i;
        while let (Some(k), Some(n)) = (first, line.get(far + 1).and_then(|p| place(*p))) {
            if n != k + far + 1 - i {
                break;
            }
            far += 1;
        }
        if let (Some(k), true) = (first, far > i) {
            let n = k + far - i;
            // The middle is one of its points, or halfway between two that are on it.
            let mid = if (k, n) == (0, on.len() - 1) { arc[1] } else { halfway(arc, on[k], on[n]) };
            out.push(Stretch::Arc([line[i], mid, line[far]]));
            i = far;
        } else {
            out.push(Stretch::Straight([line[i], line[i + 1]]));
            i += 1;
        }
    }
    out
}
/// The point of an arc of less than half a circle that is halfway between two on it.
fn halfway([a, m, b]: [XY; 3], p: XY, q: XY) -> XY {
    let (u, v) = (sub(m, a), sub(b, a));
    let det = 2. * cross(u, v);
    let c = [a[0] + (v[1] * dot(u, u) - u[1] * dot(v, v)) / det, a[1] + (u[0] * dot(v, v) - v[0] * dot(u, u)) / det];
    let r = sub(a, c)[0].hypot(sub(a, c)[1]);
    let way = [0, 1].map(|k| sub(p, c)[k] + sub(q, c)[k]);
    unit(way).map_or(m, |w| drag_shapes::nm(at(c, w, r)))
}

/// An arc as short straight runs, no more than 2 µm off it.
pub(super) fn curve([a, m, b]: [XY; 3]) -> Vec<XY> {
    let (u, v) = (sub(m, a), sub(b, a));
    let det = 2. * cross(u, v);
    if det.abs() < 1e-9 {
        return vec![a, b];
    }
    let c = [a[0] + (v[1] * dot(u, u) - u[1] * dot(v, v)) / det, a[1] + (u[0] * dot(v, v) - v[0] * dot(u, u)) / det];
    let r = sub(a, c);
    let radius = r[0].hypot(r[1]);
    let half = |p: XY, q: XY| cross(sub(p, c), sub(q, c)).atan2(dot(sub(p, c), sub(q, c)));
    let sweep = half(a, m) + half(m, b);
    let one = 2. * (1. - (2e-3 / radius).min(0.5)).acos();
    let n = ((sweep.abs() / one).ceil() as usize).clamp(2, 180);
    let mut out: Vec<XY> = (0..=n).map(|i| {
        let (s, k) = (sweep * i as f64 / n as f64).sin_cos();
        drag_shapes::nm([c[0] + r[0] * k - r[1] * s, c[1] + r[0] * s + r[1] * k])
    }).collect();
    (out[0], out[n]) = (a, b);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_left_of_an_arc_is_an_arc() {
        let k = 2. - 2f64.sqrt();
        let arc = [[2., 0.], [k, k], [0., 2.]];
        let on = curve(arc);
        let whole: Vec<XY> = [[5., 0.]].into_iter().chain(on.iter().copied()).chain([[0., 5.]]).collect();
        assert_eq!(stretches(&whole, arc), [Stretch::Straight([[5., 0.], [2., 0.]]), Stretch::Arc(arc), Stretch::Straight([[0., 2.], [0., 5.]])]);
        // It leaves the arc after three runs, and comes back for the last two.
        let n = on.len();
        let line: Vec<XY> = on[..4].iter().copied().chain([[1.5, 1.5]]).chain(on[n - 3..].iter().copied()).collect();
        let all = stretches(&line, arc);
        let [Stretch::Arc(a), Stretch::Straight(_), Stretch::Straight(_), Stretch::Arc(b)] = all[..] else { panic!("{all:?}") };
        assert!(a[0] == on[0] && a[2] == on[3] && b[0] == on[n - 3] && b[2] == on[n - 1]);
        for p in [a[1], b[1]] {
            assert!((sub(p, [2., 2.])[0].hypot(sub(p, [2., 2.])[1]) - 2.).abs() < 2e-6, "{p:?} is off the arc");
        }
    }

    /// A quarter of a circle of radius 2 that rounds off the corner at 0, 0.
    fn quarter(next: [Option<XY>; 2]) -> Bend {
        let k = 2. - 2f64.sqrt();
        Bend::new([[2., 0.], [k, k], [0., 2.]], next).unwrap()
    }
    fn near(a: XY, b: XY) -> bool {
        sub(a, b)[0].hypot(sub(a, b)[1]) < 3e-6
    }

    #[test]
    fn the_radius_follows_the_cursor() {
        let bend = quarter([Some([10., 0.]), Some([0., 6.])]);
        assert!(near(bend.corner, [0., 0.]));
        for r in [0.5, 1., 2., 5.] {
            let k = r - r / 2f64.sqrt();
            let Bent::Arc([a, m, b]) = bend.through([k, k]) else { panic!("{r}") };
            assert!(near(a, [r, 0.]) && near(m, [k, k]) && near(b, [0., r]), "{r}: {a:?} {m:?} {b:?}");
        }
        // Anywhere on the arc is the same arc.
        let Bent::Arc(all) = bend.through([3. - 3. * 0.6, 3. - 3. * 0.8]) else { panic!() };
        assert!(near(all[0], [3., 0.]) && near(all[2], [0., 3.]));
        // No farther than the shorter side, and nothing is left at the corner or behind it.
        let Bent::Arc(all) = bend.through([5., 5.]) else { panic!() };
        assert!(near(all[0], [6., 0.]) && all[2] == [0., 6.]);
        assert_eq!(bend.through([-1., -1.]), Bent::Corner(bend.corner));
    }
    #[test]
    fn a_side_that_does_not_go_on_can_only_shrink() {
        // The track at the first end leaves at an angle, so it is not taken along.
        let bend = quarter([Some([5., 3.]), Some([0., 6.])]);
        assert_eq!(bend.on, [None, Some([0., 6.])]);
        let Bent::Arc(all) = bend.through([3., 3.]) else { panic!() };
        assert!(near(all[0], [2., 0.]) && near(all[2], [0., 2.]));
        let line = bend.line(bend.through([0.3, 0.3]));
        assert!(line[0] == [2., 0.] && line[line.len() - 1] == [0., 6.] && line.len() > 6);
    }
    #[test]
    fn half_circles_and_straight_ones_are_refused() {
        assert!(Bend::new([[1., 0.], [0., 1.], [-1., 0.]], [None; 2]).is_err());
        assert!(Bend::new([[1., 0.], [-0.8, -0.6], [0., 1.]], [None; 2]).is_err());
        assert!(Bend::new([[0., 0.], [1., 0.], [2., 0.]], [None; 2]).is_err());
    }
}
