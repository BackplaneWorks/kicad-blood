//! Cleanup Tracks & Vias: vias and tracks that are there twice, tracks in line that can be one,
//! loose ends, tracks that never leave a pad and copper that shorts two nets. What counts as each
//! of them, and the order they are looked for in, follow KiCad's `TRACKS_CLEANER`.
//!
//! The copper is read once, with what touches what. Everything after that only strikes items out
//! or joins two of them, so a form can show what a choice would do without touching the board.
use super::board_edits::{Batch, depth};
use super::*;
use crate::canvas::Rect;
use crate::editors::sexpr;
use std::collections::{BTreeSet, HashSet};

/// A point in nanometres. Ends join only where they are equal.
type At = [i64; 2];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub shorts: bool,
    pub vias: bool,
    pub merge: bool,
    pub loose_tracks: bool,
    pub loose_vias: bool,
    pub in_pads: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Why {
    DoubleVia,
    NoLength,
    DoubleTrack,
    Short,
    InPad,
    LooseTrack,
    LooseVia,
    /// It became part of the track beside it.
    Joined,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    pub gone: Vec<(Why, u64)>,
    /// Tracks that took in another, with their new ends.
    pub grown: Vec<(u64, [XY; 2])>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Track,
    Arc,
    Via,
    Pad,
    Zone,
    Drawing,
}

/// A line, a dot or an area, `r` wide to each side.
#[derive(Clone, Debug)]
pub(super) struct Solid {
    pts: Vec<XY>,
    filled: bool,
    r: f64,
    pub(super) area: Rect,
}
/// Closer than this and two shapes only just meet, which is not a connection.
const MEET: f64 = 4e-7;

fn from_line(p: XY, a: XY, b: XY) -> f64 {
    let d = [b[0] - a[0], b[1] - a[1]];
    let long = d[0] * d[0] + d[1] * d[1];
    let t = if long > 0. { (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / long).clamp(0., 1.) } else { 0. };
    (p[0] - a[0] - d[0] * t).hypot(p[1] - a[1] - d[1] * t)
}
fn between([a, b]: [XY; 2], [c, d]: [XY; 2]) -> f64 {
    let side = |a: XY, b: XY, p: XY| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
    if side(a, b, c) * side(a, b, d) < 0. && side(c, d, a) * side(c, d, b) < 0. {
        return 0.;
    }
    from_line(a, c, d).min(from_line(b, c, d)).min(from_line(c, a, b)).min(from_line(d, a, b))
}
fn meet(a: Rect, b: Rect) -> bool {
    a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3]
}

impl Solid {
    fn new(pts: Vec<XY>, filled: bool, r: f64) -> Self {
        let area = pts.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |a, p| [a[0].min(p[0]), a[1].min(p[1]), a[2].max(p[0]), a[3].max(p[1])]);
        Self { pts, filled, r, area: [area[0] - r, area[1] - r, area[2] + r, area[3] + r] }
    }
    pub(super) fn of(shape: &Shape) -> Option<Self> {
        // Many short lines stand for a curve, never further from it than this.
        let bent = |c: XY, r: f64, from: f64, sweep: f64| {
            let step = 2. * (1. - 1e-5 / r.max(1e-3)).acos().to_degrees();
            let n = (sweep.abs() / step).ceil().clamp(1., 720.) as usize;
            (0..=n).map(|i| {
                let (s, k) = (-(from + sweep * i as f64 / n as f64)).to_radians().sin_cos();
                [c[0] + r * k, c[1] + r * s]
            })
            .collect::<Vec<XY>>()
        };
        Some(match shape {
            Shape::Line(a, b, w) => Self::new(vec![*a, *b], false, w * 0.5),
            Shape::Circle(c, r, 0.) => Self::new(vec![*c], false, *r),
            Shape::Circle(c, r, w) => Self::new(bent(*c, *r, 0., 360.), false, w * 0.5),
            Shape::Arc(c, r, from, sweep, w) => Self::new(bent(*c, *r, *from, *sweep), false, w * 0.5),
            Shape::Rect(c, [w, h], angle, round) => {
                let (s, k) = angle.to_radians().sin_cos();
                let (u, v) = ((w * 0.5 - round).max(0.), (h * 0.5 - round).max(0.));
                let corner = |x: f64, y: f64| [c[0] + x * k + y * s, c[1] - x * s + y * k];
                Self::new(vec![corner(-u, -v), corner(u, -v), corner(u, v), corner(-u, v)], true, *round)
            }
            Shape::Polygon(v, 0.) if v.len() > 2 => Self::new(v.clone(), true, 0.),
            Shape::Polygon(v, w) if !v.is_empty() => Self::new(v.iter().chain(v.first()).copied().collect(), false, w * 0.5),
            _ => return None,
        })
    }
    fn edges(&self) -> impl Iterator<Item = [XY; 2]> + '_ {
        let n = self.pts.len();
        let count = if n == 1 || self.filled { n } else { n - 1 };
        (0..count).map(move |i| [self.pts[i], self.pts[(i + 1) % n]])
    }
    fn holds(&self, p: XY) -> bool {
        self.filled && self.edges().filter(|[a, b]| (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]).count() % 2 == 1
    }
    /// The distance to a point, 0 inside.
    fn away(&self, p: XY) -> f64 {
        if self.holds(p) {
            return 0.;
        }
        (self.edges().map(|[a, b]| from_line(p, a, b)).fold(f64::MAX, f64::min) - self.r).max(0.)
    }
    /// How far apart two are, 0 when they touch.
    pub(super) fn gap(&self, o: &Self) -> f64 {
        if self.holds(o.pts[0]) || o.holds(self.pts[0]) {
            return 0.;
        }
        let lines = self.edges().flat_map(|a| o.edges().map(move |b| between(a, b)));
        (lines.fold(f64::MAX, f64::min) - self.r - o.r).max(0.)
    }
    pub(super) fn touches(&self, o: &Self) -> bool {
        if !meet(self.area, o.area) {
            return false;
        }
        if self.holds(o.pts[0]) || o.holds(self.pts[0]) {
            return true;
        }
        let near = self.r + o.r - MEET;
        self.edges().any(|a| o.edges().any(|b| between(a, b) < near))
    }
    /// Whether all of a line from `a` to `b`, `w` wide, is in it.
    fn covers(&self, a: XY, b: XY, w: f64) -> bool {
        let edge = |p: XY| self.edges().map(|[c, d]| from_line(p, c, d)).fold(f64::MAX, f64::min);
        let room = |p: XY| if self.holds(p) { edge(p) + self.r } else { self.r - edge(p) };
        let w = w * 0.5 - MEET;
        room(a) >= w
            && room(b) >= w
            // Between two ends inside there may still be a notch.
            && (!self.filled || !self.holds(a) || !self.holds(b) || self.edges().all(|e| between([a, b], e) + self.r >= w))
    }
}

/// One filled piece of a zone, with its edges by height.
struct Pour {
    solid: Solid,
    step: f64,
    rows: Vec<Vec<u32>>,
}
impl Pour {
    fn new(pts: Vec<XY>) -> Self {
        let solid = Solid::new(pts, true, 0.);
        let (v, area) = (&solid.pts, solid.area);
        let n = (v.len() / 8).clamp(1, 4096);
        let step = ((area[3] - area[1]) / n as f64).max(1e-6);
        let mut rows = vec![vec![]; n];
        let row = |y: f64| (((y - area[1]) / step).max(0.) as usize).min(n - 1);
        for i in 0..v.len() {
            let (a, b) = (v[i][1], v[(i + 1) % v.len()][1]);
            for r in &mut rows[row(a.min(b))..=row(a.max(b))] {
                r.push(i as u32);
            }
        }
        Self { solid, step, rows }
    }
    fn between(&self, top: f64, bottom: f64) -> impl Iterator<Item = [XY; 2]> + '_ {
        let v = &self.solid.pts;
        let row = |y: f64| (((y - self.solid.area[1]) / self.step).max(0.) as usize).min(self.rows.len() - 1);
        self.rows[row(top)..=row(bottom)].iter().flatten().map(|&i| [v[i as usize], v[(i as usize + 1) % v.len()]])
    }
    fn holds(&self, p: XY) -> bool {
        self.between(p[1], p[1]).filter(|[a, b]| (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]).count() % 2 == 1
    }
    fn touches(&self, o: &Solid) -> bool {
        if !meet(self.solid.area, o.area) {
            return false;
        }
        if self.holds(o.pts[0]) || o.holds(self.solid.pts[0]) {
            return true;
        }
        let near = o.r - MEET;
        self.between(o.area[1], o.area[3]).any(|[a, b]| {
            let edge = [a[0].min(b[0]) - o.r, a[1].min(b[1]) - o.r, a[0].max(b[0]) + o.r, a[1].max(b[1]) + o.r];
            meet(edge, o.area) && o.edges().any(|c| between([a, b], c) < near)
        })
    }
}

struct Node {
    id: u64,
    kind: Kind,
    /// 0 for none.
    net: u32,
    locked: bool,
    /// A via that keeps its net whatever it touches.
    free: bool,
    /// The ends of a track, the middle of anything else.
    ends: [At; 2],
    width: i64,
    /// Its layers and, for a via, its sort.
    layers: String,
    /// The first layer it is on, from the front.
    first: i32,
    solids: Vec<(i32, Solid)>,
    pours: Vec<(i32, Pour)>,
    /// The drawn outlines of a zone.
    outline: Vec<Vec<XY>>,
}
fn mm_of(p: At) -> XY {
    p.map(|v| v as f64 * 1e-6)
}
fn nm_of(p: XY) -> At {
    p.map(|v| (v * 1e6).round() as i64)
}

impl Node {
    fn wire(&self) -> bool {
        matches!(self.kind, Kind::Track | Kind::Arc | Kind::Via)
    }
    fn ends_at(&self, p: At) -> bool {
        self.ends.contains(&p)
    }
    /// A click on it, as KiCad has it: a zone is only its outline.
    fn hit(&self, p: At, slack: f64) -> bool {
        let p = mm_of(p);
        if self.kind == Kind::Zone {
            let slack = slack.max(0.1);
            return self.outline.iter().any(|v| {
                (0..v.len()).any(|i| (v[i][0] - p[0]).hypot(v[i][1] - p[1]) <= slack * 2. || from_line(p, v[i], v[(i + 1) % v.len()]) <= slack)
            });
        }
        self.solids.iter().any(|s| s.1.away(p) <= slack)
    }
    fn reaches(&self, layer: i32, p: At, slack: f64) -> bool {
        if self.kind == Kind::Zone {
            let dot = Solid::new(vec![mm_of(p)], false, slack);
            return self.pours.iter().any(|(l, pour)| *l == layer && pour.touches(&dot));
        }
        self.solids.iter().any(|(l, s)| *l == layer && s.away(mm_of(p)) < slack - MEET)
    }
}

/// Whether two tracks lie on one line, give or take a nanometre.
fn in_line(a: [At; 2], b: [At; 2]) -> bool {
    let long = |s: [At; 2]| (s[1][0] - s[0][0]).pow(2) + (s[1][1] - s[0][1]).pow(2);
    let (a, b) = if long(a) < long(b) { (b, a) } else { (a, b) };
    let (p, q) = ((a[0][1] - a[1][1]) as i128, (a[1][0] - a[0][0]) as i128);
    let l = p * p + q * q;
    let off = |c: At| p * (c[0] - a[0][0]) as i128 + q * (c[1] - a[0][1]) as i128;
    l > 0 && b.iter().all(|&c| 2 * off(c) * off(c) < 3 * l)
}

/// The copper of a board and what touches what.
pub struct Copper {
    nodes: Vec<Node>,
    /// For each track and via what it touches, and the first layer of that.
    links: Vec<Vec<(u32, i32)>>,
}

const CELL: f64 = 2.;
impl Copper {
    fn new(nodes: Vec<Node>) -> Self {
        let mut links = vec![vec![]; nodes.len()];
        // Which cells a shape is in. A slanting track is only in those it runs through.
        let cells = |layer: i32, s: &Solid, each: &mut dyn FnMut((i32, i64, i64))| {
            let cell = |v: f64| (v / CELL).floor() as i64;
            let line = (s.pts.len() == 2).then(|| if s.pts[0][0] <= s.pts[1][0] { (s.pts[0], s.pts[1]) } else { (s.pts[1], s.pts[0]) });
            for x in cell(s.area[0])..=cell(s.area[2]) {
                let (mut top, mut bottom) = (s.area[1], s.area[3]);
                if let Some((a, b)) = line.filter(|(a, b)| b[0] - a[0] > CELL) {
                    let y = |x: f64| a[1] + (b[1] - a[1]) * ((x.clamp(a[0], b[0]) - a[0]) / (b[0] - a[0]));
                    let (u, v) = (y(x as f64 * CELL - s.r), y((x + 1) as f64 * CELL + s.r));
                    (top, bottom) = (u.min(v) - s.r, u.max(v) + s.r);
                }
                (cell(top)..=cell(bottom)).for_each(|y| each((layer, x, y)));
            }
        };
        let mut grid: HashMap<(i32, i64, i64), Vec<(u32, u32)>> = HashMap::new();
        for (i, n) in nodes.iter().enumerate() {
            for (k, (layer, s)) in n.solids.iter().enumerate() {
                cells(*layer, s, &mut |c| grid.entry(c).or_default().push((i as u32, k as u32)));
            }
        }
        let pours: Vec<(usize, i32, &Pour)> = nodes.iter().enumerate().flat_map(|(i, n)| n.pours.iter().map(move |(l, p)| (i, *l, p))).collect();
        for (i, n) in nodes.iter().enumerate().filter(|(_, n)| n.wire()) {
            let mut seen: Vec<(u32, u32, u32)> = vec![];
            let mut found: BTreeSet<u32> = BTreeSet::new();
            for (k, (layer, s)) in n.solids.iter().enumerate() {
                cells(*layer, s, &mut |c| seen.extend(grid[&c].iter().map(|&(j, m)| (j, m, k as u32))));
            }
            seen.sort_unstable();
            seen.dedup();
            for (j, m, k) in seen {
                let o = &nodes[j as usize];
                // Each pair of tracks is looked at once.
                if j as usize == i || o.wire() && (j as usize) < i || found.contains(&j) || n.free && o.kind == Kind::Pad && n.net != o.net {
                    continue;
                }
                let same = n.kind != Kind::Via && o.kind != Kind::Via && o.wire() && n.ends.iter().any(|e| o.ends_at(*e));
                if same || n.solids[k as usize].1.touches(&o.solids[m as usize].1) {
                    found.insert(j);
                    links[i].push((j, o.first));
                    if o.wire() {
                        links[j as usize].push((i as u32, n.first));
                    }
                }
            }
            for &(j, layer, pour) in &pours {
                if (!n.free || nodes[j].net == n.net) && !links[i].contains(&(j as u32, layer)) && n.solids.iter().any(|(l, s)| *l == layer && pour.touches(s)) {
                    links[i].push((j as u32, layer));
                }
            }
        }
        Self { nodes, links }
    }

    /// What there is to clean up. Locked items stay, and those that `leave` tells to.
    pub fn clean(&self, options: Options, leave: &dyn Fn(u64) -> bool) -> Outcome {
        let mut work = Work {
            links: self.links.clone(),
            ends: self.nodes.iter().map(|n| n.ends).collect(),
            fixed: self.nodes.iter().map(|n| !n.wire() || n.locked || leave(n.id)).collect(),
            gone: vec![false; self.nodes.len()],
            grown: BTreeSet::new(),
            out: vec![],
            all: &self.nodes,
        };
        work.doubles(options.vias, options.merge || options.shorts);
        if options.merge {
            work.join();
        }
        if options.shorts {
            work.shorts();
        }
        if options.in_pads {
            work.in_pads();
        }
        if (options.loose_tracks || options.loose_vias) && work.loose(options.loose_tracks, options.loose_vias) && options.merge {
            work.join();
        }
        let grown = work.grown.iter().filter(|&&i| !work.gone[i]).map(|&i| (self.nodes[i].id, work.ends[i].map(mm_of))).collect();
        Outcome { gone: work.out, grown }
    }
}

struct Work<'a> {
    all: &'a [Node],
    links: Vec<Vec<(u32, i32)>>,
    ends: Vec<[At; 2]>,
    /// Not to be touched.
    fixed: Vec<bool>,
    gone: Vec<bool>,
    grown: BTreeSet<usize>,
    out: Vec<(Why, u64)>,
}
impl Work<'_> {
    fn strike(&mut self, i: usize, why: Why) {
        if !std::mem::replace(&mut self.gone[i], true) {
            self.out.push((why, self.all[i].id));
        }
    }
    fn open(&self) -> impl Iterator<Item = usize> + use<> {
        let open: Vec<usize> = (0..self.all.len()).filter(|&i| !self.fixed[i] && !self.gone[i]).collect();
        open.into_iter()
    }
    fn beside(&self, i: usize) -> impl Iterator<Item = (usize, i32)> + '_ {
        self.links[i].iter().map(|&(j, l)| (j as usize, l)).filter(|&(j, _)| !self.gone[j])
    }

    /// Of several in one place the last stays, and any that is not to be touched.
    fn doubles(&mut self, vias: bool, empty: bool) {
        let mut done = vec![false; self.all.len()];
        let nodes = self.all;
        for i in self.open() {
            let n = &nodes[i];
            if n.kind == Kind::Via && vias {
                let twin = self.beside(i).any(|(j, _)| nodes[j].kind == Kind::Via && !done[j] && nodes[j].ends == n.ends && nodes[j].layers == n.layers);
                // A pad through all layers needs no via.
                let whole = |o: &Node| o.kind == Kind::Pad && ["F.Cu", "B.Cu"].iter().all(|l| o.layers.split(' ').any(|m| m == *l));
                if twin || self.beside(i).any(|(j, _)| whole(&nodes[j])) {
                    self.strike(i, Why::DoubleVia);
                }
                done[i] = true;
            }
            if n.kind == Kind::Via {
                continue;
            }
            if n.ends[0] == n.ends[1] {
                if empty {
                    self.strike(i, Why::NoLength);
                }
                continue;
            }
            if n.kind == Kind::Track {
                let twin = |o: &Node| o.kind == Kind::Track && o.ends[0] != o.ends[1] && o.ends.iter().all(|e| n.ends_at(*e)) && o.width == n.width && o.first == n.first;
                if self.beside(i).any(|(j, _)| !done[j] && twin(&nodes[j])) {
                    self.strike(i, Why::DoubleTrack);
                }
                done[i] = true;
            }
        }
    }

    fn shorts(&mut self) {
        let nodes = self.all;
        let found: Vec<usize> = self.open().filter(|&i| self.beside(i).any(|(j, _)| (nodes[j].wire() || nodes[j].kind == Kind::Pad) && nodes[j].net != nodes[i].net)).collect();
        found.into_iter().for_each(|i| self.strike(i, Why::Short));
    }

    fn in_pads(&mut self) {
        let nodes = self.all;
        for i in self.open() {
            let n = &nodes[i];
            let [a, b] = self.ends[i].map(mm_of);
            let covers = |o: &Node| {
                o.solids.iter().any(|(l, s)| {
                    *l == n.first
                        && match n.kind {
                            Kind::Track => s.covers(a, b, n.width as f64 * 1e-6),
                            _ => n.solids.iter().all(|(_, c)| c.edges().all(|[a, b]| s.covers(a, b, c.r * 2.))),
                        }
                })
            };
            if n.kind != Kind::Via && self.beside(i).any(|(j, _)| nodes[j].kind == Kind::Pad && covers(&nodes[j])) {
                self.strike(i, Why::InPad);
            }
        }
    }

    fn is_loose(&self, i: usize) -> bool {
        let n = &self.all[i];
        if n.kind == Kind::Via {
            if self.links[i].is_empty() {
                // One without a net may well stand alone.
                return n.net != 0;
            }
            let mut layers = self.beside(i).map(|b| b.1);
            let first = layers.next();
            return layers.all(|l| Some(l) == first);
        }
        let [a, b] = self.ends[i];
        let slack = (n.width as f64 * 0.5).round() * 1e-6;
        let (mut starts, mut stops) = (false, false);
        // To the nearer end of a track, or the middle of anything else.
        let from = |j: usize, p: At| self.ends[j].iter().map(|e| ((e[0] - p[0]) as f64).hypot((e[1] - p[1]) as f64)).fold(f64::MAX, f64::min);
        let mut seen = BTreeSet::new();
        for (j, _) in self.beside(i).filter(|b| seen.insert(b.0)) {
            let o = &self.all[j];
            // A track that was joined to another reaches as far as both did.
            let grown = self.grown.contains(&j).then(|| Solid::new(self.ends[j].map(mm_of).to_vec(), false, o.width as f64 * 0.5e-6));
            let reaches = |p: At| match &grown {
                Some(s) => o.first == n.first && s.away(mm_of(p)) < slack - MEET,
                None => o.reaches(n.first, p, slack),
            };
            match (reaches(a), reaches(b)) {
                (true, true) if o.kind == Kind::Zone => return false,
                // A short track may touch the same thing with both ends. It counts for one.
                (true, true) => if from(j, a) < from(j, b) { starts = true } else { stops = true },
                (start, stop) => {
                    starts |= start;
                    stops |= stop;
                }
            }
            if starts && stops {
                return false;
            }
        }
        true
    }
    fn loose(&mut self, tracks: bool, vias: bool) -> bool {
        let mut any = false;
        // What hung on a loose end may itself be loose now.
        loop {
            let before = self.out.len();
            for i in self.open() {
                let via = self.all[i].kind == Kind::Via;
                if (if via { vias } else { tracks }) && self.is_loose(i) {
                    self.strike(i, if via { Why::LooseVia } else { Why::LooseTrack });
                }
            }
            if self.out.len() == before {
                return any;
            }
            any = true;
        }
    }

    /// The ends of the one track that `i` and `j` would be, where nothing else needs the point
    /// that disappears.
    fn joined(&self, i: usize, j: usize) -> Option<[At; 2]> {
        let (a, b) = (self.ends[i], self.ends[j]);
        let all = [a[0], a[1], b[0], b[1]];
        let slack = |i: usize| ((self.all[i].width + 1) / 2) as f64 * 1e-6;
        let used = |k: usize, p: At| {
            self.beside(k).filter(|b| b.0 != i && b.0 != j).any(|(o, _)| if self.all[o].wire() { self.ends[o].contains(&p) } else { self.all[o].hit(p, slack(k)) })
        };
        let used = [used(i, a[0]), used(i, a[1]), used(j, b[0]), used(j, b[1])];
        if used.iter().filter(|u| **u).count() > 2 {
            return None;
        }
        let least = |k: usize| all.iter().map(|p| p[k]).min().unwrap_or_default();
        let most = |k: usize| all.iter().map(|p| p[k]).max().unwrap_or_default();
        let new = if (a[0][0] > a[1][0]) == (a[0][1] > a[1][1]) { [[least(0), least(1)], [most(0), most(1)]] } else { [[least(0), most(1)], [most(0), least(1)]] };
        all.iter().zip(used).all(|(p, used)| !used || new.contains(p)).then_some(new)
    }
    fn join(&mut self) {
        let nodes = self.all;
        let track = |w: &Self, i: usize| nodes[i].kind == Kind::Track && !w.gone[i] && !w.fixed[i];
        loop {
            let mut any = false;
            for i in self.open().filter(|&i| nodes[i].kind == Kind::Track) {
                if self.gone[i] {
                    continue;
                }
                let beside: Vec<usize> = self.beside(i).map(|b| b.0).filter(|&j| track(self, j)).collect();
                // Beside a track of another width this is a neck, which is meant to be there.
                if beside.iter().any(|&j| nodes[j].width != nodes[i].width) {
                    continue;
                }
                for j in beside {
                    // KiCad would join two nets that touch in line. That only hides the short.
                    if j < i || nodes[j].net != nodes[i].net || !in_line(self.ends[i], self.ends[j]) {
                        continue;
                    }
                    let Some(ends) = self.joined(i, j) else { continue };
                    self.ends[i] = ends;
                    self.grown.insert(i);
                    self.strike(j, Why::Joined);
                    for (k, layer) in std::mem::take(&mut self.links[j]) {
                        let k_ = k as usize;
                        if k_ != i && !self.links[i].contains(&(k, layer)) {
                            self.links[i].push((k, layer));
                            if nodes[k_].wire() {
                                self.links[k_].push((i as u32, nodes[i].first));
                            }
                        }
                    }
                    any = true;
                    break;
                }
            }
            if !any {
                return;
            }
        }
    }
}

impl Doc {
    /// The copper as it is now.
    pub(super) fn copper_pieces(&mut self) -> R<Copper> {
        if self.kind != KB_DOC_BOARD {
            return Err("This works on a board".into());
        }
        let names: HashMap<i32, String> = self.layers.iter().filter(|l| l.copper).map(|l| (l.id, l.name.clone())).collect();
        let scene = self.scene.take().ok_or("No Blood scene available")?;
        let nodes = self.nodes(&scene, &names);
        self.scene = Some(scene);
        Ok(Copper::new(nodes?))
    }
    fn nodes(&mut self, scene: &Scene, names: &HashMap<i32, String>) -> R<Vec<Node>> {
        if self.owners.len() != scene.items().len() {
            return Err("The board is still being drawn".into());
        }
        // The vias and tracks of a via stack are made and replaced together.
        let mut stacked = HashSet::new();
        for t in self.items.iter().filter(|t| t.kind == KB_ITEM_GROUP && (t.uuid_hi, t.uuid_lo) != (0, 0)) {
            let n = self.expression(*t)?;
            if n.key() == "generated" && n.get("type").is_some_and(|t| t.arg(0) == "via_stack") {
                stacked.extend(n.get("members").into_iter().flat_map(|m| (1..m.items().len()).map(|i| m.arg(i - 1))).filter_map(|u| uuid_words(&u)));
            }
        }
        let mut nets: HashMap<String, u32> = HashMap::new();
        let mut place: HashMap<u32, usize> = HashMap::new();
        let mut nodes: Vec<Node> = vec![];
        for (item, &owner) in scene.items().iter().zip(&self.owners.clone()) {
            if !names.contains_key(&item.layer) || item.shape.is_text() {
                continue;
            }
            let t = self.items[owner as usize];
            let own = t.parent == KB_NONE;
            let kind = match t.kind {
                KB_ITEM_TRACK => Kind::Track,
                KB_ITEM_VIA => Kind::Via,
                KB_ITEM_PAD => Kind::Pad,
                KB_ITEM_ZONE => Kind::Zone,
                KB_ITEM_FOOTPRINT | KB_ITEM_FIELD | KB_ITEM_TEXT | KB_ITEM_DIMENSION | KB_ITEM_GROUP => continue,
                _ if own => Kind::Drawing,
                _ => continue,
            };
            let at = match place.get(&owner) {
                Some(&at) => at,
                None => {
                    let id = self.ids[owner as usize];
                    let name = if t.net_len > 0 { self.text_at(t.net_off, t.net_len)?.to_owned() } else { String::new() };
                    let next = nets.len() as u32 + 1;
                    let net = if name.is_empty() { 0 } else { *nets.entry(name).or_insert(next) };
                    let middle = nm_of([mm(t.at_x), mm(t.at_y)]);
                    let mut n = Node { id, kind, net, locked: false, free: false, ends: [middle; 2], width: 0, layers: String::new(), first: 0, solids: vec![], pours: vec![], outline: vec![] };
                    if matches!(kind, Kind::Track | Kind::Via | Kind::Zone) && (t.uuid_hi, t.uuid_lo) != (0, 0) {
                        let node = self.expression(t)?;
                        match kind {
                            Kind::Zone => n.outline = node.all("polygon").filter_map(|p| p.get("pts")).map(|p| p.all("xy").filter_map(|x| Some([x.num(0)?, x.num(1)?])).collect()).collect(),
                            Kind::Via => {
                                n.free = node.flag("free");
                                let sort = ["blind", "buried", "micro"].into_iter().find(|k| node.flag(k)).unwrap_or("through");
                                n.layers = format!("{sort} {}", node.get("layers").map(|l| l.compact()).unwrap_or_default());
                            }
                            _ => {
                                let end = |key: &str| node.xy(key).map(nm_of).ok_or("A track without an end");
                                n.ends = [end("start")?, end("end")?];
                                n.width = (node.get("width").and_then(|w| w.num(0)).unwrap_or(0.) * 1e6).round() as i64;
                                if node.key() == "arc" {
                                    n.kind = Kind::Arc;
                                }
                            }
                        }
                        // Those of a stack are left alone like locked ones.
                        n.locked = stacked.contains(&(t.uuid_hi, t.uuid_lo)) || n.wire() && self.kind(id)?.1;
                    }
                    place.insert(owner, nodes.len());
                    nodes.push(n);
                    nodes.len() - 1
                }
            };
            match (&item.shape, kind) {
                (Shape::Polygon(v, 0.), Kind::Zone) if v.len() > 2 => nodes[at].pours.push((item.layer, Pour::new(v.clone()))),
                (_, Kind::Zone) => {}
                (shape, _) => nodes[at].solids.extend(Solid::of(shape).map(|s| (item.layer, s))),
            }
        }
        for n in &mut nodes {
            let mut on: Vec<i32> = n.solids.iter().map(|s| s.0).collect();
            on.sort_by_key(|l| depth(&names[l]));
            on.dedup();
            n.first = on.first().copied().unwrap_or(0);
            if n.kind == Kind::Pad {
                n.layers = on.iter().map(|l| names[l].as_str()).collect::<Vec<_>>().join(" ");
            }
        }
        // As in the file, which is the order KiCad goes by.
        let order: HashMap<u64, usize> = self.ids.iter().enumerate().map(|(i, id)| (*id, i)).collect();
        nodes.sort_by_key(|n| order[&n.id]);
        Ok(nodes)
    }
    pub(super) fn tidy_batch(&self, gone: &[u64], grown: &[(u64, [XY; 2])]) -> R<Batch> {
        let mut batch = Batch::default();
        for id in self.groups.deletion(gone) {
            batch.gone.push(self.get(id)?);
        }
        for (id, [a, b]) in grown {
            let mut n = self.expression(self.get(*id)?)?;
            for (key, p) in [("start", a), ("end", b)] {
                n.set(sexpr::list(key, p.map(sexpr::num)));
            }
            batch.put.push(n);
        }
        if batch.gone.is_empty() && batch.put.is_empty() {
            return Err("There is nothing to clean up".into());
        }
        Ok(batch)
    }
}

#[cfg(test)]
#[path = "cleanup_tests.rs"]
mod tests;
