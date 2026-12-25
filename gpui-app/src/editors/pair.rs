//! The shape of a differential pair: two traces that leave their pads, come together at the gap,
//! and turn as one about a line between them.
use super::tools::{Pushed, elbow45, simplify};
use crate::canvas::XY;

/// The positive and the negative one of anything.
pub type Two<T = XY> = [T; 2];

/// Sizes a pair is drawn with, in mm.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PairSizes {
    pub width: f64,
    pub gap: f64,
    pub via: f64,
    pub drill: f64,
}
impl PairSizes {
    /// From the middle of one trace to the middle of the other.
    pub fn pitch(&self) -> f64 {
        self.width + self.gap
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PairStart {
    pub nets: Two<String>,
    pub at: Two,
    pub layer: String,
    pub width: Option<f64>,
    pub gap: Option<f64>,
    pub via_size: Option<f64>,
    pub via_drill: Option<f64>,
    /// Size and hole of the class's micro vias.
    pub micro: Option<(f64, f64)>,
}

/// The traces of a pair on their layers, and the vias, that come before a leg.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Before {
    pub traces: Vec<(String, Two<Vec<XY>>)>,
    pub vias: Vec<(Two, super::tools::Span)>,
}

/// One layer's worth of a pair being drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct PairLeg {
    pub layer: String,
    /// The pads or vias it leaves, or where the traces came together on the way from them.
    pub from: Two,
    /// What was drawn before it, which is not on the board yet.
    pub before: Before,
    /// The way each trace took alone from pads too far apart, up to `from`.
    pub alone: Option<Two<Vec<XY>>>,
    /// Fixed corners of the line between the traces.
    pub corners: Vec<XY>,
    /// The corners there were before each click.
    pub clicks: Vec<Vec<XY>>,
}
impl PairLeg {
    pub fn new(layer: String, from: Two) -> Self {
        Self { layer, from, before: Before::default(), alone: None, corners: vec![], clicks: vec![] }
    }
    /// Both traces of the whole leg along `corners`, to `to` once they arrive.
    pub fn traces(&self, corners: &[XY], to: Option<Two>, pitch: f64) -> Option<Two<Vec<XY>>> {
        match &self.alone {
            None => traces(self.from, corners, to, pitch),
            Some(alone) if corners.is_empty() => Some(alone.clone()),
            Some(alone) => follow(alone, &traces(self.from, corners, to, pitch)?, pitch),
        }
    }
}

/// The way from a pair's last corner towards the cursor.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PairLead {
    /// The leg's corners after a click. The last one may have given way a little.
    pub corners: Vec<XY>,
    /// Both traces of this layer, whole.
    pub traces: Two<Vec<XY>>,
    pub clear: bool,
    /// Where it ended on both nets, or the vias asked for.
    pub end: Option<Two>,
    /// Each trace went alone to here, where the pair starts.
    pub gathered: Option<Two>,
    /// Where other tracks go to make room.
    pub pushed: Vec<Pushed>,
}

pub fn plus(a: XY, d: XY, by: f64) -> XY {
    [a[0] + d[0] * by, a[1] + d[1] * by]
}
pub fn dot(a: XY, b: XY) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
pub fn left(d: XY) -> XY {
    [-d[1], d[0]]
}
pub fn middle(p: Two) -> XY {
    [(p[0][0] + p[1][0]) / 2., (p[0][1] + p[1][1]) / 2.]
}
pub fn toward(a: XY, b: XY) -> Option<XY> {
    let d = [b[0] - a[0], b[1] - a[1]];
    let len = d[0].hypot(d[1]);
    (len > 1e-6).then(|| [d[0] / len, d[1] / len])
}
pub fn span(run: &[XY]) -> f64 {
    run.windows(2).map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1])).sum()
}

/// `p` moved by `off`, in whole nanometres as the board keeps it, rounded away from `p`. Rounded to
/// the nearest, both sides of a slanting pair can come out a nanometre too close.
fn aside(p: XY, off: XY) -> XY {
    [0, 1].map(|i| {
        let nm = (p[i] + off[i]) * 1e6;
        let whole = if off[i] > 1e-9 {
            (nm - 1e-2).ceil()
        } else if off[i] < -1e-9 {
            (nm + 1e-2).floor()
        } else {
            nm.round()
        };
        whole / 1e6
    })
}

/// `run` moved `by` to its left, corners kept sharp. `None` when a corner is too tight for that.
/// With `whole`, corners are where the board can keep them.
fn beside(run: &[XY], by: f64, whole: bool) -> Option<Vec<XY>> {
    let shift = |p, d: XY, by: f64| if whole { aside(p, [d[0] * by, d[1] * by]) } else { plus(p, d, by) };
    let ways: Vec<XY> = run.windows(2).map(|w| toward(w[0], w[1])).collect::<Option<_>>()?;
    let mut out = vec![shift(*run.first()?, left(*ways.first()?), by)];
    for (i, w) in ways.windows(2).enumerate() {
        let facing = dot(w[0], w[1]);
        if facing < -1e-6 {
            return None;
        }
        let (a, b) = (left(w[0]), left(w[1]));
        out.push(shift(run[i + 1], [a[0] + b[0], a[1] + b[1]], by / (1. + facing)));
    }
    out.push(shift(*run.last()?, left(*ways.last()?), by));
    let kept = out.windows(2).zip(&ways).all(|(w, d)| dot([w[1][0] - w[0][0], w[1][1] - w[0][1]], *d) > -1e-6);
    kept.then_some(out)
}

fn to_run(p: XY, a: XY, b: XY) -> f64 {
    let d = [b[0] - a[0], b[1] - a[1]];
    let len = dot(d, d);
    let t = if len < 1e-12 { 0. } else { (dot([p[0] - a[0], p[1] - a[1]], d) / len).clamp(0., 1.) };
    let q = plus(a, d, t);
    (p[0] - q[0]).hypot(p[1] - q[1])
}
fn crosses(a: XY, b: XY, c: XY, d: XY) -> bool {
    let side = |p: XY, q: XY, r: XY| (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]);
    side(a, b, c) * side(a, b, d) < 0. && side(c, d, a) * side(c, d, b) < 0.
}
/// The least distance between two lines of tracks.
pub fn apart(a: &[XY], b: &[XY]) -> f64 {
    let mut least = f64::MAX;
    for p in a.windows(2) {
        for q in b.windows(2) {
            if crosses(p[0], p[1], q[0], q[1]) {
                return 0.;
            }
            least = least
                .min(to_run(p[0], q[0], q[1]))
                .min(to_run(p[1], q[0], q[1]))
                .min(to_run(q[0], p[0], p[1]))
                .min(to_run(q[1], p[0], p[1]));
        }
    }
    least
}

/// From two pads to where the traces run side by side, bending so that they stay apart.
pub fn fan(pads: Two, out: Two, pitch: f64) -> Option<Two<Vec<XY>>> {
    let gap = |p: Two| (p[0][0] - p[1][0]).hypot(p[0][1] - p[1][1]);
    let enough = pitch.min(gap(pads)) - 2e-6;
    let run = |i: usize, straight| {
        let mut run = vec![pads[i]];
        run.extend(elbow45(pads[i], out[i], straight));
        run
    };
    [(true, true), (false, false), (true, false), (false, true)]
        .into_iter()
        .map(|(p, n)| [run(0, p), run(1, n)])
        .find(|r| r[0].len() < 2 || r[1].len() < 2 || apart(&r[0], &r[1]) >= enough)
}

/// Both traces along `corners`, from the pads `from` and, once it arrives, to `to`.
pub fn traces(from: Two, corners: &[XY], to: Option<Two>, pitch: f64) -> Option<Two<Vec<XY>>> {
    sides(from, corners, to, pitch, true)
}
/// Like `traces`, not yet rounded to what a board keeps, so that lengths are exact.
pub fn exact_traces(from: Two, corners: &[XY], pitch: f64) -> Option<Two<Vec<XY>>> {
    sides(from, corners, None, pitch, false)
}
fn sides(from: Two, corners: &[XY], to: Option<Two>, pitch: f64, whole: bool) -> Option<Two<Vec<XY>>> {
    let line = simplify(corners);
    let first = toward(*line.first()?, *line.get(1)?)?;
    // The positive one stays on the side its pad is on.
    let side = dot([from[0][0] - from[1][0], from[0][1] - from[1][1]], left(first));
    if side.abs() < 1e-6 {
        return None;
    }
    let by = pitch / 2. * side.signum();
    let runs = [beside(&line, by, whole)?, beside(&line, -by, whole)?];
    let mut out = fan(from, [runs[0][0], runs[1][0]], pitch)?;
    let end = match to {
        Some(to) => Some(fan(to, [*runs[0].last()?, *runs[1].last()?], pitch)?),
        None => None,
    };
    for i in 0..2 {
        out[i].extend(&runs[i]);
        if let Some(end) = &end {
            out[i].extend(end[i].iter().rev());
        }
        out[i] = simplify(&out[i]);
        // A trace never turns back on itself.
        let sharp = out[i].windows(3).any(|w| match (toward(w[0], w[1]), toward(w[1], w[2])) {
            (Some(a), Some(b)) => dot(a, b) < -1e-3,
            _ => false,
        });
        if sharp {
            return None;
        }
    }
    let least = [Some(from), to].into_iter().flatten().map(|p| (p[0][0] - p[1][0]).hypot(p[0][1] - p[1][1])).fold(pitch, f64::min);
    (apart(&out[0], &out[1]) >= least - 2e-6).then_some(out)
}

/// `next` after `first` where that ends, unless a trace turns back or comes too close to the other.
/// Both may start on pads nearer than the pitch.
pub fn follow(first: &Two<Vec<XY>>, next: &Two<Vec<XY>>, pitch: f64) -> Option<Two<Vec<XY>>> {
    let out = [0, 1].map(|i| simplify(&[&first[i][..], &next[i][1..]].concat()));
    let sharp = |run: &Vec<XY>| {
        run.windows(3).any(|w| matches!((toward(w[0], w[1]), toward(w[1], w[2])), (Some(a), Some(b)) if dot(a, b) < -1e-3))
    };
    let gap = |a: XY, b: XY| (a[0] - b[0]).hypot(a[1] - b[1]);
    let least = pitch.min(gap(out[0][0], out[1][0])).min(gap(*out[0].last()?, *out[1].last()?));
    (!out.iter().any(sharp) && apart(&out[0], &out[1]) >= least - 2e-6).then_some(out)
}

/// The other half's name: `D+` and `D-`, `USB_P` and `USB_N`, with or without a number after it.
pub fn partner(net: &str) -> Option<(String, bool)> {
    let end = net.trim_end_matches(|c: char| c.is_ascii_digit());
    let last = end.chars().last()?;
    let (other, positive) = match last {
        '+' => ('-', true),
        '-' => ('+', false),
        'P' => ('N', true),
        'N' => ('P', false),
        _ => return None,
    };
    let stem = &end[..end.len() - last.len_utf8()];
    Some((format!("{stem}{other}{}", &net[end.len()..]), positive))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halves_know_each_other() {
        for (p, n) in [("/USB.D_P", "/USB.D_N"), ("/D+", "/D-"), ("LANE_P0", "LANE_N0"), ("CKP", "CKN")] {
            assert_eq!(partner(p), Some((n.into(), true)));
            assert_eq!(partner(n), Some((p.into(), false)));
        }
        assert_eq!(partner("GND"), None);
        assert_eq!(partner("12"), None);
    }

    #[test]
    fn a_pair_saved_in_nanometres_keeps_its_gap() {
        let nm = |v: f64| (v * 1e6).round();
        // The middle of the second two pads is between two nanometres.
        for from in [[[94.8, 80.2], [95.2, 80.2]], [[94.8, 80.2], [95.200001, 80.2]]] {
            let x = middle(from)[0];
            for pitch in [0.4, 0.3, 0.254, 0.327] {
                for end in [[-4., 4.], [4., 4.], [-3.1234567, 3.1234567], [0., 5.]] {
                    let knee = [x, 82.0000004];
                    let got = traces(from, &[[x, 81.], knee, plus(knee, end, 1.)], None, pitch).unwrap();
                    let saved = got.each_ref().map(|r| r.iter().map(|p| [nm(p[0]), nm(p[1])]).collect::<Vec<_>>());
                    let tails = saved.each_ref().map(|r| &r[r.len() - 2..]);
                    let gap = apart(tails[0], tails[1]);
                    assert!(gap >= pitch * 1e6 - 1e-2 && gap < pitch * 1e6 + 3., "{pitch} {end:?}: {gap}");
                    let least = got.iter().flat_map(|r| r.windows(2)).map(span).fold(f64::MAX, f64::min);
                    assert!(least > 1e-5, "no slivers: {got:?}");
                }
            }
        }
    }

    #[test]
    fn a_pair_keeps_its_gap_round_corners() {
        let from = [[0., 0.5], [0., -0.5]];
        let to = [[10.5, 8.], [9.5, 8.]];
        // Turning left, so the positive one is outside at one end and inside at the other.
        let got = traces(from, &[[0.6, 0.], [7., 0.], [10., 3.], [10., 7.4]], None, 0.3).unwrap();
        assert!((0. ..3e-6).contains(&(apart(&got[0], &got[1]) - 0.3 + 1e-9)));
        assert_eq!((got[0][0], got[1][0]), (from[0], from[1]));
        // Pads the wrong way round cannot be joined on one layer.
        let line = [[0.6, 0.], [7., 0.], [10., 3.], [10., 7.4]];
        let right = traces(from, &line, Some([to[1], to[0]]), 0.3);
        let wrong = traces(from, &line, Some(to), 0.3);
        assert!(right.is_some() && wrong.is_none(), "{right:?} {wrong:?}");
        assert!(traces(from, &[[0.6, 0.], [3., 0.], [1., 0.]], None, 0.3).is_none(), "no turning back");
    }
}
