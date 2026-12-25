//! Where the wires go that are stretched when things on a sheet are dragged. As KiCad's
//! `SCH_MOVE_TOOL::orthoLineDrag` does it, a wire leaves both its ends the way it did, its bends
//! step aside for one another, and a corner there already is moves along. Here each path is also
//! tried against what is on the sheet, so that no two nets touch where there is another way.
use super::*;

/// What wires come on when nothing else is said.
const STEP: f64 = 1.27;
const TOUCH: f64 = 1000.;

/// What a path must not touch.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Around {
    pub lines: Vec<(u64, [XY; 2])>,
    pub points: Vec<XY>,
}

fn cross([a, b]: [XY; 2], [c, d]: [XY; 2]) -> bool {
    let side = |a: XY, b: XY, p: XY| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
    side(a, b, c) * side(a, b, d) < -1e-9 && side(c, d, a) * side(c, d, b) < -1e-9
}

impl Around {
    pub fn shifted(&self, by: impl Into<Swing>) -> impl Iterator<Item = (u64, [XY; 2])> + '_ {
        let by = by.into();
        self.lines.iter().map(move |(id, l)| (*id, l.map(|p| by.to(p))))
    }
    /// How bad a path is: touching another net is worst, crossing it only less tidy. `but` is a
    /// line that the path replaces.
    fn trouble(&self, path: &[XY], but: Option<u64>) -> f64 {
        let (Some(first), Some(last)) = (path.first(), path.last()) else { return 0. };
        let end = |p: XY| same(p, *first) || same(p, *last);
        // Along a line it hangs on anyway it meets nothing new.
        let hangs: Vec<[XY; 2]> = self.lines.iter().filter(|l| Some(l.0) != but && (on(*first, l.1) || on(*last, l.1))).map(|l| l.1).collect();
        let new: Vec<[XY; 2]> = path.windows(2).map(|w| [w[0], w[1]]).filter(|w| !hangs.iter().any(|l| on(w[0], *l) && on(w[1], *l))).collect();
        let runs = |p: XY| new.iter().any(|w| on(p, *w));
        let mut bad = self.points.iter().filter(|p| !end(**p) && runs(**p)).count() as f64 * TOUCH;
        for (_, l) in self.lines.iter().filter(|l| Some(l.0) != but) {
            let own = on(*first, *l) || on(*last, *l);
            if l.iter().any(|p| !end(*p) && runs(*p)) || path.iter().any(|p| !end(*p) && on(*p, *l)) {
                bad += if own { 0.5 } else { TOUCH };
            } else if !own && path.windows(2).any(|w| cross([w[0], w[1]], *l)) {
                bad += 1.;
            }
        }
        bad
    }
    fn near(&self, a: XY, b: XY) -> Self {
        let room = 26. * STEP;
        let (low, high) = ([a[0].min(b[0]) - room, a[1].min(b[1]) - room], [a[0].max(b[0]) + room, a[1].max(b[1]) + room]);
        let meets = |a: XY, b: XY| (0..2).all(|k| a[k].min(b[k]) <= high[k] && a[k].max(b[k]) >= low[k]);
        Self {
            lines: self.lines.iter().filter(|(_, l)| meets(l[0], l[1])).copied().collect(),
            points: self.points.iter().filter(|p| meets(**p, **p)).copied().collect(),
        }
    }
}

/// Without corners that are none.
fn plain(path: impl IntoIterator<Item = XY>) -> Vec<XY> {
    let mut out: Vec<XY> = vec![];
    for p in path {
        if out.last().is_some_and(|q| same(*q, p)) {
            continue;
        }
        if let [.., a, b] = out[..] && on(b, [a, p]) {
            out.pop();
        }
        out.push(p);
    }
    out
}

/// Ways from `a` to `b` with how much each is to be avoided, the best first. `flat` is how it sets
/// off from `a`; a stretched wire also arrives at `b` that way.
fn ways(a: XY, b: XY, flat: bool, stretched: bool) -> Vec<(f64, Vec<XY>)> {
    if same([a[0], 0.], [b[0], 0.]) || same([0., a[1]], [0., b[1]]) {
        let mut out = vec![(0., plain([a, b]))];
        let upright = same([a[0], 0.], [b[0], 0.]);
        for k in 1..=24 {
            for side in [1., -1.] {
                let mut d = [0., 0.];
                d[usize::from(!upright)] = side * k as f64 * STEP;
                out.push((3. + 0.01 * k as f64, plain([a, plus(a, d), plus(b, d), b])));
            }
        }
        return out;
    }
    let mut out = vec![];
    for (family, flat) in [flat, !flat].into_iter().enumerate() {
        let k = usize::from(!flat);
        let via = |c: f64| {
            let (mut p, mut q) = (a, b);
            (p[k], q[k]) = (c, c);
            plain([a, p, q, b])
        };
        let (toward, other) = ((b[k] - a[k]).signum(), family as f64);
        let room = (b[k] - a[k]).abs();
        for n in 1..=40 {
            let step = n as f64 * STEP;
            if step < room - 1e-4 {
                out.push((if stretched { other } else { 0.3 + 0.2 * other } + 0.01 * n as f64, via(b[k] - toward * step)));
            }
            if n <= 24 {
                out.push((2. + other + 0.01 * n as f64, via(b[k] + toward * step)));
                out.push((2. + other + 0.01 * n as f64, via(a[k] - toward * step)));
            }
        }
        out.push((if stretched { 0.5 } else { 0. } + 0.1 * other, via(b[k])));
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

/// Ways with a bend more than those: off to one side, along, and in from the other side.
fn longer(a: XY, b: XY, flat: bool) -> Vec<(f64, Vec<XY>)> {
    let aside = || (1..=24).flat_map(|n| [n as f64 * STEP, n as f64 * -STEP]);
    let mut out = vec![];
    for (other, k) in [usize::from(!flat), usize::from(flat)].into_iter().enumerate() {
        for (c, r) in aside().flat_map(|c| aside().map(move |r| (c, r))) {
            let (mut p, mut q, mut e) = (a, a, b);
            p[k] = a[k] + c;
            (q[k], q[1 - k]) = (p[k], b[1 - k] + r);
            e[1 - k] = q[1 - k];
            out.push((4. + other as f64 * 0.1 + 0.01 * (c.abs() + r.abs()) / STEP, plain([a, p, q, e, b])));
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}
/// The best way there is. The longer ones only come in where all others touch another net.
fn find(around: &Around, a: XY, b: XY, flat: bool, stretched: bool) -> (f64, Vec<XY>) {
    let best = pick(around, ways(a, b, flat, stretched));
    if best.0 < TOUCH || same(a, b) {
        return best;
    }
    let more = pick(around, longer(a, b, flat));
    if more.0 < TOUCH { more } else { best }
}

/// Where everything comes to lie.
#[derive(Debug, Default)]
pub(super) struct Laid {
    /// For each stretched line and each new wire, in their order.
    pub lines: Vec<Vec<XY>>,
    pub stubs: Vec<Vec<XY>>,
    /// Lines that stay but for a corner that moved.
    pub corners: Vec<(u64, bool, [XY; 2])>,
}

impl Pulled {
    pub(super) fn lay(&self, by: impl Into<Swing>) -> Laid {
        let by = by.into();
        let delta = by.delta;
        let mut out = Laid { lines: vec![vec![]; self.lines.len()], stubs: vec![vec![]; self.stubs.len()], corners: vec![] };
        let mut all = self.stay.clone();
        all.lines.extend(self.ride.shifted(by));
        all.points.extend(self.ride.points.iter().map(|p| by.to(*p)));
        // From the front of the move to the back, each steps further aside than the one before.
        let turn = |p: XY, flat: bool| if flat { p[1] * delta[1].signum() } else { p[0] * delta[0].signum() };
        let mut order: Vec<usize> = (0..self.lines.len()).collect();
        order.sort_by(|a, b| {
            let key = |i: usize| turn(self.lines[i].near, self.lines[i].flat());
            key(*a).total_cmp(&key(*b))
        });
        for i in order {
            let l = &self.lines[i];
            let to = by.to(l.near);
            let here = all.near(l.far, to);
            let straight = same([l.far[0], 0.], [l.near[0], 0.]) || same([0., l.far[1]], [0., l.near[1]]);
            let mut best = if straight { find(&here, l.far, to, l.flat(), true) } else { (0., plain([l.far, to])) };
            if let Some(turned) = self.turned(l, by.by(l.near), &all, &here, best.0) {
                let (id, ends, path) = turned;
                all.lines.iter_mut().filter(|o| o.0 == id).for_each(|o| o.1 = ends);
                out.corners.retain(|c| c.0 != id);
                out.corners.push((id, l.bus, ends));
                best.1 = path;
            }
            all.lines.extend(best.1.windows(2).map(|w| (0, [w[0], w[1]])));
            out.lines[i] = best.1;
        }
        let mut order: Vec<usize> = (0..self.stubs.len()).collect();
        let sets_off = |i: usize| self.stubs[i].upright.map_or(delta[0].abs() >= delta[1].abs(), |u| !u);
        order.sort_by(|a, b| turn(self.stubs[*a].at, sets_off(*a)).total_cmp(&turn(self.stubs[*b].at, sets_off(*b))));
        for i in order {
            let s = &self.stubs[i];
            let to = by.to(s.at);
            let path = find(&all.near(s.at, to), s.at, to, sets_off(i), false).1;
            all.lines.extend(path.windows(2).map(|w| (0, [w[0], w[1]])));
            out.stubs[i] = path;
        }
        out
    }
    /// The corner at the end that stays, moved along instead, if that is no worse than `best`.
    fn turned(&self, l: &Pull, delta: XY, all: &Around, here: &Around, best: f64) -> Option<(u64, [XY; 2], Vec<XY>)> {
        let id = l.corner?;
        let k = usize::from(l.flat());
        let mut by = [0., 0.];
        by[k] = delta[k];
        if same(by, [0., 0.]) {
            return None;
        }
        let was = all.lines.iter().find(|o| o.0 == id)?.1;
        let e = was.iter().position(|p| same(*p, l.far))?;
        let mut now = was;
        now[e] = plus(l.far, by);
        // What is on the other line stays on it.
        if all.points.iter().any(|p| between(*p, was) && !on(*p, now)) || all.lines.iter().any(|o| o.0 != id && o.1.iter().any(|p| between(*p, was) && !on(*p, now))) {
            return None;
        }
        let to = plus(l.near, delta);
        let whole = plain([now[1 - e], now[e], to]);
        (here.trouble(&whole, Some(id)) - 1. <= best).then(|| (id, now, plain([now[e], to])))
    }
}

/// Spots from `a` to `b`, without these two.
pub(super) fn steps(a: XY, b: XY) -> Vec<XY> {
    let long = (b[0] - a[0]).hypot(b[1] - a[1]);
    let way = [(b[0] - a[0]) / long, (b[1] - a[1]) / long];
    (1..400).map(|n| n as f64 * STEP).take_while(|d| *d < long - 1e-4).map(|d| plus(a, way.map(|w| w * d))).collect()
}

fn pick(around: &Around, ways: Vec<(f64, Vec<XY>)>) -> (f64, Vec<XY>) {
    let mut best = (f64::MAX, vec![]);
    for (cost, path) in ways {
        if cost >= best.0 {
            break;
        }
        let all = cost + around.trouble(&path, None);
        if all < best.0 {
            best = (all, path);
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn drag(wires: &[[XY; 2]], more: Around, delta: XY) -> Laid {
        let lines = wires.iter().map(|w| Pull { id: 0, bus: false, far: w[0], near: w[1], corner: None }).collect();
        Pulled { lines, stay: more, ..Pulled::default() }.lay(delta)
    }

    #[test]
    fn bends_step_aside_for_one_another() {
        let wires: Vec<[XY; 2]> = (0..4).map(|i| [[0., i as f64 * 2.54], [25.4, i as f64 * 2.54]]).collect();
        for (delta, columns) in [([5.08, 10.16], [1., 2., 3., 4.]), ([5.08, -10.16], [4., 3., 2., 1.])] {
            let laid = drag(&wires, Around::default(), delta);
            for (i, path) in laid.lines.iter().enumerate() {
                let (y, c) = (i as f64 * 2.54, 30.48 - columns[i] * STEP);
                let want = [[0., y], [c, y], [c, y + delta[1]], [30.48, y + delta[1]]];
                assert!(path.len() == 4 && path.iter().zip(want).all(|(p, q)| same(*p, q)), "{delta:?} {i} {path:?}");
            }
        }
        // Pushed together, no wire is left, and it does not go around for that.
        let wall = Around { lines: vec![(7, [[0., -20.], [0., 20.]])], points: vec![[0., 0.]] };
        assert_eq!(drag(&wires[..1], wall, [-25.4, 0.]).lines[0].len(), 1);
        // Straight on, nothing bends.
        assert!(drag(&wires, Around::default(), [-5.08, 0.]).lines.iter().all(|p| p.len() == 2));
    }
    #[test]
    fn a_path_keeps_off_what_is_there() {
        let pin = [25.4 - STEP, 2.54];
        let laid = drag(&[[[0., 0.], [25.4, 0.]]], Around { points: vec![pin], ..Around::default() }, [0., 5.08]);
        assert!(!laid.lines[0].windows(2).any(|w| on(pin, [w[0], w[1]])) && laid.lines[0].len() == 4);
        // A line across the way back is crossed, not touched.
        let wall = Around { lines: vec![(7, [[10., -20.], [10., 20.]])], ..Around::default() };
        assert_eq!(wall.trouble(&[[0., 0.], [20., 0.]], None), 1.);
        assert_eq!(wall.trouble(&[[0., 0.], [10., 0.], [10., 5.], [20., 5.]], None), TOUCH);
        assert_eq!(wall.trouble(&[[0., 0.], [10., 0.], [10., 5.], [20., 5.]], Some(7)), 0.);
        // Sliding along the line it is on, it passes the pin that is there.
        let pinned = Around { points: vec![[10., 5.]], ..wall };
        assert_eq!([[[10., 0.], [10., 8.]], [[10., 0.], [10., 30.]]].map(|p| pinned.trouble(&p, None)), [0., TOUCH + 0.5]);
    }
    #[test]
    fn wires_that_change_sides_do_not_touch() {
        // A part with a pin on either side, turned half around: both wires start on one row and end on another.
        let (left, right) = ([20.32, 0.], [30.48, 0.]);
        let pull = |id, far, near| Pull { id, bus: false, far, near, corner: None };
        let lines = vec![pull(1, [50.8, 0.], right), pull(2, [0., 0.], left)];
        let ride = Around { points: vec![left, right], ..Around::default() };
        let pulled = Pulled { lines, ride, ..Pulled::default() };
        let mut twist = crate::editors::rotation::Twist::new([25.4, 0.]);
        twist.turn(180.);
        for delta in [[0., -40.64], [0., 40.64], [0., 5.08], [2.54, -20.32], [0., 0.]] {
            let by = Swing { twist: Some(twist), delta };
            let laid = pulled.lay(by);
            assert_eq!(laid.lines.iter().map(|l| *l.last().unwrap()).collect::<Vec<_>>(), [by.to(right), by.to(left)]);
            let other = Around { lines: laid.lines[1].windows(2).map(|w| (0, [w[0], w[1]])).collect(), points: vec![[0., 0.], by.to(left)] };
            assert!(other.trouble(&laid.lines[0], None) < TOUCH, "{delta:?} {:?}", laid.lines);
        }
    }
    #[test]
    fn a_bend_more_where_all_else_touches() {
        // Another wire comes in from the left on the row of the pin, and one leaves to the right on that of the start.
        let (a, b) = ([0., 0.], [13.97, -40.64]);
        let taken = Around {
            lines: vec![(1, [[30.48, 0.], [5.08, 0.]]), (2, [[5.08, 0.], [5.08, b[1]]]), (3, [[5.08, b[1]], [-11.43, b[1]]])],
            points: vec![[0., -39.37], [b[0], -39.37]],
        };
        assert!(pick(&taken, ways(a, b, true, true)).0 >= TOUCH);
        let (cost, path) = find(&taken, a, b, true, true);
        assert!(cost < TOUCH && path.len() == 5 && path[0] == a && path[4] == b, "{cost} {path:?}");
    }
    #[test]
    fn a_corner_moves_along() {
        // Down from (0,20) to (0,0), then across to the pin at (10,0).
        let stay = Around { lines: vec![(9, [[0., 20.], [0., 0.]])], points: vec![[0., 20.]] };
        let lines = vec![Pull { id: 1, bus: false, far: [0., 0.], near: [10., 0.], corner: Some(9) }];
        let pulled = Pulled { lines, stay, ..Pulled::default() };
        let laid = pulled.lay([2., 5.]);
        assert_eq!((laid.lines, laid.corners), (vec![vec![[0., 5.], [12., 5.]]], vec![(9, false, [[0., 20.], [0., 5.]])]));
        // Not past what is on the line that would grow shorter.
        let mut held = pulled.clone();
        held.stay.points.push([0., 2.]);
        assert!(held.lay([2., 5.]).corners.is_empty());
    }
}
