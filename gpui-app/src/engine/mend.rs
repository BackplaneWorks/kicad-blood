//! Outlines with fewer corners, ends that nearly meet brought together, and outlines around what is
//! drawn, by KiCad's rules (`shape_line_chain.cpp`, `fix_board_shape.cpp`, `item_modification_routine.cpp`).
use super::board_edits::Batch;
use super::convert::{LINE, Ring, Side, drawn, pts, ring, rounded, width};
use super::corner_cuts::{along, center, cross, dot, len, mm_of, nm, off, sub, turned};
use super::zone_shapes::empty;
use super::*;
use crate::editors::sexpr::{Sexpr, atom, list, num, quote};
use crate::editors::tools::Mend;
use std::f64::consts::{FRAC_PI_4, PI, TAU};

/// Lines nearly in line whose ends are this near are joined, in nm; a wider gap is meant.
const HAIR: f64 = 1e4;

/// Without the corners that lie within `most` nm of the line between those that stay. Arcs stay.
fn simplified(ring: &Ring, most: f64) -> Ring {
    let n = ring.len();
    let plain = |i: usize| ring[i].mid.is_none() && ring[(i + n - 1) % n].mid.is_none();
    let mut kept = vec![];
    let mut from = 0;
    while from < n && n > 2 {
        kept.push(from);
        let mut to = (from + 2) % n;
        while to != from {
            let mut between = (1..n).map(|k| (from + k) % n).take_while(|i| *i != to);
            if !between.all(|i| plain(i) && off_line(ring[from].a, ring[to].a, ring[i].a) < most + 1.) {
                break;
            }
            to = (to + 1) % n;
        }
        if to == (from + 2) % n {
            from += 1;
            continue;
        }
        let next = (to + n - 1) % n;
        if next <= from {
            break;
        }
        from = next;
    }
    (0..kept.len())
        .map(|k| {
            let (i, j) = (kept[k], kept[(k + 1) % kept.len()]);
            let mid = ring[i].mid.filter(|_| j == (i + 1) % n);
            Side { a: ring[i].a, mid, b: ring[j].a }
        })
        .collect()
}
fn off_line(a: XY, b: XY, p: XY) -> f64 {
    if a == b { len(sub(p, a)) } else { off([a, b], p) }
}

/// One line, arc or curve whose ends may move.
struct Piece {
    node: Sexpr,
    ends: [XY; 2],
    bend: Bend,
    changed: bool,
}
#[derive(Clone, Copy, PartialEq)]
enum Bend {
    Line,
    Arc(XY),
    Curve([XY; 2]),
}
impl Piece {
    fn new(node: Sexpr) -> Option<Self> {
        let xy = |k: &str| node.xy(k).map(nm);
        let (ends, bend) = match node.key() {
            "gr_line" => ([xy("start")?, xy("end")?], Bend::Line),
            "gr_arc" => ([xy("start")?, xy("end")?], Bend::Arc(xy("mid")?)),
            "gr_curve" => {
                let v: Vec<XY> = node.get("pts")?.items()[1..].iter().filter_map(|p| Some(nm([p.num(0)?, p.num(1)?]))).collect();
                let [a, b, c, d] = v[..] else { return None };
                ([a, d], Bend::Curve([b, c]))
            }
            _ => return None,
        };
        Some(Self { node, ends, bend, changed: false })
    }
    fn put(&mut self, end: usize, to: XY) {
        let by = sub(to, self.ends[end]);
        if by == [0.; 2] {
            return;
        }
        let was = self.ends;
        self.ends[end] = to;
        self.changed = true;
        match &mut self.bend {
            Bend::Line => {}
            // Through the middle it had, unless that leaves no arc.
            Bend::Arc(m) => {
                if center([self.ends[0], *m, self.ends[1]]).is_none() {
                    self.ends = was;
                }
            }
            Bend::Curve(c) => c[end] = [c[end][0] + by[0], c[end][1] + by[1]],
        }
    }
    fn done(mut self) -> Sexpr {
        let [a, b] = self.ends;
        let at = |k: &str, p: XY| list(k, mm_of(p).map(num));
        match self.bend {
            Bend::Curve([c, d]) => self.node.set(list("pts", [a, c, d, b].map(|p| at("xy", p)))),
            _ => {
                self.node.set(at("start", a));
                self.node.set(at("end", b));
                if let Bend::Arc(m) = self.bend {
                    self.node.set(at("mid", m));
                }
            }
        }
        self.node
    }
}
/// The two ends that are nearest, of `a` and of `b`, and how far apart they are.
fn nearest(a: &Piece, b: &Piece) -> (usize, usize, f64) {
    let all = [(0, 0), (0, 1), (1, 0), (1, 1)].map(|(i, j)| (i, j, len(sub(a.ends[i], b.ends[j]))));
    all.into_iter().reduce(|m, d| if d.2 < m.2 { d } else { m }).unwrap_or((0, 0, 0.))
}
fn middle(p: XY, q: XY) -> XY {
    [((p[0] + q[0]) / 2.).trunc(), ((p[1] + q[1]) / 2.).trunc()]
}
/// Brings the nearest ends of two together.
fn join(all: &mut [Piece], i: usize, j: usize, most: f64) {
    let (e, f, gap) = nearest(&all[i], &all[j]);
    let (p, q) = (all[i].ends[e], all[j].ends[f]);
    let to = match (all[i].bend, all[j].bend) {
        (Bend::Line, Bend::Line) => {
            let ([a, b], [c, d]) = (all[i].ends, all[j].ends);
            let (u, v) = (sub(b, a), sub(d, c));
            let k = cross(u, v);
            let (t, s) = (cross(sub(c, a), v) / k, cross(sub(c, a), u) / k);
            let meet = k != 0. && (0. ..=1.).contains(&t) && (0. ..=1.).contains(&s);
            // In line with each other they have no corner to go to. As in KiCad the way they were
            // drawn counts; lines that nearly run back on each other may cross far away.
            let angle = k.abs().atan2(dot(u, v));
            let at = [(a[0] + u[0] * t).round(), (a[1] + u[1] * t).round()];
            if k != 0. && (meet || angle > FRAC_PI_4 && len(sub(at, p)).max(len(sub(at, q))) < 2. * most) {
                at
            } else if gap <= HAIR {
                middle(p, q)
            } else {
                return;
            }
        }
        // The line goes to the arc or curve, and the curve to the arc.
        (Bend::Line, _) | (Bend::Curve(_), Bend::Arc(_)) => q,
        (_, Bend::Line) | (Bend::Arc(_), Bend::Curve(_)) => p,
        _ => middle(p, q),
    };
    all[i].put(e, to);
    all[j].put(f, to);
}
/// Lines, arcs and curves with ends less than `most` nm apart made to meet, one after another.
fn healed(all: &mut [Piece], most: f64) {
    // Where the ends were at first, which is what KiCad looks them up by.
    let was: Vec<XY> = all.iter().flat_map(|p| p.ends).collect();
    let cell = |p: XY| p.map(|v| (v / most).floor() as i64);
    let mut by: HashMap<[i64; 2], Vec<usize>> = HashMap::new();
    was.iter().enumerate().for_each(|(k, p)| by.entry(cell(*p)).or_default().push(k));
    let next = |one: usize, p: XY, used: &[bool]| -> Option<usize> {
        let c = cell(p);
        let near = (-1..=1).flat_map(|x| (-1..=1).map(move |y| [c[0] + x, c[1] + y])).filter_map(|c| by.get(&c)).flatten();
        // Of the two nearest ends only, one of which is mostly its own.
        let mut two: Vec<(f64, usize)> = vec![];
        for &k in near {
            two.push((len(sub(was[k], p)), k));
            two.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            two.truncate(2);
        }
        two.into_iter().find(|(d, k)| *d < most && k / 2 != one && !used[k / 2]).map(|(_, k)| k / 2)
    };
    let mut used = vec![false; all.len()];
    let mut begun = vec![false; all.len()];
    for one in 0..all.len() {
        if begun[one] {
            continue;
        }
        let away = |e: usize| {
            let p = all[one].ends[e];
            next(one, p, &used).map(|k| all[k].ends.map(|q| len(sub(p, q))).into_iter().fold(f64::INFINITY, f64::min))
        };
        let first = match (away(1), away(0)) {
            (Some(at_end), Some(at_start)) => usize::from(at_end <= at_start),
            (None, Some(_)) => 0,
            _ => 1,
        };
        for end in [first, 1 - first] {
            let (mut now, mut p) = (one, all[one].ends[end]);
            while let Some(k) = next(now, p, &used) {
                join(all, now, k, most);
                let [a, b] = all[k].ends;
                p = if len(sub(p, a)) < len(sub(p, b)) { b } else { a };
                now = k;
                used[k] = true;
                begun[k] = true;
            }
        }
        begun[one] = true;
    }
}

/// Those of these drawings whose ends had to move for gaps less than `most` nm wide to close.
pub(super) fn brought_together(all: Vec<Sexpr>, most: f64) -> Vec<(usize, Sexpr)> {
    let (at, mut pieces): (Vec<usize>, Vec<Piece>) = all.into_iter().enumerate().filter_map(|(i, n)| Some((i, Piece::new(n)?))).unzip();
    if pieces.len() > 1 {
        healed(&mut pieces, most);
    }
    at.into_iter().zip(pieces).filter(|(_, p)| p.changed).map(|(i, p)| (i, p.done())).collect()
}

enum Around {
    Ring(Ring),
    Circle(XY, f64),
    Rect(XY, XY),
}
/// What lies `by` nm around a drawing, or inside it when less than nothing. None when nothing would be left.
fn around(n: &Sexpr, by: f64, round: bool) -> Option<Around> {
    let xy = |k: &str| n.xy(k).map(nm);
    match n.key() {
        "gr_rect" => {
            let (a, b) = (xy("start")?, xy("end")?);
            let (l, h) = ([a[0].min(b[0]) - by, a[1].min(b[1]) - by], [a[0].max(b[0]) + by, a[1].max(b[1]) + by]);
            if h[0] <= l[0] || h[1] <= l[1] {
                return None;
            }
            let own = n.get("radius").and_then(|r| r.num(0)).map_or(0., |r| (r * 1e6).round());
            let r = if round { (own + by).max(0.) } else { own };
            Some(if r > 0. { Around::Ring(rounded(l, h, r)) } else { Around::Rect(l, h) })
        }
        "gr_circle" => {
            let c = xy("center")?;
            let r = len(sub(xy("end")?, c)).round() + by;
            (r > 0.).then_some(if round { Around::Circle(c, r) } else { Around::Rect([c[0] - r, c[1] - r], [c[0] + r, c[1] + r]) })
        }
        "gr_line" if by > 0. => {
            let (a, b) = (xy("start")?, xy("end")?);
            if a == b {
                return None;
            }
            let (u, back) = (sub(b, a), sub(a, b));
            let side = |p: XY, by: f64| along(p, [u[1], -u[0]], by);
            Some(Around::Ring(if round {
                let (p, q, r, s) = (side(a, by), side(b, by), side(b, -by), side(a, -by));
                vec![Side { a: p, mid: None, b: q }, Side { a: q, mid: Some(along(b, u, by)), b: r }, Side { a: r, mid: None, b: s }, Side { a: s, mid: Some(along(a, back, by)), b: p }]
            } else {
                let (a, b) = (along(a, back, by), along(b, u, by));
                let v = [side(a, by), side(a, -by), side(b, -by), side(b, by)];
                (0..4).map(|i| Side { a: v[i], mid: None, b: v[(i + 1) % 4] }).collect()
            }))
        }
        "gr_arc" if by > 0. => {
            let (a, m, b) = (xy("start")?, xy("mid")?, xy("end")?);
            let c = center([a, m, b])?.map(f64::round);
            let r = len(sub(a, c));
            if r < by {
                return None;
            }
            let out = |p: XY, by: f64| along(p, sub(p, c), by);
            let turn = |p: XY| (p[1] - c[1]).atan2(p[0] - c[0]);
            let to = |p: XY| (turn(p) - turn(a)).rem_euclid(TAU);
            let way = if to(m) <= to(b) { 1. } else { -1. };
            // The round ends go on the way that the arc does.
            let half = if way > 0. { to(b) } else { to(b) - TAU } / 2.;
            let bent = |by: f64| turned(out(a, by), c, half);
            let (outer, inner) = ([out(a, by), bent(by), out(b, by)], [out(b, -by), bent(-by), out(a, -by)]);
            let mut ring = vec![Side { a: outer[0], mid: Some(outer[1]), b: outer[2] }, Side { a: outer[2], mid: Some(turned(outer[2], b, way * PI / 2.)), b: inner[0] }];
            if r.round() > by {
                ring.push(Side { a: inner[0], mid: Some(inner[1]), b: inner[2] });
            }
            ring.push(Side { a: inner[2], mid: Some(turned(inner[2], a, way * PI / 2.)), b: outer[0] });
            Some(Around::Ring(ring))
        }
        _ => None,
    }
}

impl Doc {
    /// Gives also how many of them did not take it.
    pub(super) fn mend(&self, ids: &[u64], how: Mend) -> R<(Batch, usize)> {
        let (Mend::Simplify { tolerance: length } | Mend::Heal { tolerance: length } | Mend::Outset { by: length, .. }) = how;
        let most = (length * 1e6).round();
        if !(length.abs() < 1e4 && most != 0.) || most < 0. && !matches!(how, Mend::Outset { .. }) {
            return Err("Type a length above zero".into());
        }
        let mut items = vec![];
        for &id in ids {
            let t = self.get(id)?;
            let n = self.expression(t)?;
            if t.parent == KB_NONE {
                items.push(n);
            } else if n.key().starts_with("fp_") || n.key() == "pad" {
                return Err("That belongs to a footprint".into());
            }
        }
        let (mut batch, mut failed) = (Batch::default(), 0);
        match how {
            Mend::Simplify { .. } => {
                let tear = |n: &Sexpr| n.get("attr").is_some_and(|a| a.get("teardrop").is_some());
                items.retain(|n| n.key() == "gr_poly" || n.key() == "zone" && !tear(n));
                if items.is_empty() {
                    return Err("Select polygons or zones first".into());
                }
                for mut n in items {
                    let mut changed = false;
                    let mut one = |n: &mut Sexpr| -> R<()> {
                        let was = ring(n)?;
                        let now = simplified(&was, most);
                        // One that would be a line only stays as it is.
                        if now.len() < 3 && now.iter().all(|s| s.mid.is_none()) {
                            failed += 1;
                        } else if now.len() < was.len() {
                            n.set(pts(&now));
                            changed = true;
                        }
                        Ok(())
                    };
                    if n.key() == "zone" {
                        n.items_mut().iter_mut().filter(|c| c.key() == "polygon").try_for_each(&mut one)?;
                    } else {
                        one(&mut n)?;
                    }
                    if changed {
                        if n.key() == "zone" {
                            empty(&mut n);
                        }
                        batch.put.push(n);
                    }
                }
                if batch.put.is_empty() {
                    return Err(if failed > 0 { "Nothing would be left of the outline. Type a smaller tolerance" } else { "No corner lies that near to its neighbours' line" }.into());
                }
            }
            Mend::Heal { .. } => {
                let mut all: Vec<Piece> = items.into_iter().filter_map(Piece::new).collect();
                if all.len() < 2 {
                    return Err("Select drawn lines, arcs or curves first".into());
                }
                healed(&mut all, most);
                batch.put = all.into_iter().filter(|p| p.changed).map(Piece::done).collect();
                if batch.put.is_empty() {
                    return Err("All ends that are this near meet already".into());
                }
            }
            Mend::Outset { round, .. } => {
                for n in &items {
                    let Some(shape) = around(n, most, round) else {
                        failed += 1;
                        continue;
                    };
                    let wide = width(n).unwrap_or(LINE);
                    let layer = n.get("layer").map(|l| l.arg(0)).unwrap_or_default();
                    let at = |k: &str, p: XY| list(k, mm_of(p).map(num));
                    let (key, body) = match shape {
                        // With arcs it is made of lines, as in KiCad; without, it is an outline.
                        Around::Ring(r) if r.iter().any(|s| s.mid.is_some()) => {
                            batch.put.extend(r.into_iter().filter(|s| s.a != s.b).map(|s| drawn(s, &layer, wide, None, false)));
                            continue;
                        }
                        Around::Ring(r) => ("gr_poly", vec![pts(&r)]),
                        Around::Circle(c, r) => ("gr_circle", vec![at("center", c), at("end", [c[0] + r, c[1]])]),
                        Around::Rect(a, b) => ("gr_rect", vec![at("start", a), at("end", b)]),
                    };
                    let mut n = list(key, body);
                    n.items_mut().extend([
                        list("stroke", [list("width", [num(wide)]), list("type", [atom("solid")])]),
                        list("fill", [atom("no")]),
                        list("layer", [quote(&layer)]),
                        placement::fresh(),
                    ]);
                    batch.put.push(n);
                }
                if batch.put.is_empty() {
                    return Err(if most < 0. { "Nothing would be left inside" } else { "Select drawn lines, arcs, rectangles or circles first" }.into());
                }
            }
        }
        Ok((batch, failed))
    }
}

#[cfg(test)]
#[path = "mend_tests.rs"]
mod tests;
