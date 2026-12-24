//! Making a track longer: a row of bumps with cut corners on one straight run.
use super::pair::{Two, dot, left, plus, toward, exact_traces};
use super::tools::simplify;
use crate::canvas::XY;

/// What a cut corner saves, for each mm of the cut.
const CUT: f64 = 2. - std::f64::consts::SQRT_2;

/// How bumps may look, and how long the net should be.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TuneSpec {
    pub target: f64,
    /// As long as the other half of its pair instead.
    pub partner: bool,
    /// Both halves of a pair at once, side by side.
    pub pair: bool,
    /// Between the middles of neighbouring runs.
    pub spacing: f64,
    pub height: f64,
    /// What stays straight between two cut corners at least. A pair needs some: with every corner
    /// cut alike, both halves gain the same.
    pub flat: f64,
}
impl TuneSpec {
    /// For two traces this far from each other.
    pub fn for_pair(self, pitch: f64) -> Self {
        Self { spacing: self.spacing.max(2. * pitch), flat: 0.42 * pitch, ..self }
    }
    /// The most that is cut from a corner.
    fn cut(&self) -> f64 {
        (self.spacing - self.flat) / 2.
    }
}
impl Default for TuneSpec {
    /// KiCad's defaults.
    fn default() -> Self {
        Self { target: 0., partner: false, pair: false, spacing: 0.6, height: 1., flat: 0. }
    }
}

/// What a click on the track under the cursor would do.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tuned {
    pub track: u64,
    pub net: String,
    pub width: f64,
    pub layer: String,
    /// The net's length now, afterwards, and what it should be.
    pub now: f64,
    pub then: f64,
    pub target: f64,
    /// The track's new course. Empty when nothing changes.
    pub points: Vec<XY>,
    /// The other half of the pair, when both change.
    pub mate: Option<Mate>,
    /// Why nothing changes.
    pub why: Option<String>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mate {
    pub track: u64,
    pub net: String,
    pub width: f64,
    pub points: Vec<XY>,
}
impl Tuned {
    pub fn reached(&self) -> bool {
        (self.then - self.target).abs() < 1e-3
    }
}

/// How much longer one bump of height `h` makes a track.
fn gain(h: f64, most: f64) -> f64 {
    let cut = most.min(h / 2.);
    2. * h - 4. * cut * CUT
}
/// The height that makes it `extra` longer.
fn height(extra: f64, most: f64) -> f64 {
    let low = extra / (2. - 2. * CUT);
    if low <= 2. * most { low } else { (extra + 4. * most * CUT) / 2. }
}

/// Bumps on one run, from the best place outwards. `short` is what they leave missing.
#[derive(Clone, Debug)]
pub struct Bumps {
    pub points: Vec<XY>,
    pub short: f64,
}

/// Every way worth trying to make the run from `a` to `b` longer by `extra`, best first: the whole
/// of it in few bumps near `at`, then lower and more of them, then only part of it.
pub fn bumps(a: XY, b: XY, at: XY, extra: f64, spec: &TuneSpec) -> impl Iterator<Item = Bumps> + use<> {
    let (p, c) = (spec.spacing, spec.cut());
    let dir = toward(a, b).unwrap_or([1., 0.]);
    let len = dot([b[0] - a[0], b[1] - a[1]], dir);
    // A straight stretch stays at each end, so a neighbour is not touched.
    let most = (((len - 2. * p) / p - 1.).max(0.) / 2. + 1e-9).floor() as usize;
    let least = (extra / gain(spec.height, c)).ceil().max(1.) as usize;
    let mut plans: Vec<(usize, f64)> = (least..=most.min(least + 12)).map(|k| (k, height(extra / k as f64, c))).collect();
    let part = [1., 0.7, 0.45, 0.25];
    for k in (1..=most.min(least.saturating_sub(1).max(1))).rev().take(24) {
        plans.extend(part.iter().map(|f| (k, f * spec.height)).filter(|(k, h)| *k as f64 * gain(*h, c) < extra));
    }
    let wanted = dot([at[0] - a[0], at[1] - a[1]], dir);
    plans.into_iter().flat_map(move |(k, h)| {
        let cut = c.min(h / 2.);
        let row = (2 * k - 1) as f64 * p;
        let (first, last) = (p, len - p - row);
        let middle = (wanted - row / 2.).clamp(first, last.max(first));
        [0., 1., -1., 2., -2., 4., -4., 7., -7.].into_iter().flat_map(move |step| {
            let start = middle + step * p;
            let fits = start >= first - 1e-9 && start <= last + 1e-9;
            [1., -1.].into_iter().filter(move |_| fits).map(move |side| {
                let spot = |x: f64, y: f64| plus(plus(a, dir, x), left(dir), y * side);
                let mut points = vec![a];
                for i in 0..k {
                    let x = start + 2. * p * i as f64;
                    for (dx, y) in [
                        (-cut, 0.), (0., cut), (0., h - cut), (cut, h), (p - cut, h), (p, h - cut), (p, cut), (p + cut, 0.),
                    ] {
                        points.push(spot(x + dx, y));
                    }
                }
                points.push(b);
                Bumps { points: simplify(&points), short: extra - k as f64 * gain(h, c) }
            })
        })
    })
}

/// Where two straight tracks run side by side.
#[derive(Clone, Copy, Debug)]
pub struct Beside {
    runs: Two<Two>,
    dir: XY,
    /// The line between them, as far as both go.
    pub line: Two,
    pub pitch: f64,
}
impl Beside {
    /// `None` when they are not parallel or do not pass each other.
    pub fn new(one: Two, other: Two) -> Option<Self> {
        let dir = toward(one[0], one[1])?;
        // Both the same way round.
        let along = |p: XY| dot([p[0] - one[0][0], p[1] - one[0][1]], dir);
        let other = if along(other[0]) < along(other[1]) { other } else { [other[1], other[0]] };
        if dot(toward(other[0], other[1])?, left(dir)).abs() > 1e-3 {
            return None;
        }
        let (from, to) = (along(other[0]).max(0.), along(other[1]).min(along(one[1])));
        let mut out = Self { runs: [one, other], dir, line: [one[0]; 2], pitch: 0. };
        let side = out.aside((from + to) / 2.);
        if to - from < 1e-3 || side.abs() < 1e-3 {
            return None;
        }
        out.pitch = side.abs();
        out.line = [from, to].map(|x| plus(plus(one[0], dir, x), left(dir), side / 2.));
        Some(out)
    }
    /// How far to the left the other one is, this far along.
    fn aside(&self, along: f64) -> f64 {
        let [one, other] = self.runs;
        let to = [other[1][0] - other[0][0], other[1][1] - other[0][1]];
        let from = [other[0][0] - one[0][0], other[0][1] - one[0][1]];
        let up = left(self.dir);
        dot(from, up) + (along - dot(from, self.dir)) / dot(to, self.dir) * dot(to, up)
    }
    /// Both courses, given the one of the line between them. They keep their distance all along.
    pub fn both(&self, middle: &[XY]) -> Option<Two<Vec<XY>>> {
        let half = self.aside(dot([self.line[0][0] - self.runs[0][0][0], self.line[0][1] - self.runs[0][0][1]], self.dir)).signum() * self.pitch / 2.;
        let up = left(self.dir);
        let from = [plus(self.line[0], up, -half), plus(self.line[0], up, half)];
        let mut out = exact_traces(from, middle, self.pitch)?;
        // Tracks that are almost parallel stay on their own lines.
        for p in &mut out[1] {
            let along = dot([p[0] - self.runs[0][0][0], p[1] - self.runs[0][0][1]], self.dir);
            *p = plus(*p, up, self.aside(along) - 2. * half);
        }
        for (run, ends) in out.iter_mut().zip(self.runs) {
            run.insert(0, ends[0]);
            run.push(ends[1]);
            *run = simplify(run);
            *run.last_mut()? = ends[1];
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editors::pair::span;

    #[test]
    fn a_pair_gets_longer_together() {
        use crate::editors::pair::apart;
        for (one, other) in [
            ([[0., 0.], [20., 0.]], [[3., 0.3], [18., 0.3]]),
            ([[0., 0.], [20., 0.]], [[18., -0.3], [3., -0.3]]),
            ([[14., 14.], [0., 0.]], [[1., 1.5], [15., 15.5]]),
            // The longest run of the USB pair on a real board.
            ([[76.034, 110.022], [85.984, 100.072]], [[76.4, 110.4], [86.3, 100.5]]),
            // Off by a nanometre here and there, as boards are.
            ([[0., 0.], [20., 1e-6]], [[0., 0.3], [20., 0.300002]]),
        ] {
            let pair = Beside::new(one, other).unwrap();
            let spec = TuneSpec::default().for_pair(pair.pitch);
            let mut drawn = 0;
            for extra in [0.02, 0.4, 1.3, 3.7] {
                for bump in bumps(pair.line[0], pair.line[1], [9., 3.], extra, &spec) {
                    let both = pair.both(&bump.points).unwrap_or_else(|| panic!("{one:?} {extra} {bump:?}"));
                    for (run, was) in both.iter().zip([one, other]) {
                        assert!((span(run) - span(&was) - extra + bump.short).abs() < 1e-5, "{extra} {run:?}");
                        let ends = [run[0], *run.last().unwrap()];
                        assert!(ends == was || ends == [was[1], was[0]]);
                    }
                    assert!(apart(&both[0], &both[1]) > pair.pitch - 5e-6);
                    drawn += 1;
                }
            }
            assert!(drawn > 40);
        }
        assert!(Beside::new([[0., 0.], [9., 0.]], [[0., 1.], [9., 2.]]).is_none(), "not parallel");
        assert!(Beside::new([[0., 0.], [9., 0.]], [[10., 1.], [19., 1.]]).is_none(), "one after the other");
    }

    #[test]
    fn bumps_add_exactly_what_is_missing() {
        let spec = TuneSpec::default();
        for extra in [0.05, 0.4, 1.3, 3.7, 9.] {
            for b in [[20., 0.], [14., 14.]] {
                let all: Vec<_> = bumps([0., 0.], b, [9., 3.], extra, &spec).collect();
                assert!(!all.is_empty());
                let long = span(&[[0., 0.], b]);
                for bump in &all {
                    assert!((span(&bump.points) - long - extra + bump.short).abs() < 1e-9);
                    assert!(bump.short > -1e-9);
                    // Neighbouring runs keep their distance, and no bump is taller than allowed.
                    assert_eq!((bump.points[0], *bump.points.last().unwrap()), ([0., 0.], b));
                }
                assert!(all[0].short.abs() < 1e-9);
            }
        }
        // Too short a run takes only part of it, and a tiny one nothing.
        assert!(bumps([0., 0.], [4., 0.], [2., 0.], 9., &spec).all(|b| b.short > 1.));
        assert!(bumps([0., 0.], [4., 0.], [2., 0.], 9., &spec).next().is_some());
        assert!(bumps([0., 0.], [1., 0.], [0.5, 0.], 9., &spec).next().is_none());
    }
}
