//! Dragging a track or a via with everything on it: the run of tracks from one joint to the next
//! is bent anew at 45 degrees, as KiCad's `PNS::DRAGGER` does it, and what is in the way is pushed
//! aside or stops it, by how tracks are drawn.
use super::arc_drag::{Bend, Bent, Stretch, stretches};
use super::board_edits::Batch;
use super::drag_shapes::{self, nm, plain};
use super::exposed;
use super::routing::place;
use super::*;
use crate::editors::sexpr::Sexpr;
use crate::editors::tools::{Pushed, Span, Way, elbow45};
use std::collections::{HashMap, HashSet};

/// Reads the copper of a net the way dragging does.
#[path = "loops.rs"]
mod loops;
#[path = "block_drag.rs"]
mod block;

type At = (i64, i64);
fn key(p: XY) -> At {
    ((p[0] * 1e6).round() as i64, (p[1] * 1e6).round() as i64)
}
fn away(a: XY, b: XY) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}
fn on_run(p: XY, run: &[XY]) -> bool {
    run.iter().any(|q| key(*q) == key(p)) || inside(p, run[0], run[1])
}
fn on_via(p: XY, at: XY, size: f64) -> bool {
    away(p, at) < size / 2. - 1e-6
}
fn nearest(p: XY, a: XY, b: XY) -> XY {
    let u = [b[0] - a[0], b[1] - a[1]];
    let t = ((p[0] - a[0]) * u[0] + (p[1] - a[1]) * u[1]) / (u[0] * u[0] + u[1] * u[1]).max(1e-18);
    [a[0] + t.clamp(0., 1.) * u[0], a[1] + t.clamp(0., 1.) * u[1]]
}
fn inside(p: XY, a: XY, b: XY) -> bool {
    let (u, w) = ([b[0] - a[0], b[1] - a[1]], [p[0] - a[0], p[1] - a[1]]);
    let long = u[0].hypot(u[1]);
    let along = (u[0] * w[0] + u[1] * w[1]) / long.max(1e-9);
    ((u[0] * w[1] - u[1] * w[0]) / long.max(1e-9)).abs() < 2e-6 && along > 2e-6 && along < long - 2e-6
}

fn between(a: [XY; 2], b: [XY; 2]) -> f64 {
    let side = |p: XY, s: [XY; 2]| (s[1][0] - s[0][0]) * (p[1] - s[0][1]) - (s[1][1] - s[0][1]) * (p[0] - s[0][0]);
    let cross = |a: [XY; 2], b: [XY; 2]| side(a[0], b) * side(a[1], b) < 0.;
    if cross(a, b) && cross(b, a) {
        return 0.;
    }
    let ends = a.iter().map(|p| away(*p, nearest(*p, b[0], b[1]))).chain(b.iter().map(|p| away(*p, nearest(*p, a[0], a[1]))));
    ends.fold(f64::MAX, f64::min)
}

/// A straight piece of a track. One track is several where others end on its middle.
#[derive(Clone, Copy, Debug)]
struct Piece {
    id: u64,
    ends: [XY; 2],
    width: f64,
}
/// A track of a net as it is on the board; a curved one has a middle.
struct Strip {
    id: u64,
    layer: String,
    ends: [XY; 2],
    mid: Option<XY>,
    width: f64,
}
/// The copper of one net, read once: its tracks, and where its pads and vias are.
struct NetCopper {
    name: String,
    tracks: Vec<Strip>,
    lands: Vec<Land>,
}
/// A pad or via: its middle, the box around it and the layers it is on, empty for all.
struct Land {
    at: XY,
    area: [i64; 4],
    layers: Vec<String>,
}
impl Land {
    fn holds(&self, (x, y): At) -> bool {
        let l = self.area;
        (l[0]..=l[2]).contains(&x) && (l[1]..=l[3]).contains(&y)
    }
}
/// Which pads and vias are about a place, by squares of 1 mm. A large net has thousands of them and of tracks.
struct Nearby {
    count: usize,
    squares: HashMap<At, Vec<usize>>,
    /// Those that take up many squares.
    large: Vec<usize>,
}
impl Nearby {
    fn squares(area: [i64; 4]) -> (usize, impl Iterator<Item = At>) {
        let [x, y, r, b] = area.map(|v| v.div_euclid(1_000_000));
        ((r - x + 1).max(0) as usize * (b - y + 1).max(0) as usize, (x..=r).flat_map(move |x| (y..=b).map(move |y| (x, y))))
    }
    fn new(lands: &[Land]) -> Self {
        let mut out = Self { count: lands.len(), squares: HashMap::new(), large: vec![] };
        for (i, l) in lands.iter().enumerate() {
            let (many, squares) = Self::squares(l.area);
            if many > 64 {
                out.large.push(i);
            } else {
                squares.for_each(|s| out.squares.entry(s).or_default().push(i));
            }
        }
        out
    }
    /// All that may reach into this area, and some beside it.
    fn about(&self, area: [i64; 4]) -> Vec<usize> {
        let (many, squares) = Self::squares(area);
        if many > self.count {
            return (0..self.count).collect();
        }
        let mut out = self.large.clone();
        squares.filter_map(|s| self.squares.get(&s)).for_each(|l| out.extend(l));
        out.sort_unstable();
        out.dedup();
        out
    }
}
impl NetCopper {
    /// The straight pieces of a net on one layer, and where a run ends because something else is there.
    fn pieces(&self, layer: &str) -> (Vec<Piece>, HashSet<At>) {
        let (mut tracks, mut stops, mut ends) = (vec![], HashSet::new(), vec![]);
        for l in &self.lands {
            stops.insert(key(l.at));
            ends.push(l.at);
        }
        for t in self.tracks.iter().filter(|t| t.layer == layer) {
            let [a, b] = t.ends;
            ends.extend([a, b]);
            if t.mid.is_none() && key(a) != key(b) {
                tracks.push(Piece { id: t.id, ends: [a, b], width: t.width });
            } else {
                stops.extend([key(a), key(b)]);
            }
        }
        // An end anywhere on a pad or via holds on to it, not only in its middle.
        let nearby = Nearby::new(&self.lands);
        let on_land = |p: At| nearby.about([p.0, p.1, p.0, p.1]).into_iter().any(|l| self.lands[l].holds(p));
        stops.extend(tracks.iter().flat_map(|t| t.ends).map(key).filter(|p| !stops.contains(p) && on_land(*p)).collect::<Vec<_>>());
        let mut touched: Vec<Vec<usize>> = vec![vec![]; self.lands.len()];
        for (i, t) in tracks.iter().enumerate() {
            let ([a, b], w) = (t.ends.map(key), (t.width * 5e5) as i64);
            let area = [a.0.min(b.0) - w, a.1.min(b.1) - w, a.0.max(b.0) + w, a.1.max(b.1) + w];
            for l in nearby.about(area) {
                let land = self.lands[l].area;
                if area[0] < land[2] && area[2] > land[0] && area[1] < land[3] && area[3] > land[1] {
                    touched[l].push(i);
                }
            }
        }
        // A pad that no track ends on hangs on one that passes over its edge: that stays there.
        for (l, near) in self.lands.iter().zip(touched).filter(|(l, _)| l.layers.is_empty() || l.layers.iter().any(|n| n == layer)) {
            let near: Vec<&Piece> = near.into_iter().map(|t| &tracks[t]).collect();
            if near.iter().any(|t| t.ends.iter().any(|p| l.holds(key(*p)))) {
                continue;
            }
            for t in near {
                let p = nm(nearest(l.at, t.ends[0], t.ends[1]));
                let (x, y) = key(p);
                let off = [x.clamp(l.area[0], l.area[2]) - x, y.clamp(l.area[1], l.area[3]) - y].map(|v| v as f64 / 1e6);
                if off[0].hypot(off[1]) < t.width / 2. {
                    stops.insert(key(p));
                    ends.push(p);
                }
            }
        }
        let out = split(tracks, ends, &mut stops);
        (out, stops)
    }
    fn held(&self, p: XY) -> bool {
        self.lands.iter().any(|l| l.holds(key(p)))
    }
}
/// Tracks one after another without a branch.
#[derive(Clone, Debug, PartialEq)]
struct Run {
    net: String,
    layer: String,
    width: f64,
    points: Vec<XY>,
    /// The tracks it is made of, and what of them is not part of it.
    from: Vec<u64>,
    rest: Vec<(u64, [XY; 2])>,
    /// A curved track that stays, and which way its end points. New straight ones lead on from there.
    /// One that is itself in `from` lies on the via as a whole and moves with it.
    curve: Option<(u64, XY)>,
    /// It lies on the via as a whole, but its start holds on to a track that stays: so does that.
    holds: bool,
}
/// How far off a track is, itself, its net and layer, and which piece of those that is.
type Taken = (f64, u64, (String, String), usize, [XY; 2]);
#[derive(Clone, Debug, PartialEq)]
enum Grip {
    Segment(usize),
    Corner(usize),
    /// The same at any angle.
    Free(usize),
    /// A segment of each run. They keep their distance to that of the first one.
    Many(Vec<usize>),
    /// The open last points of the runs. The first one follows the cursor.
    Ends,
    /// A curved track, and the straight ones that it runs on into.
    Arc { bend: Bend, id: u64, on: [Option<u64>; 2] },
    Via { id: u64, at: XY, span: Span, through: bool },
    /// Where tracks meet without a pad or via: all that end within this width come along.
    Joint { at: XY, size: f64 },
    /// Footprints, vias and tracks together.
    Block(block::Block),
}
/// What a drag has hold of.
#[derive(Clone, Debug, PartialEq)]
pub struct Held {
    net: String,
    runs: Vec<Run>,
    grip: Grip,
    /// The tracks and the via themselves, which are out of their own way.
    own: Vec<String>,
    /// The clearance that the class of each net asks for, when several move.
    gaps: HashMap<String, f64>,
    /// At any angle.
    free: bool,
    /// A via that moves with the others above and below it.
    pub(super) stack: bool,
}
/// How things lie with the cursor somewhere.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dragged {
    /// Where the cursor is, and where that brings what is dragged.
    pub aim: XY,
    pub to: XY,
    /// Layer, width and points of each run.
    pub runs: Vec<(String, f64, Vec<XY>)>,
    /// Vias that move, and their sizes.
    pub vias: Vec<(XY, f64)>,
    pub clear: bool,
    pub pushed: Vec<Pushed>,
    /// It goes round something.
    pub round: bool,
    /// Blood's router worked it out and is to write it.
    pub routed: bool,
}

/// The tracks in pieces, from one place where something is joined to the next. An end that is only
/// somewhere on the copper of a track holds on to it too: at the nearest point of its middle line.
fn split(tracks: Vec<Piece>, mut ends: Vec<XY>, stops: &mut HashSet<At>) -> Vec<Piece> {
    ends.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut joined: HashMap<At, Vec<At>> = HashMap::new();
    for [a, b] in tracks.iter().map(|t| t.ends.map(key)) {
        joined.entry(a).or_default().push(b);
        joined.entry(b).or_default().push(a);
    }
    let mut out = vec![];
    for t in tracks {
        let ([a, b], half) = (t.ends, t.width / 2.);
        let low = ends.partition_point(|p| p[0] < a[0].min(b[0]) - half - 1e-5);
        let mut on = vec![];
        for &p in ends[low..].iter().take_while(|p| p[0] <= a[0].max(b[0]) + half + 1e-5) {
            let here = key(p);
            if here == key(a) || here == key(b) {
                continue;
            }
            if inside(p, a, b) {
                on.push(p);
                continue;
            }
            // The far end of a short track that is joined to this one's end anyway.
            let next = joined.get(&here).is_some_and(|far| far.contains(&key(a)) || far.contains(&key(b)));
            let q = nearest(p, a, b);
            if next || away(p, q) > half - 1e-6 {
                continue;
            }
            stops.insert(here);
            on.push(nm(q));
        }
        stops.extend(on.iter().map(|p| key(*p)));
        on.retain(|p| ![key(a), key(b)].contains(&key(*p)));
        on.sort_by(|p, q| away(*p, a).total_cmp(&away(*q, a)));
        on.dedup_by(|p, q| key(*p) == key(*q));
        on.insert(0, a);
        on.push(b);
        out.extend(on.windows(2).map(|w| Piece { ends: [w[0], w[1]], ..t }));
    }
    out
}

/// A straight track with all that a curved one has but its middle.
fn straight(mut arc: Sexpr) -> Sexpr {
    if let Sexpr::List(items) = &mut arc {
        items[0] = crate::editors::sexpr::atom("segment");
        items.retain(|i| i.key() != "mid");
    }
    arc
}

/// Which way a curve through three points goes on at the last one: the chords' turn once more.
fn onward([a, m, b]: [XY; 3]) -> XY {
    let way = |p: XY, q: XY| (q[1] - p[1]).atan2(q[0] - p[0]);
    // The angle at the end between chord and tangent is that at the start between the two chords.
    let (sin, cos) = (way(a, b) + way(m, b) - way(a, m)).sin_cos();
    [cos, sin]
}

/// Whether nothing is in the way but what is dragged itself.
fn only_own(held: &Held, found: &Value) -> R<bool> {
    Ok(found.as_array().ok_or("Invalid Blood reply")?.iter().all(|h| h["uuid"].as_str().is_some_and(|u| held.own.iter().any(|o| o == u))))
}

/// The runs in sets that have tracks in common, which are written together.
fn shared(runs: &[Run]) -> Vec<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = vec![];
    for (k, run) in runs.iter().enumerate() {
        let (with, mut apart): (Vec<_>, Vec<_>) = out.into_iter().partition(|s: &Vec<usize>| s.iter().any(|j| runs[*j].from.iter().any(|id| run.from.contains(id))));
        apart.push(with.into_iter().flatten().chain([k]).collect());
        out = apart;
    }
    out
}

/// The run that `from` is on, and which of its segments that is.
fn run(pieces: &[Piece], stops: &HashSet<At>, from: usize) -> (Vec<XY>, Vec<usize>, usize) {
    let mut on: HashMap<At, Vec<usize>> = HashMap::new();
    for (i, p) in pieces.iter().enumerate() {
        p.ends.iter().for_each(|e| on.entry(key(*e)).or_default().push(i));
    }
    let (mut points, mut all, mut place) = (pieces[from].ends.to_vec(), vec![from], 0);
    for back in [true, false] {
        loop {
            let end: XY = if back { points[0] } else { points[points.len() - 1] };
            let here = &on[&key(end)];
            if stops.contains(&key(end)) || here.len() != 2 {
                break;
            }
            let last = if back { all[0] } else { all[all.len() - 1] };
            let next = if here[0] == last { here[1] } else { here[0] };
            if all.contains(&next) || (pieces[next].width - pieces[from].width).abs() > 1e-6 {
                break;
            }
            let [a, b] = pieces[next].ends;
            let far = if key(a) == key(end) { b } else { a };
            if back {
                points.insert(0, far);
                all.insert(0, next);
                place += 1;
            } else {
                points.push(far);
                all.push(next);
            }
        }
    }
    (points, all, place)
}

impl Run {
    /// The curved track that moves with the via it lies on.
    fn along(&self) -> Option<u64> {
        self.curve.map(|c| c.0).filter(|id| self.from.contains(id))
    }
}
/// Whether `new` comes at least as near to `to` as `old` did.
fn nearer(old: &[XY], new: &[XY], to: XY) -> bool {
    let far = |line: &[XY]| line.windows(2).map(|w| away(to, nearest(to, w[0], w[1]))).fold(f64::MAX, f64::min);
    far(new) <= far(old) + 1e-6
}

impl Held {
    /// What was taken hold of.
    pub(super) fn seed(&self) -> &str {
        self.own.last().map_or("", String::as_str)
    }
    /// The tracks whose old copper is out of the way when several move at once.
    fn going(&self) -> &[String] {
        if self.runs.len() > 1 && matches!(self.grip, Grip::Many(_) | Grip::Ends) { &self.own } else { &[] }
    }
    /// Where the segment of run `k` goes when that of the first run goes to `to`.
    fn target(&self, k: usize, to: XY) -> XY {
        let Grip::Many(at) = &self.grip else { return to };
        let ([a, b], p) = ([0, 1].map(|e| self.runs[0].points[at[0] + e]), self.runs[k].points[at[k]]);
        let long = away(a, b).max(1e-9);
        let across = [(a[1] - b[1]) / long, (b[0] - a[0]) / long];
        let far = (p[0] - a[0]) * across[0] + (p[1] - a[1]) * across[1];
        nm([to[0] + far * across[0], to[1] + far * across[1]])
    }
    /// Whether the tracks that move together stay clear of each other. The board only has them
    /// where they were. Two that were closer than their classes ask for may stay as close.
    fn apart(&self, lines: &[Vec<XY>]) -> bool {
        let gap = |i: usize, j: usize, a: &[XY], b: &[XY]| {
            let far = a.windows(2).flat_map(|p| b.windows(2).map(move |q| between([p[0], p[1]], [q[0], q[1]])));
            far.fold(f64::MAX, f64::min) - (self.runs[i].width + self.runs[j].width) / 2.
        };
        (0..self.runs.len()).all(|i| {
            (0..i).all(|j| {
                let (r, s) = (&self.runs[i], &self.runs[j]);
                if r.net == s.net || r.layer != s.layer {
                    return true;
                }
                let least = [r, s].iter().filter_map(|r| self.gaps.get(&r.net)).copied().fold(0., f64::max);
                let now = gap(i, j, &lines[i], &lines[j]);
                now > least - 2e-6 || now > gap(i, j, &r.points, &s.points) - 2e-6
            })
        })
    }
    /// How far each of several tracks goes straight on from where its slopes begin, before it turns.
    /// Turning side by side they would come closer: the one behind turns later than the one ahead.
    fn waits(&self, to: XY) -> Vec<[f64; 2]> {
        let mut out = vec![[0.; 2]; self.runs.len()];
        let Grip::Many(at) = &self.grip else { return out };
        let ends = |k: usize| [0, 1].map(|e| self.runs[k].points[at[k] + e]);
        let [a, b] = ends(0);
        let long = away(a, b).max(1e-9);
        let way = [(b[0] - a[0]) / long, (b[1] - a[1]) / long];
        let side = ((to[1] - a[1]) * way[0] - (to[0] - a[0]) * way[1]).signum();
        // How far ahead a point is, the way they are dragged.
        let ahead = |p: XY| side * ((p[1] - a[1]) * way[0] - (p[0] - a[0]) * way[1]);
        let along = |p: XY| (p[0] - a[0]) * way[0] + (p[1] - a[1]) * way[1];
        let mut order: Vec<usize> = (0..out.len()).collect();
        order.sort_by(|&i, &j| ahead(ends(j)[0]).total_cmp(&ahead(ends(i)[0])));
        for end in [0, 1] {
            // Those before: where their slope begins, ahead and along, and their number.
            let mut done: Vec<(f64, f64, usize)> = vec![];
            for &k in &order {
                let (run, [p, q]) = (&self.runs[k], ends(k));
                let e = if along(q) > along(p) { end } else { 1 - end };
                let Some(own) = drag_shapes::slope_from(&run.points, at[k], e).filter(|o| ahead(*o) < ahead(self.target(k, to))) else { continue };
                let (far, from) = (ahead(own), if end == 0 { along(own) } else { -along(own) });
                let turn = done.iter().filter(|d| self.runs[d.2].layer == run.layer).fold(from, |turn, &(f, t, j)| {
                    let gap = [run, &self.runs[j]].iter().filter_map(|r| self.gaps.get(&r.net)).copied().fold(0., f64::max);
                    // As far apart as they are now, unless that is more than they need.
                    let need = (ahead(ends(j)[0]) - ahead(p)).min(((self.runs[j].width + run.width) / 2. + gap).max(3. * run.width));
                    turn.max(t + 2f64.sqrt() * need - (f - far))
                });
                if turn - from > 5e-6 {
                    out[k][e] = turn - from + 1e-6;
                }
                done.push((far, turn, k));
            }
        }
        out
    }
    /// The runs with the cursor at `to`.
    fn laid(&self, to: XY) -> Vec<Vec<XY>> {
        if let Grip::Ends = self.grip {
            let lines: Vec<&[XY]> = self.runs.iter().map(|r| &r.points[..]).collect();
            let width = self.runs[0].width;
            let lines = [width, 0.].map(|short| drag_shapes::ends(&lines, to, width / 4., short));
            // After a small step the others may run into the bit that is too short to follow.
            let [plainly, turned] = lines;
            return if !self.apart(&plainly) && self.apart(&turned) { turned } else { plainly };
        }
        let lines = self.laid_later(to, &vec![[0.; 2]; self.runs.len()]);
        if !matches!(self.grip, Grip::Many(_)) || self.apart(&lines) {
            return lines;
        }
        self.laid_later(to, &self.waits(to))
    }
    /// A run whose last point goes to `end`.
    fn led(&self, r: &Run, end: XY) -> Vec<XY> {
        let last = r.points.len() - 1;
        if let Some((_, ahead)) = r.curve {
            let from = r.points[0];
            if self.free || away(from, end) < 2e-6 {
                return vec![from, end];
            }
            // Straight or slanted first, as goes on best from the curve.
            let turn = |l: &[XY]| ((l[1][0] - l[0][0]) * ahead[0] + (l[1][1] - l[0][1]) * ahead[1]) / away(l[0], l[1]).max(1e-9);
            let [a, b] = [true, false].map(|first| plain([from].into_iter().chain(elbow45(from, end, first))));
            return if turn(&a) >= turn(&b) { a } else { b };
        }
        if self.free { drag_shapes::free(&r.points, last, end) } else { drag_shapes::corner(&r.points, last, end, 0.) }
    }
    fn laid_later(&self, to: XY, waits: &[[f64; 2]]) -> Vec<Vec<XY>> {
        let lay = |(k, r): (usize, &Run)| match &self.grip {
            Grip::Ends => r.points.clone(),
            Grip::Many(at) => drag_shapes::segment_later(&r.points, at[k], self.target(k, to), 0., waits[k]),
            Grip::Free(i) => drag_shapes::free(&r.points, *i, to),
            Grip::Block(b) => b.lay(k, r, to, |r, end| self.led(r, end)),
            Grip::Arc { bend, .. } => bend.line(bend.through(to)),
            Grip::Segment(i) => drag_shapes::segment(&r.points, *i, to, r.width / 2.),
            Grip::Corner(i) => drag_shapes::corner(&r.points, *i, to, r.width / 2.),
            // A track that ends beside the middle of the via still does so after.
            Grip::Via { at, span: Span { size, .. }, .. } | Grip::Joint { at, size } => {
                let along = |p: XY| nm([to[0] + p[0] - at[0], to[1] + p[1] - at[1]]);
                if !r.holds && (r.curve.is_none() || r.along().is_some()) && r.points.iter().all(|p| on_via(*p, *at, *size)) {
                    return r.points.iter().map(|p| along(*p)).collect();
                }
                self.led(r, along(r.points[r.points.len() - 1]))
            }
        };
        self.runs.iter().enumerate().map(lay).collect()
    }
}

impl Doc {
    fn on_net(&self, net: &str, kinds: &[u32]) -> R<Vec<(u64, Raw)>> {
        let mut out = vec![];
        for (t, &id) in self.items.iter().zip(&self.ids) {
            if kinds.contains(&t.kind) && self.text_at(t.net_off, t.net_len)? == net {
                out.push((id, *t));
            }
        }
        Ok(out)
    }
    /// The pads that are on the last copper layer.
    fn pads_on_last(&self) -> R<Option<HashSet<(u64, u64)>>> {
        let Some(last) = self.layers.iter().rfind(|l| l.copper).map(|l| [l.id]) else { return Ok(None) };
        let pads = || self.items.iter().filter(|t| t.kind == KB_ITEM_PAD);
        let Some(area) = pads().map(|t| [t.x0, t.y0, t.x1, t.y1]).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]) else { return Ok(None) };
        let (x, y) = ((area[0] + area[2]) / 2, (area[1] + area[3]) / 2);
        let reach = (area[2] - area[0]) + (area[3] - area[1]);
        let hits = read(1 << 16, |p, n, want| unsafe { api().kb_hit_test(self.h, x, y, reach, last.as_ptr(), 1, p, n, want) })?;
        Ok(Some(hits.into_iter().map(|i| self.items[i as usize]).filter(|t| t.kind == KB_ITEM_PAD).map(|t| (t.uuid_hi, t.uuid_lo)).collect()))
    }
    /// All tracks, pads and vias of a net.
    fn copper_of(&self, net: &str) -> R<NetCopper> {
        let all = self.on_net(net, &[KB_ITEM_TRACK, KB_ITEM_VIA, KB_ITEM_PAD])?;
        // Asking for each pad takes about 0.1 ms. Of many the whole last layer is read at once.
        let far = if all.iter().filter(|t| t.1.kind == KB_ITEM_PAD).count() > 100 { self.pads_on_last()? } else { None };
        self.copper_among(net, all, &far)
    }
    fn copper_among(&self, net: &str, all: Vec<(u64, Raw)>, far: &Option<HashSet<(u64, u64)>>) -> R<NetCopper> {
        let mut out = NetCopper { name: net.into(), tracks: vec![], lands: vec![] };
        for (id, t) in all {
            if t.kind != KB_ITEM_TRACK {
                // The engine names only the first layer of a pad. One that is on the last too is on all.
                let on = self.layers.iter().find(|l| t.kind == KB_ITEM_PAD && l.copper && l.id == t.layer);
                let last = self.layers.iter().rfind(|l| l.copper).map(|l| [l.id]).filter(|l| l[0] != t.layer);
                let through = on.is_some() && last.is_some_and(|ids| {
                    if let Some(far) = far {
                        return far.contains(&(t.uuid_hi, t.uuid_lo));
                    }
                    let hits = read(16, |p, n, want| unsafe { api().kb_hit_test(self.h, t.at_x, t.at_y, 1, ids.as_ptr(), 1, p, n, want) });
                    hits.is_ok_and(|hits| hits.iter().any(|i| (self.items[*i as usize].uuid_hi, self.items[*i as usize].uuid_lo) == (t.uuid_hi, t.uuid_lo)))
                });
                let layers = on.filter(|_| !through).map(|l| l.name.clone()).into_iter().collect();
                out.lands.push(Land { at: [mm(t.at_x) as f64, mm(t.at_y) as f64].map(|v| (v * 1e6).round() / 1e6), area: [t.x0, t.y0, t.x1, t.y1], layers });
                continue;
            }
            let n = self.expression(t)?;
            let (Some(a), Some(b), Some(l)) = (n.xy("start"), n.xy("end"), exposed::copper(&n)) else { continue };
            let width = n.get("width").and_then(|w| w.num(0)).unwrap_or(0.);
            out.tracks.push(Strip { id, layer: l, ends: [a, b], mid: n.xy("mid").filter(|_| n.key() == "arc"), width });
        }
        Ok(out)
    }
    fn run_of(&self, pieces: &[Piece], stops: &HashSet<At>, from: usize, net: &str, layer: &str) -> (Run, usize) {
        let (points, all, place) = run(pieces, stops, from);
        let mut from: Vec<u64> = all.iter().map(|i| pieces[*i].id).collect();
        from.sort_unstable();
        from.dedup();
        let rest = pieces.iter().enumerate().filter(|(i, p)| from.contains(&p.id) && !all.contains(i)).map(|(_, p)| (p.id, p.ends)).collect();
        (Run { net: net.into(), layer: layer.into(), width: pieces[all[0]].width, points, from, rest, curve: None, holds: false }, place)
    }

    /// The tracks on one layer that end within `size` about `here`, each led up to its other end.
    fn fan(&self, copper: &NetCopper, layer: &str, here: XY, size: f64) -> R<Vec<Run>> {
        let net = copper.name.as_str();
        let mut runs = vec![];
        let lands = |p: XY| on_via(p, here, size);
        for t in copper.tracks.iter().filter(|t| t.layer == layer) {
            let ([a, b], Some(m)) = (t.ends, t.mid) else { continue };
            let on: Vec<[XY; 3]> = [[b, m, a], [a, m, b]].into_iter().filter(|l| lands(l[2])).collect();
            match on[..] {
                [] => {}
                [line] => {
                    let p = line[2];
                    runs.push(Run { net: net.into(), layer: layer.into(), width: t.width, points: vec![p, p], from: vec![], rest: vec![], curve: Some((t.id, onward(line))), holds: false });
                }
                [line, _] if lands(m) => {
                    runs.push(Run { net: net.into(), layer: layer.into(), width: t.width, points: vec![a, b], from: vec![t.id], rest: vec![], curve: Some((t.id, onward(line))), holds: false });
                }
                _ => return Err("A curved track leaves this place and comes back to it".into()),
            }
        }
        // Nothing on this layer comes near.
        let near = |t: &Strip| t.layer == layer && t.mid.is_none() && away(here, nearest(here, t.ends[0], t.ends[1])) < (size + t.width) / 2.;
        if !copper.tracks.iter().any(near) {
            return Ok(runs);
        }
        let (pieces, stops) = copper.pieces(layer);
        for i in (0..pieces.len()).filter(|i| pieces[*i].ends.iter().any(|e| lands(*e))) {
            let (mut run, _) = self.run_of(&pieces, &stops, i, net, layer);
            if lands(run.points[0]) && lands(run.points[run.points.len() - 1]) && !run.points.iter().all(|p| lands(*p)) {
                return Err("A track leaves this place and comes back to it".into());
            }
            if lands(run.points[0]) {
                run.points.reverse();
            }
            if run.points.iter().all(|p| lands(*p)) {
                // Another track that ends over one of its ends, and not on the via, does not come along.
                let stays = |p: XY| {
                    copper.tracks.iter().any(|t| {
                        t.layer == layer && !run.from.contains(&t.id) && !t.ends.iter().any(|e| lands(*e)) && t.ends.iter().any(|e| away(*e, p) < (t.width + run.width) / 2. - 1e-6)
                    })
                };
                if run.points.last().is_some_and(|p| stays(*p)) && !stays(run.points[0]) {
                    run.points.reverse();
                }
                run.holds = stays(run.points[0]);
            }
            if !runs.contains(&run) {
                runs.push(run);
            }
        }
        Ok(runs)
    }
    /// What moves with the place where tracks meet at `here`. `None` where a pad or via holds them.
    fn joint_at(&self, net: &NetCopper, layer: &str, here: XY, size: f64) -> R<Option<Vec<Run>>> {
        if net.held(here) {
            return Ok(None);
        }
        let runs = self.fan(net, layer, here, size)?;
        Ok((runs.len() > 1).then_some(runs))
    }

    /// The track of a differential pair's other half that runs beside this stretch. As in KiCad they
    /// are dragged together, whichever of them is taken hold of.
    fn other_half(&self, net: &str, layer: &str, [a, b]: [XY; 2], width: f64) -> R<Option<u64>> {
        let Some((mate, _)) = crate::editors::pair::partner(net) else { return Ok(None) };
        let copper = self.copper_of(&mate)?;
        let long = away(a, b).max(1e-9);
        let way = [(b[0] - a[0]) / long, (b[1] - a[1]) / long];
        let along = |p: XY| (p[0] - a[0]) * way[0] + (p[1] - a[1]) * way[1];
        let across = |p: XY| (p[0] - a[0]) * way[1] - (p[1] - a[1]) * way[0];
        let mut best: Option<(f64, u64)> = None;
        for t in copper.tracks.iter().filter(|t| t.layer == layer && t.mid.is_none()) {
            let [from, to] = t.ends.map(along);
            let shared = from.max(to).min(long) - from.min(to).max(0.);
            let [far, other] = t.ends.map(across);
            let gap = far.abs() - (width + t.width) / 2.;
            // Farther apart than this they are no pair here, only on their way to their pads.
            if shared > 0.01 && (far - other).abs() < 1e-3 * away(t.ends[0], t.ends[1]) && gap > 0. && gap < 3. * width && best.is_none_or(|b| gap < b.0) {
                best = Some((gap, t.id));
            }
        }
        Ok(best.map(|b| b.1))
    }

    /// Take hold of a track, a via or several tracks at `at`. `None` for what is not dragged this way.
    pub(super) fn hold_track(&mut self, ids: &[u64], at: XY, free: bool, alone: bool) -> R<Option<Held>> {
        // Nothing is joined to a text of a footprint, and tracks held with one go as a block.
        if ids.iter().any(|id| pieces::is_piece(*id)) {
            return Ok(None);
        }
        if ids.len() > 1 && let Some(via) = self.stack_grip(ids, at)? {
            return self.hold_track(&[via], at, free, alone);
        }
        // A tuning pattern goes as it is, as in KiCad.
        if !self.whole_tunings(ids)?.is_empty() {
            return Ok(None);
        }
        let [id] = ids[..] else { return if free { Ok(None) } else { self.hold_tracks(ids, at) } };
        let t = self.get(id)?;
        let n = self.expression(t)?;
        let net = self.text_at(t.net_off, t.net_len)?.to_owned();
        let held = match (t.kind, n.key()) {
            (KB_ITEM_TRACK, "segment") => {
                let layer = exposed::copper(&n).unwrap_or_default();
                let copper = self.copper_of(&net)?;
                let (pieces, stops) = copper.pieces(&layer);
                let far = |p: &Piece| away(at, nearest(at, p.ends[0], p.ends[1]));
                let own = pieces.iter().enumerate().filter(|(_, p)| p.id == id).min_by(|a, b| far(a.1).total_cmp(&far(b.1)));
                let Some((from, _)) = own else { return Ok(None) };
                let (run, i) = self.run_of(&pieces, &stops, from, &net, &layer);
                let last = run.points.len() - 1;
                // An end that holds on to something stays there.
                let loose = |c: usize| {
                    let p = key(run.points[c]);
                    c > 0 && c < last || !stops.contains(&p) && pieces.iter().filter(|q| q.ends.iter().any(|e| key(*e) == p)).count() == 1
                };
                let near = if away(at, run.points[i]) < away(at, run.points[i + 1]) { i } else { i + 1 };
                // At any angle there is always an end to take: the nearer one, if it is not held.
                let at_end = away(at, run.points[near]) < run.width / 2.;
                let ends = if free { vec![near, 2 * i + 1 - near] } else if at_end { vec![near] } else { vec![] };
                let mut taken = None;
                for c in ends {
                    if loose(c) {
                        taken = Some((if free { Grip::Free(c) } else { Grip::Corner(c) }, None));
                    } else if let Some(all) = self.joint_at(&copper, &layer, run.points[c], run.width)? {
                        taken = Some((Grip::Joint { at: run.points[c], size: run.width }, Some(all)));
                    }
                    if taken.is_some() {
                        break;
                    }
                }
                if free && taken.is_none() {
                    return Err("Pads or vias hold both ends of this track, so it has no corner to drag".into());
                }
                if taken.is_none() && !alone && let Some(mate) = self.other_half(&copper.name, &layer, [run.points[i], run.points[i + 1]], run.width)? {
                    return self.hold_tracks(&[id, mate], at);
                }
                let (grip, all) = taken.unwrap_or((Grip::Segment(i), None));
                let runs = all.unwrap_or_else(|| vec![run]);
                Held { net, runs, grip, own: vec![], gaps: HashMap::new(), free, stack: false }
            }
            (KB_ITEM_TRACK, "arc") => {
                let layer = exposed::copper(&n).unwrap_or_default();
                let (Some(a), Some(m), Some(b), Some(width)) = (n.xy("start"), n.xy("mid"), n.xy("end"), n.get("width").and_then(|w| w.num(0))) else { return Ok(None) };
                // The one straight track that goes on from an end, where nothing else is joined.
                let mut next: [Option<(u64, XY)>; 2] = [None, None];
                let around = self.on_net(&net, &[KB_ITEM_TRACK, KB_ITEM_VIA, KB_ITEM_PAD])?;
                for (k, p) in [a, b].into_iter().enumerate() {
                    let (x, y) = key(p);
                    let mut there = vec![];
                    for (other, t) in &around {
                        if *other == id || !((t.x0..=t.x1).contains(&x) && (t.y0..=t.y1).contains(&y)) {
                            continue;
                        }
                        let n = self.expression(*t)?;
                        if t.kind == KB_ITEM_TRACK && exposed::copper(&n).is_none_or(|l| l != layer) {
                            continue;
                        }
                        let ends = n.xy("start").zip(n.xy("end")).filter(|_| n.key() == "segment" && n.get("width").and_then(|w| w.num(0)).is_some_and(|w| (w - width).abs() < 1e-6));
                        there.push((*other, ends.and_then(|(s, e)| if key(s) == key(p) { Some(e) } else if key(e) == key(p) { Some(s) } else { None })));
                    }
                    if let [(other, Some(far))] = there[..] {
                        next[k] = Some((other, far));
                    }
                }
                let bend = Bend::new([a, m, b], next.map(|n| n.map(|n| n.1)))?;
                let on = [0, 1].map(|k| next[k].filter(|_| bend.on[k].is_some()).map(|n| n.0));
                let run = Run { net: net.clone(), layer, width, points: bend.line(Bent::Arc([a, m, b])), from: on.into_iter().flatten().chain([id]).collect(), rest: vec![], curve: None, holds: false };
                Held { net, runs: vec![run], grip: Grip::Arc { bend, id, on }, own: vec![], gaps: HashMap::new(), free: false, stack: false }
            }
            (KB_ITEM_VIA, "via") => {
                let (Some(here), Some(size), Some(drill)) = (n.xy("at"), n.get("size").and_then(|s| s.num(0)), n.get("drill").and_then(|s| s.num(0))) else { return Ok(None) };
                let ends = n.get("layers").map(|l| [l.arg(0), l.arg(1)]).ok_or("A via without layers")?;
                let through = !["blind", "buried", "micro"].iter().any(|w| n.flag(w));
                let span = Span { ends, size, drill, micro: n.flag("micro"), stack: None };
                let stack = self.in_stack(t, span.micro)?;
                // The router finds the tracks of a stack itself.
                let layers: Vec<String> = self.layers.iter().filter(|l| l.copper && !stack).map(|l| l.name.clone()).collect();
                let mut runs = vec![];
                let copper = self.copper_of(&net)?;
                for layer in layers {
                    runs.extend(self.fan(&copper, &layer, here, size)?);
                }
                Held { net, runs, grip: Grip::Via { id, at: here, span, through }, own: vec![], gaps: HashMap::new(), free, stack }
            }
            _ => return Ok(None),
        };
        let mut held = held;
        let board = self.folder.join(format!("{}.kicad_pcb", self.project));
        self.load_rules(&board, &held.net.clone())?;
        let via = if let Grip::Via { id, .. } = held.grip { Some(id) } else { None };
        for id in held.runs.iter().flat_map(|r| &r.from).copied().chain(via) {
            held.own.push(self.uuid(id)?);
        }
        // Last the one that was taken hold of.
        held.own.push(self.uuid(id)?);
        Ok(Some(held))
    }
    /// Several tracks: that nearest to `at` leads, and those parallel to it keep their distance.
    fn hold_tracks(&mut self, ids: &[u64], at: XY) -> R<Option<Held>> {
        let mut known: HashMap<(String, String), (Vec<Piece>, HashSet<At>)> = HashMap::new();
        let mut found = vec![];
        for &id in ids {
            let t = self.get(id)?;
            let n = self.expression(t)?;
            if t.kind != KB_ITEM_TRACK || n.key() != "segment" {
                return Ok(None);
            }
            let place = (self.text_at(t.net_off, t.net_len)?.to_owned(), exposed::copper(&n).unwrap_or_default());
            if !known.contains_key(&place) {
                known.insert(place.clone(), self.copper_of(&place.0)?.pieces(&place.1));
            }
            let pieces = &known[&place].0;
            let far = |p: &Piece| away(at, nearest(at, p.ends[0], p.ends[1]));
            let own = pieces.iter().enumerate().filter(|(_, p)| p.id == id).min_by(|a, b| far(a.1).total_cmp(&far(b.1)));
            let Some((i, p)) = own else { return Ok(None) };
            found.push((far(p), id, place, i, p.ends));
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        if let Some(runs) = self.loose_ends(&known, &found, at) {
            // One that ends another way stays, and is in the way like any other.
            let held = found.iter().rev().map(|f| f.1).filter(|id| runs.iter().any(|r| r.from.contains(id))).collect();
            return self.held_together(runs, held, Grip::Ends).map(Some);
        }
        let Some([a, b]) = found.first().map(|f| f.4) else { return Ok(None) };
        let way = |a: XY, b: XY| [(b[0] - a[0]) / away(a, b), (b[1] - a[1]) / away(a, b)];
        let lead = way(a, b);
        let (mut runs, mut grips, mut held): (Vec<Run>, Vec<usize>, Vec<u64>) = (vec![], vec![], vec![]);
        for (_, id, place, i, [a, b]) in found {
            let own = way(a, b);
            if (lead[0] * own[1] - lead[1] * own[0]).abs() > 1e-3 {
                continue;
            }
            let (pieces, stops) = &known[&place];
            // Two tracks of one run: it follows the nearer one.
            if runs.iter().any(|r| r.from.contains(&id) && r.points.windows(2).any(|w| on_run(a, w) && on_run(b, w))) {
                held.push(id);
                continue;
            }
            let (run, i) = self.run_of(pieces, stops, i, &place.0, &place.1);
            runs.push(run);
            grips.push(i);
            held.push(id);
        }
        held.reverse();
        self.held_together(runs, held, Grip::Many(grips)).map(Some)
    }
    /// The runs that these tracks end, their open points last, when the nearest one is taken hold of
    /// there. `None` where one of them holds on to something: then they go sideways.
    fn loose_ends(&self, known: &HashMap<(String, String), (Vec<Piece>, HashSet<At>)>, found: &[Taken], at: XY) -> Option<Vec<Run>> {
        let tail = |r: &Run| [r.points[r.points.len() - 2], r.points[r.points.len() - 1]];
        let mut runs: Vec<Run> = vec![];
        for (_, id, place, i, _) in found {
            if runs.iter().any(|r| (&r.net, &r.layer) == (&place.0, &place.1) && r.from.contains(id)) {
                continue;
            }
            let (pieces, stops) = &known[place];
            let (mut run, i) = self.run_of(pieces, stops, *i, &place.0, &place.1);
            let last = run.points.len() - 1;
            let ends = [(i == 0, 0), (i + 1 == last, last)].into_iter().filter(|e| e.0).map(|e| run.points[e.1]);
            let end = ends.min_by(|a, b| away(at, *a).total_cmp(&away(at, *b)))?;
            let open = !stops.contains(&key(end)) && pieces.iter().filter(|p| p.ends.iter().any(|e| key(*e) == key(end))).count() == 1;
            if !open || runs.is_empty() && away(at, end) >= run.width / 2. {
                return None;
            }
            if key(end) == key(run.points[0]) {
                run.points.reverse();
            }
            if runs.first().is_none_or(|f| drag_shapes::end_alike(tail(f), tail(&run))) {
                runs.push(run);
            }
        }
        (runs.len() > 1).then_some(runs)
    }
    fn held_together(&mut self, runs: Vec<Run>, held: Vec<u64>, grip: Grip) -> R<Held> {
        let board = self.folder.join(format!("{}.kicad_pcb", self.project));
        let mut gaps = HashMap::new();
        let nets: std::collections::BTreeSet<String> = runs.iter().map(|r| r.net.clone()).collect();
        for net in nets {
            self.load_rules(&board, &net)?;
            gaps.insert(net, self.rules.clearance());
        }
        let net = runs[0].net.clone();
        let mut own = vec![];
        for id in runs.iter().flat_map(|r| &r.from).copied().chain(held) {
            own.push(self.uuid(id)?);
        }
        Ok(Held { net, runs, grip, own, gaps, free: false, stack: false })
    }
    fn dragged_copper(&mut self, held: &Held, net: &str, lines: &[Vec<XY>], to: XY) -> R<(Vec<Value>, f64)> {
        let mut path = vec![];
        for (run, line) in held.runs.iter().zip(lines).filter(|(r, _)| r.net == net) {
            // What lies on a stretch that was there before has nothing new beside it.
            for leg in line.windows(2).filter(|w| !run.points.windows(2).any(|o| on_run(w[0], o) && on_run(w[1], o))) {
                path.extend(self.legs(leg, run.width, self.mask(&run.layer)?)?);
            }
        }
        let mut drill = 0.;
        if let Grip::Via { span, through, .. } = &held.grip {
            drill = span.drill;
            if *through {
                self.rules.via = None;
                path.push(self.via(to, span.size)?);
            } else {
                self.rules.via = self.sort(span)?;
                path.push(self.via_on(to, span)?);
            }
        }
        Ok((path, drill))
    }
    /// The new copper to push for: of each net, or of each track where several are dragged at once.
    fn pushing(&mut self, held: &Held, lines: &[Vec<XY>], to: XY) -> R<Option<(Vec<(String, Vec<Value>)>, f64)>> {
        if held.runs.len() > 1 && matches!(held.grip, Grip::Many(_) | Grip::Ends) {
            if !held.apart(lines) {
                return Ok(None);
            }
            let mut out: Vec<(String, Vec<Value>)> = vec![];
            // All of them, also what stays: their old copper does not count, and nothing may be pushed there.
            for (run, line) in held.runs.iter().zip(lines) {
                let mask = self.mask(&run.layer)?;
                for line in std::iter::once(plain(line.iter().copied())).chain(run.rest.iter().map(|r| r.1.to_vec())) {
                    let path = self.legs(&line, run.width, mask)?;
                    if !path.is_empty() {
                        out.push((run.net.clone(), path));
                    }
                }
            }
            return Ok((!out.is_empty()).then_some((out, 0.)));
        }
        let mut nets: Vec<String> = held.runs.iter().map(|r| r.net.clone()).chain([held.net.clone()]).collect();
        nets.sort_unstable();
        nets.dedup();
        let (mut out, mut bore) = (vec![], 0.);
        for net in nets {
            let (path, drill) = self.dragged_copper(held, &net, lines, to)?;
            bore = drill;
            if !path.is_empty() {
                out.push((net, path));
            }
        }
        Ok((!out.is_empty()).then_some((out, bore)))
    }
    fn has_room(&mut self, held: &Held, lines: &[Vec<XY>], to: XY) -> R<bool> {
        if held.runs.len() > 1 && matches!(held.grip, Grip::Many(_) | Grip::Ends) && !held.apart(lines) {
            return Ok(false);
        }
        let mut nets: Vec<&str> = held.runs.iter().map(|r| r.net.as_str()).chain([held.net.as_str()]).collect();
        nets.sort_unstable();
        nets.dedup();
        for net in nets {
            let (path, drill) = self.dragged_copper(held, net, lines, to)?;
            if path.is_empty() {
                continue;
            }
            let found = self.ask_route("route.board_hits", net, &path, drill);
            self.rules.via = None;
            if !only_own(held, &found?)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
    fn free_but_for(&mut self, held: &Held, net: &str, path: &[Value]) -> R<bool> {
        only_own(held, &self.ask_route("route.board_hits", net, path, 0.)?)
    }

    /// The lines, led round what they run into: from the corner before it to the corner after it.
    fn around(&mut self, held: &Held, lines: &[Vec<XY>], to: XY) -> R<Option<Vec<Vec<XY>>>> {
        if let Grip::Via { .. } = held.grip {
            // The via itself has to fit; only its tracks can go round.
            let short: Vec<Vec<XY>> = lines.iter().map(|_| vec![]).collect();
            if !self.has_room(held, &short, to)? {
                return Ok(None);
            }
        }
        let mut out = lines.to_vec();
        for (run, line) in held.runs.iter().zip(&mut out).filter(|(r, _)| r.along().is_none()) {
            let mask = self.mask(&run.layer)?;
            let mut hit = vec![];
            for (i, leg) in line.windows(2).enumerate() {
                if run.points.windows(2).any(|o| on_run(leg[0], o) && on_run(leg[1], o)) {
                    continue;
                }
                let path = self.legs(leg, run.width, mask)?;
                if !self.free_but_for(held, &run.net, &path)? {
                    hit.push(i);
                }
            }
            let (Some(&first), Some(&last)) = (hit.first(), hit.last()) else { continue };
            let end = line.len() - 1;
            let mut done = None;
            // The short runs of a curve are left farther out, to where there is room to turn off.
            let curved = matches!(held.grip, Grip::Arc { .. });
            for wide in if curved { vec![0, 1, 2, 4, 8, 16, end] } else { vec![0, 1, 2] } {
                let (s, e) = (first.saturating_sub(wide), (last + 1 + wide).min(end));
                let straight = self.legs(&[line[s], line[e]], run.width, mask)?;
                if let Some(way) = self.walk(&run.net, &straight, 0., None)?.filter(|w| w.last().is_some_and(|l| away(*l, line[e]) < 2e-6)) {
                    let new = plain(line[..=s].iter().copied().chain(way).chain(line[e + 1..].iter().copied()));
                    if !drag_shapes::crosses_itself(&new) {
                        done = Some(new);
                        break;
                    }
                }
                if (s, e) == (0, end) {
                    break;
                }
            }
            let Some(new) = done else { return Ok(None) };
            *line = new;
        }
        // Back where it was is no way round.
        let moved = matches!(held.grip, Grip::Via { .. }) || held.runs.iter().zip(&out).any(|(r, l)| plain(r.points.iter().copied()) != *l);
        // Nor is one that takes it farther from the cursor than it was.
        let moved = moved && (matches!(held.grip, Grip::Via { .. }) || nearer(&held.runs[0].points, &out[0], to));
        Ok(if moved && self.has_room(held, &out, to)? { Some(out) } else { None })
    }

    /// The nearest place to `to` where the via and its tracks have room, and how the tracks run then.
    /// KiCad pushes the via out of what it runs into; this looks around it ring by ring.
    fn room_near(&mut self, held: &Held, to: XY) -> R<Option<(XY, Vec<Vec<XY>>)>> {
        let Grip::Via { at, span, .. } = &held.grip else { return Ok(None) };
        let (step, most) = (span.size / 4., away(*at, to) - 0.005);
        let none: Vec<Vec<XY>> = held.runs.iter().map(|_| vec![]).collect();
        let there = |turn: f64, far: f64| nm([to[0] + far * turn.to_radians().cos(), to[1] + far * turn.to_radians().sin()]);
        let mut tried = 0;
        for ring in 1..=6 {
            // No nearer to the cursor than where it is now is no move.
            let (near, far) = (step * f64::from(ring - 1), step * f64::from(ring));
            if near >= most {
                break;
            }
            let mut found: Vec<(f64, XY)> = vec![];
            for turn in 0..8 {
                // Every other ring looks between the ways of the one before.
                let turn = f64::from(turn) * 45. + if ring % 2 == 0 { 22.5 } else { 0. };
                if !self.has_room(held, &none, there(turn, far))? {
                    continue;
                }
                // Up against what is in the way.
                let (mut short, mut long) = (near, far);
                while long - short > 0.01 {
                    let mid = (short + long) / 2.;
                    if self.has_room(held, &none, there(turn, mid))? { long = mid } else { short = mid }
                }
                if long < most {
                    found.push((long, there(turn, long)));
                }
            }
            found.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (_, spot) in found {
                let lines = held.laid(spot);
                if self.has_room(held, &lines, spot)? {
                    return Ok(Some((spot, lines)));
                }
                if let Some(round) = self.around(held, &lines, spot)? {
                    return Ok(Some((spot, round)));
                }
                tried += 1;
                if tried == 3 {
                    return Ok(None);
                }
            }
        }
        Ok(None)
    }

    /// How it would lie with the cursor at `to`.
    pub(super) fn drag_lead(&mut self, held: &Held, to: XY, way: Way) -> R<Dragged> {
        if held.stack {
            return self.router_lead(held, nm(to), way == Way::Shove);
        }
        if let Grip::Block(block) = &held.grip {
            return self.block_lead(held, block, nm(to), way);
        }
        let mut lines = held.laid(nm(to));
        let via = if let Grip::Via { span, .. } = &held.grip { Some(span.size) } else { None };
        let mut out = Dragged { aim: nm(to), to: nm(to), vias: via.map(|size| (nm(to), size)).into_iter().collect(), clear: true, ..Dragged::default() };
        if way != Way::Free {
            out.clear = self.has_room(held, &lines, out.to)?;
            // Only at 45 degrees.
            let way = if held.free { Way::Walk } else { way };
            if !out.clear && way == Way::Shove && via.is_some() {
                let pushing = self.router_lead(held, out.to, true)?;
                if pushing.clear {
                    return Ok(pushing);
                }
            }
            if !out.clear && way == Way::Shove {
                if let Some((paths, drill)) = self.pushing(held, &lines, out.to)? {
                    let halves: Vec<super::routing::Path> = paths.iter().map(|(n, p)| (n.as_str(), &p[..])).collect();
                    if let Some(pushed) = self.push_aside(&halves, drill, held.going())? {
                        (out.clear, out.pushed) = (true, pushed);
                    }
                }
            }
        }
        // Round what is in the way, or does not give way.
        if !out.clear && let Some(round) = self.around(held, &lines, out.to)? {
            (out.clear, out.round, lines) = (true, true, round);
        }
        // A via goes to the nearest place that has room for it and its tracks.
        if let Some(size) = via.filter(|_| !out.clear) {
            if let Some((spot, found)) = self.room_near(held, out.to)? {
                (out.to, out.vias, out.clear, out.round, lines) = (spot, vec![(spot, size)], true, true, found);
            }
        }
        out.runs = held.runs.iter().zip(lines).map(|(r, l)| (r.layer.clone(), r.width, l)).collect();
        Ok(out)
    }

    /// Write a curved track that goes round something: what is left of the curve, and straight tracks.
    fn lead_round(&mut self, id: u64, on: &[Option<u64>; 2], line: &[Stretch], batch: &mut Batch) -> R<()> {
        let raw = self.get(id)?;
        let arc = self.expression(raw)?;
        let long = |s: &Stretch| if let Stretch::Arc([a, _, b]) = s { away(*a, *b) } else { -1. };
        // The longest curve is still the one that was there, and so are the tracks at both ends.
        let main = (0..line.len()).max_by(|a, b| long(&line[*a]).total_cmp(&long(&line[*b]))).filter(|k| long(&line[*k]) >= 0.);
        let mut ends = on.map(|t| t.map(|t| Ok::<_, String>((t, self.get(t)?))).transpose());
        for (k, one) in line.iter().enumerate() {
            let old = [(0, 0), (1, line.len() - 1)].into_iter().filter(|e| e.1 == k).find_map(|e| ends[e.0].as_mut().ok()?.take());
            let mut n = match (one, old) {
                (Stretch::Straight(_), Some((_, raw))) => self.expression(raw)?,
                (Stretch::Arc(_), old) => {
                    batch.gone.extend(old.map(|o| o.1));
                    arc.clone()
                }
                (Stretch::Straight(_), None) => straight(arc.clone()),
            };
            let kept = matches!((one, old), (Stretch::Straight(_), Some(_))) || main == Some(k);
            if !kept {
                super::placement::renew(&mut n);
                batch.born.extend(board_edits::identity(&n).map(|u| (u.arg(0), id)));
            }
            let points: &[(&str, XY)] = match one {
                Stretch::Straight([a, b]) => &[("start", *a), ("end", *b)],
                Stretch::Arc([a, m, b]) => &[("start", *a), ("mid", *m), ("end", *b)],
            };
            for (key, p) in points {
                n.set(place(key, *p));
            }
            batch.put.push(n);
        }
        for end in ends {
            batch.gone.extend(end?.map(|e| e.1));
        }
        if main.is_none() {
            batch.gone.push(raw);
        }
        Ok(())
    }

    /// Write a curved track with another radius, and what it runs on into.
    fn bend_track(&mut self, bend: &Bend, id: u64, on: &[Option<u64>; 2], bent: Bent, batch: &mut Batch) -> R<()> {
        let Batch { put, gone, born, .. } = batch;
        let raw = self.get(id)?;
        let arc = self.expression(raw)?;
        let ends = match bent {
            Bent::Arc([a, _, b]) => [a, b],
            Bent::Corner(p) => [nm(p); 2],
        };
        if ends.map(key) == bend.ends.map(key) {
            return Ok(());
        }
        for k in [0, 1] {
            let fixed = bend.on[k].unwrap_or(bend.ends[k]);
            let still = key(fixed) != key(ends[k]);
            match on[k] {
                Some(next) => {
                    let raw = self.get(next)?;
                    let mut n = self.expression(raw)?;
                    let end = if n.xy("start").is_some_and(|p| key(p) == key(bend.ends[k])) { "start" } else { "end" };
                    n.set(place(end, ends[k]));
                    if still { put.push(n) } else { gone.push(raw) }
                }
                // What was joined there stays, with a new straight track up to the arc.
                None if still => {
                    let mut n = straight(arc.clone());
                    n.set(place("start", fixed));
                    n.set(place("end", ends[k]));
                    super::placement::renew(&mut n);
                    born.extend(board_edits::identity(&n).map(|u| (u.arg(0), id)));
                    put.push(n);
                }
                None => {}
            }
        }
        match bent {
            Bent::Arc([a, m, b]) => {
                let mut n = arc;
                n.set(place("start", a));
                n.set(place("mid", m));
                n.set(place("end", b));
                put.push(n);
            }
            Bent::Corner(_) => gone.push(raw),
        }
        Ok(())
    }

    /// The tracks of what is held, as they lie then.
    fn write_runs(&self, held: &Held, lead: &Dragged, ids: &[u64], batch: &mut Batch) -> R<()> {
        let Batch { put, gone, born, .. } = batch;
        for (run, line) in held.runs.iter().zip(&lead.runs) {
            let Some(id) = run.along() else { continue };
            let mut n = self.expression(self.get(id)?)?;
            let by = [0, 1].map(|k| line.2[0][k] - run.points[0][k]);
            for end in ["start", "mid", "end"] {
                let p = n.xy(end).ok_or("A curved track without ends")?;
                n.set(place(end, nm([p[0] + by[0], p[1] + by[1]])));
            }
            put.push(n);
        }
        for set in if matches!(held.grip, Grip::Arc { .. }) { vec![] } else { shared(&held.runs) } {
            if held.runs[set[0]].along().is_some() {
                continue;
            }
            let mut from: Vec<u64> = set.iter().flat_map(|k| &held.runs[*k].from).copied().collect();
            from.sort_unstable();
            from.dedup();
            let mut old: Vec<(u64, Sexpr, [XY; 2])> = vec![];
            for id in &from {
                let n = self.expression(self.get(*id)?)?;
                let ends = n.xy("start").zip(n.xy("end")).ok_or("A track without ends")?;
                old.push((*id, n, [ends.0, ends.1]));
            }
            let alike = |a: &[XY; 2], b: &[XY; 2]| [0, 1].map(|k| key(a[k])) == [0, 1].map(|k| key(b[k])) || [0, 1].map(|k| key(a[k])) == [1, 0].map(|k| key(b[k]));
            let mut wanted: Vec<[XY; 2]> = set.iter().flat_map(|k| plain(lead.runs[*k].2.iter().copied()).windows(2).map(|w| [w[0], w[1]]).collect::<Vec<_>>()).collect();
            // What of the tracks belongs to none of the runs stays.
            let mut rest: Vec<[XY; 2]> = vec![];
            for r in set.iter().flat_map(|k| &held.runs[*k].rest).map(|r| r.1) {
                let run = set.iter().any(|k| held.runs[*k].points.windows(2).any(|w| alike(&r, &[w[0], w[1]])));
                if !run && !rest.iter().any(|q| alike(q, &r)) {
                    rest.push(r);
                }
            }
            wanted.extend(rest);
            // What is as it was is left alone.
            old.retain(|o| match wanted.iter().position(|w| alike(w, &o.2)) {
                Some(i) => { wanted.swap_remove(i); false }
                None => true,
            });
            // Which of them the solder mask leaves open, a new piece has from the one that ran nearest.
            let finish: Vec<Sexpr> = old.iter().map(|o| o.1.clone()).collect();
            let named: Vec<(String, u64)> = old.iter().filter_map(|o| Some((board_edits::identity(&o.1)?.arg(0), o.0))).collect();
            let (like, source) = match (old.first(), held.runs[set[0]].curve.map(|c| c.0).or(from.first().copied())) {
                (Some(o), _) => (o.1.clone(), o.0),
                (None, Some(id)) => (straight(self.expression(self.get(id)?)?), id),
                (None, None) => continue,
            };
            // The piece under the cursor stays the track that the person has hold of.
            old.sort_by_key(|o| !ids.contains(&o.0));
            let far = |w: &[XY; 2]| set.iter().map(|k| drag_shapes::off_run(held.target(*k, lead.to), *w)).fold(f64::MAX, f64::min);
            // At a corner two are as near; then the one that is most like what was taken hold of.
            let mid = |w: &[XY; 2]| [(w[0][0] + w[1][0]) / 2., (w[0][1] + w[1][1]) / 2.];
            let kept: Vec<XY> = old.iter().filter(|o| ids.contains(&o.0)).map(|o| mid(&o.2)).collect();
            let unlike = |w: &[XY; 2]| kept.iter().map(|m| away(*m, mid(w))).fold(f64::MAX, f64::min);
            wanted.sort_by(|a, b| if (far(a) - far(b)).abs() > 1e-5 { far(a).total_cmp(&far(b)) } else { unlike(a).total_cmp(&unlike(b)) });
            let mut old = old.into_iter();
            for [a, b] in wanted {
                let nearest = exposed::nearest([a, b], &finish);
                let mut n = match old.next() {
                    Some(o) => o.1,
                    None => {
                        let mut n = like.clone();
                        super::placement::renew(&mut n);
                        let near = nearest.and_then(board_edits::identity).map(|u| u.arg(0));
                        born.extend(board_edits::identity(&n).map(|u| (u.arg(0), named.iter().find(|o| near.as_ref() == Some(&o.0)).map_or(source, |o| o.1))));
                        n
                    }
                };
                n.set(place("start", a));
                n.set(place("end", b));
                if let Some(was) = nearest {
                    exposed::wear(&mut n, was);
                }
                put.push(n);
            }
            for o in old {
                gone.push(self.get(o.0)?);
            }
        }
        Ok(())
    }

    pub(super) fn drag_track(&mut self, actor: &str, ids: &[u64], from: XY, to: XY, way: Way, free: bool, alone: bool) -> R<Vec<u64>> {
        let held = self.hold_track(ids, from, free, alone)?.ok_or("Only tracks and vias are dragged this way")?;
        let lead = self.drag_lead(&held, to, way)?;
        if !lead.clear {
            return Err("There is no room for the track there".into());
        }
        if lead.routed {
            self.router_drag(actor, &held, lead.to, way == Way::Shove)?;
            return Ok(ids.to_vec());
        }
        let mut own_part = Batch::default();
        if let Grip::Arc { bend, id, on } = &held.grip {
            match (bend.through(lead.to), lead.round) {
                (Bent::Arc(arc), true) => self.lead_round(*id, on, &stretches(&lead.runs[0].2, arc), &mut own_part)?,
                (Bent::Corner(p), true) => self.lead_round(*id, on, &stretches(&lead.runs[0].2, [p; 3]), &mut own_part)?,
                (bent, false) => self.bend_track(bend, *id, on, bent, &mut own_part)?,
            }
        }
        self.write_runs(&held, &lead, ids, &mut own_part)?;
        let Batch { mut put, gone, born, .. } = own_part;
        if let Grip::Via { id, .. } = &held.grip {
            let mut n = self.expression(self.get(*id)?)?;
            n.set(place("at", lead.to));
            put.push(n);
        }
        let mut batch = if lead.pushed.is_empty() {
            Batch { put, ..Batch::default() }
        } else {
            let lines: Vec<Vec<XY>> = lead.runs.iter().map(|r| r.2.clone()).collect();
            let (paths, drill) = self.pushing(&held, &lines, lead.to)?.ok_or("Nothing here can be pushed out of the way")?;
            let halves: Vec<super::routing::Path> = paths.iter().map(|(n, p)| (n.as_str(), &p[..])).collect();
            self.shove(&halves, drill, held.going(), put)?
        };
        let mut own = vec![];
        for id in ids {
            own.push(self.uuid(*id)?);
        }
        batch.made = (0..batch.put.len()).filter(|k| board_edits::identity(&batch.put[*k]).is_some_and(|u| own.contains(&u.arg(0)))).collect();
        batch.gone.extend(gone);
        batch.born.extend(born);
        // Where the one that was taken hold of lies as it did, it is still the one.
        let same = batch.made.is_empty();
        let made = self.commit_batch(actor, "Drag", batch)?;
        if !same {
            return Ok(made);
        }
        Ok(own.iter().filter_map(|u| uuid_words(u).and_then(|k| self.stable.get(&k)).copied()).collect())
    }
}

#[cfg(test)]
#[path = "track_drag_tests.rs"]
mod tests;
