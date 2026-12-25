//! Tracks broken in two, corners rounded or cut, lines drawn on until they meet, and drawn areas
//! put together, by KiCad's rules (`corner_operations.cpp`, `item_modification_routine.cpp`).
use super::board_edits::Batch;
use super::figures::pts;
use super::zone_shapes::{Area, combine, outline, place as at_mm, size, straightened};
use super::*;
use crate::editors::sexpr::{Sexpr, atom, list, num};
use crate::editors::tools::{Corner, Together};
use i_overlay::core::overlay_rule::OverlayRule;
use std::f64::consts::{PI, TAU};

type Seg = [XY; 2];

/// How many corners were made and how many did not fit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub made: usize,
    pub failed: usize,
    /// Corners narrower than the cutter, which got a slot.
    pub slots: usize,
}

// Everything here is in whole nanometres, as KiCad reckons.
pub(super) fn nm(p: XY) -> XY {
    p.map(|v| (v * 1e6).round())
}
pub(super) fn mm_of(p: XY) -> XY {
    p.map(|v| v / 1e6)
}
pub(super) fn sub(a: XY, b: XY) -> XY {
    [a[0] - b[0], a[1] - b[1]]
}
pub(super) fn dot(a: XY, b: XY) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
pub(super) fn cross(a: XY, b: XY) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
pub(super) fn len(a: XY) -> f64 {
    a[0].hypot(a[1])
}
/// From `a`, `by` along `v`, on a whole nanometre.
pub(super) fn along(a: XY, v: XY, by: f64) -> XY {
    let l = len(v);
    [a[0] + (v[0] * by / l).round(), a[1] + (v[1] * by / l).round()]
}
fn on_line([a, b]: Seg, p: XY) -> XY {
    let v = sub(b, a);
    let t = dot(sub(p, a), v) / dot(v, v);
    [(a[0] + v[0] * t).round(), (a[1] + v[1] * t).round()]
}
pub(super) fn off([a, b]: Seg, p: XY) -> f64 {
    let v = sub(b, a);
    let t = (dot(sub(p, a), v) / dot(v, v)).clamp(0., 1.);
    len(sub(p, [a[0] + v[0] * t, a[1] + v[1] * t]))
}
/// From -half a turn up to half a turn.
fn half_turn(a: f64) -> f64 {
    let a = a.rem_euclid(TAU);
    if a > PI { a - TAU } else { a }
}
pub(super) fn turned(p: XY, about: XY, by: f64) -> XY {
    let ([x, y], (s, c)) = (sub(p, about), by.sin_cos());
    [(about[0] + x * c - y * s).round(), (about[1] + x * s + y * c).round()]
}
pub(crate) fn center([a, m, b]: [XY; 3]) -> Option<XY> {
    let (p, q) = (sub(m, a), sub(b, a));
    let d = 2. * cross(p, q);
    if d == 0. {
        return None;
    }
    let (s, t) = (dot(p, p), dot(q, q));
    Some([a[0] + (q[1] * s - p[1] * t) / d, a[1] + (p[0] * t - q[0] * s) / d])
}

/// What a corner becomes: a new piece, straight without its middle, slots, and the new ends of the
/// two lines there. An end that is the line's other end leaves nothing of the line.
struct Cut {
    piece: (XY, Option<XY>, XY),
    slots: Vec<Seg>,
    ends: [XY; 2],
}

/// Two lines from `c`, to `a` and to `b`. None when it does not fit.
fn cut(c: XY, a: XY, b: XY, how: Corner) -> Option<Cut> {
    let (u, v) = (sub(a, c), sub(b, c));
    match how {
        Corner::Fillet { radius } => {
            let (p, q) = (u[1].atan2(u[0]), v[1].atan2(v[0]));
            let alpha = half_turn(p - q);
            let far = (radius * 1e6).round() / (alpha / 2.).sin().abs();
            let to = p - alpha / 2.;
            let mid = [c[0] + (far * to.cos()).round(), c[1] + (far * to.sin()).round()];
            let ends = [on_line([c, a], mid), on_line([c, b], mid)];
            if off([c, a], ends[0]) >= 4. || off([c, b], ends[1]) >= 4. {
                return None;
            }
            let angle = |p: XY| (p[1] - mid[1]).atan2(p[0] - mid[0]);
            let half = half_turn(angle(ends[0]) - angle(ends[1])) / 2.;
            Some(Cut { piece: (ends[0], Some(turned(ends[0], mid, -half)), ends[1]), slots: vec![], ends })
        }
        Corner::Chamfer { setback } => {
            let by = (setback * 1e6).round();
            if by <= 0. || len(u) < by || len(v) < by {
                return None;
            }
            let ends = [along(c, u, by), along(c, v, by)];
            Some(Cut { piece: (ends[0], None, ends[1]), slots: vec![], ends })
        }
        Corner::Dogbone { radius } => {
            let r = (radius * 1e6).round();
            let one = |v: XY| [v[0] / len(v), v[1] / len(v)];
            let (p, q) = (one(u), one(v));
            let mid = along(c, [p[0] + q[0], p[1] + q[1]], r);
            // Where the circle through the corner meets each line again.
            let again = |d: XY, l: f64| Some(2. * dot(sub(mid, c), d)).filter(|t| *t > 8. && *t <= l + 1.).map(|t| along(c, d, t));
            let ends = [again(p, len(u))?, again(q, len(v))?];
            // Narrower than a right angle, a cutter does not come in.
            if dot(p, q) <= 1e-5 {
                return Some(Cut { piece: (ends[0], Some(c), ends[1]), slots: vec![], ends });
            }
            let side = [turned(c, mid, PI / 2.), turned(c, mid, -PI / 2.)];
            let first = usize::from(dot(sub(side[0], mid), sub(ends[0], mid)) < dot(sub(side[1], mid), sub(ends[0], mid)));
            let arc = [side[first], side[1 - first]];
            let way = sub(mid, c);
            let reach = |from: XY, line: XY| {
                let k = cross(way, line);
                let t = cross(sub(c, from), line) / k;
                let s = cross(sub(c, from), way) / k;
                (k != 0. && t >= 0. && (0. ..=1.).contains(&s)).then(|| [(from[0] + way[0] * t).round(), (from[1] + way[1] * t).round()])
            };
            let ends = [reach(arc[0], u)?, reach(arc[1], v)?];
            let slots = [0, 1].map(|i| [arc[i], ends[i]]).into_iter().filter(|s| s[0] != s[1]).collect();
            Some(Cut { piece: (arc[0], Some(c), arc[1]), slots, ends })
        }
        Corner::Extend => None,
    }
}
/// The ends of two lines drawn on to where they cross; `None` when they meet already or never.
fn extended(a: Seg, b: Seg) -> Option<[Seg; 2]> {
    let (u, v) = (sub(a[1], a[0]), sub(b[1], b[0]));
    let k = cross(u, v);
    if k == 0. {
        return None;
    }
    let (t, s) = (cross(sub(b[0], a[0]), v) / k, cross(sub(b[0], a[0]), u) / k);
    let to = [(a[0][0] + u[0] * t).round(), (a[0][1] + u[1] * t).round()];
    let inside = |t: f64, l: f64| t * l >= -1. && (t - 1.) * l <= 1.;
    let (at_a, at_b) = (inside(t, len(u)), inside(s, len(v)));
    if at_a && at_b {
        return None;
    }
    let on = |seg: Seg, there: bool| if there { seg } else if len(sub(to, seg[0])) < len(sub(to, seg[1])) { [seg[1], to] } else { [seg[0], to] };
    Some([on(a, at_a), on(b, at_b)])
}

/// One line being worked on. `was` is none for a side of a rectangle or an outline.
struct Line {
    node: Sexpr,
    id: u64,
    was: Option<u64>,
    seg: Option<Seg>,
    changed: bool,
    track: bool,
}
fn set_ends(n: &mut Sexpr, [a, b]: Seg) {
    n.set(list("start", mm_of(a).map(num)));
    n.set(list("end", mm_of(b).map(num)));
}
/// The item like `like`, as a line or an arc.
fn piece(like: &Sexpr, a: XY, mid: Option<XY>, b: XY) -> Sexpr {
    let mut n = like.clone();
    let track = n.key() == "segment";
    n.items_mut()[0] = atom(match (track, mid.is_some()) {
        (true, true) => "arc",
        (true, false) => "segment",
        (_, true) => "gr_arc",
        _ => "gr_line",
    });
    n.items_mut().retain(|c| !matches!(c.key(), "pts" | "radius" | "fill" | "center" | "start" | "mid" | "end"));
    let points = [("start", Some(a)), ("mid", mid), ("end", Some(b))].into_iter().filter_map(|(k, p)| Some(list(k, mm_of(p?).map(num))));
    n.items_mut().splice(1..1, points);
    placement::renew(&mut n);
    n
}
/// The outline of a drawn area without its holes, which one item has none of.
fn drawn(n: &Sexpr) -> R<Option<Vec<XY>>> {
    let xy = |k: &str| n.xy(k).map(nm);
    Ok(match n.key() {
        "gr_rect" => xy("start").zip(xy("end")).map(|(a, b)| vec![a, [b[0], a[1]], b, [a[0], b[1]]]),
        "gr_poly" => Some(outline(n)?.into_iter().map(|p| nm(at_mm(p))).collect()),
        _ => None,
    })
}

/// A hole becomes part of the outline by a cut from it, since a drawing has one outline only.
pub(super) fn joined(mut area: Area) -> Vec<XY> {
    let whole = |v: &[_]| v.iter().map(|p| nm(at_mm(*p))).collect::<Vec<XY>>();
    let mut out = whole(&area.remove(0));
    let mut holes: Vec<Vec<XY>> = area.iter().map(|h| whole(h)).collect();
    let left = |h: &[XY]| (0..h.len()).min_by(|&i, &j| h[i][0].total_cmp(&h[j][0])).unwrap_or(0);
    holes.sort_by(|a, b| a[left(a)][0].total_cmp(&b[left(b)][0]));
    for h in holes {
        let from = left(&h);
        let p = h[from];
        // The side straight to its left that is nearest.
        let hit = (0..out.len()).filter_map(|i| {
            let (a, b) = (out[i], out[(i + 1) % out.len()]);
            let (low, high) = (a[1].min(b[1]), a[1].max(b[1]));
            if a[1] == b[1] || p[1] < low || p[1] > high {
                return None;
            }
            let x = a[0] + (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]);
            (x <= p[0]).then_some((i, x.round()))
        });
        let Some((i, x)) = hit.max_by(|a, b| a.1.total_cmp(&b.1)) else { continue };
        let mut round = vec![[x, p[1]]];
        round.extend((0..=h.len()).map(|k| h[(from + k) % h.len()]));
        round.push([x, p[1]]);
        out.splice(i + 1..i + 1, round);
    }
    out.dedup();
    out
}

impl Doc {
    fn own_line(&self, id: u64) -> R<(Raw, Sexpr)> {
        let t = self.get(id)?;
        if t.parent != KB_NONE {
            return Err("That belongs to a footprint".into());
        }
        Ok((t, self.expression(t)?))
    }
    /// Other copper that sits on this joint of two tracks, so that it cannot move away from there.
    fn crowded(&self, at: XY, layer: &str, two: [u64; 2]) -> R<bool> {
        let layers: Vec<i32> = self.layers.iter().filter(|l| l.name == layer).map(|l| l.id).collect();
        let hits = read(16, |p, n, want| unsafe { api().kb_hit_test(self.h, at[0] as i64, at[1] as i64, 0, layers.as_ptr(), layers.len(), p, n, want) })?;
        let net = |t: &Raw| self.text_at(t.net_off, t.net_len).map(str::to_owned);
        let own = net(&self.get(two[0])?)?;
        for i in hits {
            let t = self.items[i as usize];
            if matches!(t.kind, KB_ITEM_TRACK | KB_ITEM_VIA | KB_ITEM_PAD) && !two.contains(&self.ids[i as usize]) && net(&t)? == own {
                return Ok(true);
            }
        }
        Ok(false)
    }
    pub(super) fn cut_corners(&self, ids: &[u64], how: Corner) -> R<(Batch, Tally)> {
        let least = match how {
            Corner::Fillet { radius: v } | Corner::Dogbone { radius: v } | Corner::Chamfer { setback: v } => v,
            Corner::Extend => 1.,
        };
        if !(least >= 1e-6 && least < 1e4) {
            return Err("Type a length above zero".into());
        }
        let mut lines: Vec<Line> = vec![];
        let mut apart = vec![];
        for &id in ids {
            let (_, n) = self.own_line(id)?;
            match n.key() {
                "gr_line" | "segment" => {
                    let track = n.key() == "segment";
                    if track && !matches!(how, Corner::Fillet { .. }) {
                        continue;
                    }
                    let (Some(a), Some(b)) = (n.xy("start"), n.xy("end")) else { continue };
                    lines.push(Line { node: n, id, was: Some(id), seg: Some([nm(a), nm(b)]), changed: false, track });
                }
                "gr_rect" | "gr_poly" => {
                    let v = drawn(&n)?.unwrap_or_default();
                    apart.push(id);
                    for i in 0..v.len() {
                        lines.push(Line { node: n.clone(), id, was: None, seg: Some([v[i], v[(i + 1) % v.len()]]), changed: true, track: false });
                    }
                }
                _ => {}
            }
        }
        lines.retain(|l| l.seg.is_some_and(|s| s[0] != s[1]));
        if how == Corner::Extend && lines.len() != 2 {
            return Err("Select two lines to extend".into());
        }
        if lines.len() < 2 {
            return Err("Select lines or tracks that meet, or a rectangle or outline".into());
        }
        let (mut tally, mut new, mut born) = (Tally::default(), vec![], vec![]);
        // Only lines with an end in the same place come together. Each corner is met once.
        let mut ends: HashMap<[i64; 2], Vec<usize>> = HashMap::new();
        for (i, l) in lines.iter().enumerate() {
            l.seg.iter().flatten().for_each(|p| ends.entry(p.map(|v| v as i64)).or_default().push(i));
        }
        let mut pairs: Vec<(usize, usize, XY)> = vec![];
        for (at, there) in &ends {
            for (k, &i) in there.iter().enumerate() {
                pairs.extend(there[k + 1..].iter().filter(|j| **j != i).map(|&j| (i, j, at.map(|v| v as f64))));
            }
        }
        pairs.sort_by_key(|p| (p.0, p.1));
        if how == Corner::Extend {
            if let Some(two) = extended(lines[0].seg.unwrap_or_default(), lines[1].seg.unwrap_or_default()) {
                for (l, seg) in lines.iter_mut().zip(two) {
                    l.changed |= l.seg != Some(seg);
                    l.seg = Some(seg);
                }
                tally.made = 1;
            }
            pairs.clear();
        }
        for (i, j, c) in pairs {
            let (Some(a), Some(b)) = (lines[i].seg, lines[j].seg) else { continue };
            // An earlier corner may have moved the end.
            if !a.contains(&c) || !b.contains(&c) || lines[i].track != lines[j].track {
                continue;
            }
            let layer = |k: usize| super::exposed::copper(&lines[k].node).unwrap_or_default();
            if lines[i].track && layer(i) != layer(j) {
                continue;
            }
            let other = |s: Seg| if s[0] == c { s[1] } else { s[0] };
            let (u, v) = (sub(other(a), c), sub(other(b), c));
            if cross(u, v).abs() <= 1e-9 * len(u) * len(v) || other(a) == other(b) {
                tally.failed += usize::from(matches!(how, Corner::Dogbone { .. }));
                continue;
            }
            if let (true, Some(x), Some(y)) = (lines[i].track, lines[i].was, lines[j].was) {
                if self.crowded(c, &layer(i), [x, y])? {
                    tally.failed += 1;
                    continue;
                }
            }
            let Some(done) = cut(c, other(a), other(b), how) else {
                tally.failed += 1;
                continue;
            };
            tally.made += 1;
            tally.slots += usize::from(!done.slots.is_empty());
            let like = &lines[i].node;
            let old = new.len();
            new.push(piece(like, done.piece.0, done.piece.1, done.piece.2));
            new.extend(done.slots.iter().map(|s| piece(like, s[0], None, s[1])));
            born.extend(new[old..].iter().filter_map(board_edits::identity).map(|u| u.arg(0)).zip(std::iter::repeat(lines[i].id)));
            for (k, seg, end) in [(i, a, done.ends[0]), (j, b, done.ends[1])] {
                let now = if seg[0] == c { [end, seg[1]] } else { [seg[0], end] };
                lines[k].seg = Some(now).filter(|s| s[0] != s[1]);
                lines[k].changed = true;
            }
        }
        if tally.made == 0 {
            return Err(match how {
                Corner::Extend => "The lines meet already, or run side by side",
                _ if tally.failed > 0 => "That does not fit any of these corners",
                _ => "No two of these lines end in the same place",
            }
            .into());
        }
        let mut batch = Batch::default();
        let mut gone = apart;
        for l in lines {
            match (l.seg, l.was) {
                (Some([a, b]), None) => {
                    let n = piece(&l.node, a, None, b);
                    batch.born.extend(board_edits::identity(&n).map(|u| (u.arg(0), l.id)));
                    batch.put.push(n);
                }
                (Some(seg), Some(_)) if l.changed => {
                    let mut n = l.node;
                    set_ends(&mut n, seg);
                    batch.put.push(n);
                }
                (None, Some(id)) => gone.push(id),
                _ => {}
            }
        }
        batch.put.extend(new);
        batch.born.extend(born);
        for id in self.groups.deletion(&gone) {
            batch.gone.push(self.get(id)?);
        }
        Ok((batch, tally))
    }

    /// A track in two at the place on it nearest to `at`, or where a line of the grid through
    /// `grid` crosses it.
    pub(super) fn break_track(&self, id: u64, at: XY, grid: Option<XY>) -> R<Batch> {
        let (_, n) = self.own_line(id)?;
        let xy = |k: &str| n.xy(k).map(nm);
        let ("segment" | "arc", Some(a), Some(b)) = (n.key(), xy("start"), xy("end")) else {
            return Err("Select one track first".into());
        };
        if a == b {
            return Err("This track has no length".into());
        }
        units(at[0])?;
        units(at[1])?;
        let at = nm(at);
        let round = xy("mid").and_then(|m| center([a, m, b]).map(|c| (m, c)));
        let turn = |p: XY, c: XY| (p[1] - c[1]).atan2(p[0] - c[0]);
        // How far along the arc a place is, from 0 at its start to 1 at its end.
        let share = |p: XY, m: XY, c: XY| {
            let to = |p: XY| (turn(p, c) - turn(a, c)).rem_euclid(TAU);
            let whole = to(b);
            match to(p) {
                _ if p == a => 0.,
                t if to(m) <= whole => t / whole,
                t => (TAU - t) / (TAU - whole),
            }
        };
        let mut places: Vec<XY> = vec![];
        match round {
            Some((m, c)) => {
                let r = len(sub(a, c));
                let on = |p: XY| (0. ..=1.).contains(&share(p, m, c));
                if let Some(g) = grid.map(nm) {
                    for way in [[1., 0.], [0., 1.], [1., 1.], [1., -1.]] {
                        let (w, f) = ([way[0] / len(way), way[1] / len(way)], sub(g, c));
                        let (h, k) = (dot(f, w), dot(f, f) - r * r);
                        let root = (h * h - k).sqrt();
                        places.extend([-h - root, -h + root].into_iter().filter(|t| t.is_finite()).map(|t| [(g[0] + w[0] * t).round(), (g[1] + w[1] * t).round()]).filter(|p| on(*p)));
                    }
                }
                if places.is_empty() && len(sub(at, c)) > 0. {
                    places.extend(Some(along(c, sub(at, c), r)).filter(|p| on(*p)));
                }
            }
            None => {
                let v = sub(b, a);
                if let Some(g) = grid.map(nm) {
                    for w in [[1., 0.], [0., 1.], [1., 1.], [1., -1.]] {
                        let t = cross(sub(g, a), w) / cross(v, w);
                        if t.is_finite() && (0. ..=1.).contains(&t) {
                            places.push([(a[0] + v[0] * t).round(), (a[1] + v[1] * t).round()]);
                        }
                    }
                }
                if places.is_empty() {
                    let t = (dot(sub(at, a), v) / dot(v, v)).clamp(0., 1.);
                    places.push([(a[0] + v[0] * t).round(), (a[1] + v[1] * t).round()]);
                }
            }
        }
        let near = grid.map_or(at, nm);
        places.sort_by(|p, q| len(sub(*p, near)).total_cmp(&len(sub(*q, near))));
        let p = places.first().copied().ok_or("Point at the track where it is to break")?;
        let half = n.get("width").and_then(|w| w.num(0)).unwrap_or(0.) * 5e5;
        let end = |e: XY| len(sub(p, e)) < 2. || len(sub(at, e)) < half || len(sub(at, e)) < len(sub(p, near));
        if end(a) || end(b) {
            return Err("Point at the middle of the track, away from its ends".into());
        }
        let mut two = [n.clone(), n];
        for (n, [from, to]) in two.iter_mut().zip([[a, p], [p, b]]) {
            set_ends(n, [from, to]);
            if let Some((m, c)) = round {
                let (s, e) = (share(from, m, c), share(to, m, c));
                let whole = {
                    let d = (turn(b, c) - turn(a, c)).rem_euclid(TAU);
                    if (turn(m, c) - turn(a, c)).rem_euclid(TAU) <= d { d } else { d - TAU }
                };
                n.set(list("mid", mm_of(turned(a, c, whole * (s + e) / 2.)).map(num)));
            }
        }
        placement::renew(&mut two[1]);
        let born = board_edits::identity(&two[1]).map(|u| (u.arg(0), id)).into_iter().collect();
        Ok(Batch { put: two.into(), born, ..Batch::default() })
    }

    /// Drawn outlines, rectangles and circles as one: together, the largest without the others, or
    /// what they have in common.
    pub(super) fn put_together(&self, ids: &[u64], how: Together) -> R<Batch> {
        let mut all: Vec<(u64, Sexpr, Vec<Area>)> = vec![];
        for &id in ids {
            let (_, n) = self.own_line(id)?;
            let round = match n.key() {
                "gr_circle" => n.xy("center").zip(n.xy("end")).map(|(c, e)| {
                    let (c, r) = (nm(c), len(sub(nm(e), nm(c))).round());
                    let [a, m] = [r, -r].map(|r| mm_of([c[0] + r, c[1]]));
                    straightened(a, m, a).into_iter().map(nm).collect::<Vec<_>>()
                }),
                _ => drawn(&n)?,
            };
            let Some(v) = round else { continue };
            let v = v.into_iter().map(|p| super::zone_shapes::point(mm_of(p))).collect::<R<Vec<_>>>()?;
            all.push((id, n, combine(&[vec![v]], &[], OverlayRule::Subject)));
        }
        if all.len() < 2 {
            return Err("Select two or more outlines, rectangles or circles".into());
        }
        let total = |a: &Vec<Area>| a.iter().map(size).sum::<f64>();
        if how == Together::Subtract {
            let most = (0..all.len()).max_by(|&i, &j| total(&all[i].2).total_cmp(&total(&all[j].2)).then(j.cmp(&i))).unwrap_or(0);
            all.swap(0, most);
        }
        let mut area = all[0].2.clone();
        for (_, _, other) in &all[1..] {
            area = combine(&area, other, match how {
                Together::Merge => OverlayRule::Union,
                Together::Subtract => OverlayRule::Difference,
                Together::Intersect => OverlayRule::Intersect,
            });
        }
        area.retain(|a| size(a) >= 1e6);
        if area.is_empty() {
            return Err(if how == Together::Intersect { "They have nothing in common" } else { "Nothing would be left" }.into());
        }
        let mut batch = Batch::default();
        for one in area {
            let v: Vec<XY> = joined(one).into_iter().map(mm_of).collect();
            let mut n = all[0].1.clone();
            n.items_mut()[0] = atom("gr_poly");
            n.items_mut().retain(|c| !matches!(c.key(), "start" | "end" | "center" | "radius" | "pts"));
            n.items_mut().insert(1, pts(&v));
            placement::renew(&mut n);
            batch.put.push(n);
        }
        for id in self.groups.deletion(&all.iter().map(|a| a.0).collect::<Vec<_>>()) {
            batch.gone.push(self.get(id)?);
        }
        Ok(batch)
    }
}

#[cfg(test)]
#[path = "corner_cuts_tests.rs"]
mod tests;
