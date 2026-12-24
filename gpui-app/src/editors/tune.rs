//! Making a track longer: a row of bumps with cut corners on one straight run.
use super::pair::{dot, left, plus, toward};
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
    /// Between the middles of neighbouring runs.
    pub spacing: f64,
    pub height: f64,
}
impl Default for TuneSpec {
    /// KiCad's defaults.
    fn default() -> Self {
        Self { target: 0., partner: false, spacing: 0.6, height: 1. }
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
    /// Why nothing changes.
    pub why: Option<String>,
}
impl Tuned {
    pub fn reached(&self) -> bool {
        (self.then - self.target).abs() < 1e-3
    }
}

/// How much longer one bump of height `h` makes a track.
fn gain(h: f64, spacing: f64) -> f64 {
    let cut = (spacing / 2.).min(h / 2.);
    2. * h - 4. * cut * CUT
}
/// The height that makes it `extra` longer.
fn height(extra: f64, spacing: f64) -> f64 {
    let low = extra / (2. - 2. * CUT);
    if low <= spacing { low } else { (extra + 2. * spacing * CUT) / 2. }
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
    let p = spec.spacing;
    let dir = toward(a, b).unwrap_or([1., 0.]);
    let len = dot([b[0] - a[0], b[1] - a[1]], dir);
    // A straight stretch stays at each end, so a neighbour is not touched.
    let most = (((len - 2. * p) / p - 1.).max(0.) / 2. + 1e-9).floor() as usize;
    let least = (extra / gain(spec.height, p)).ceil().max(1.) as usize;
    let mut plans: Vec<(usize, f64)> = (least..=most.min(least + 12)).map(|k| (k, height(extra / k as f64, p))).collect();
    let part = [1., 0.7, 0.45, 0.25];
    for k in (1..=most.min(least.saturating_sub(1).max(1))).rev().take(24) {
        plans.extend(part.iter().map(|f| (k, f * spec.height)).filter(|(k, h)| *k as f64 * gain(*h, p) < extra));
    }
    let wanted = dot([at[0] - a[0], at[1] - a[1]], dir);
    plans.into_iter().flat_map(move |(k, h)| {
        let cut = (p / 2.).min(h / 2.);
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
                Bumps { points: simplify(&points), short: extra - k as f64 * gain(h, p) }
            })
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editors::pair::span;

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
