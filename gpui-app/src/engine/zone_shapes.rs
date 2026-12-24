//! Zones made one, cut in pieces and copied, by KiCad's rules.
use super::board_edits::{Batch, shift};
use super::figures::{ZoneLine, pts};
use super::*;
use crate::editors::sexpr::{Sexpr, list, quote};
use i_overlay::{
    core::{fill_rule::FillRule, overlay::Overlay, overlay_rule::OverlayRule},
    i_float::int::point::IntPoint,
};

/// In KiCad's nanometres, which are exact.
pub(super) type Point = IntPoint<i32>;
/// An outline and the holes after it.
pub(super) type Area = Vec<Vec<Point>>;

/// Why a zone stays out when others become one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Apart {
    Net,
    Kind,
    Layers,
    Away,
}
impl Apart {
    pub fn why(self) -> &'static str {
        match self {
            Self::Net => "on another net",
            Self::Kind => "a rule area beside copper",
            Self::Layers => "on other layers",
            Self::Away => "not touching the others",
        }
    }
}
/// Zones that can become one, in the place of the first here, and those that stay out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Merging {
    pub ids: Vec<u64>,
    pub left: Vec<(u64, Apart)>,
}

/// Around the zone that brings most together; the earliest of those. KiCad takes any one.
fn best(zones: &[(&ZoneLine, String)]) -> Merging {
    let mut found: Option<Merging> = None;
    let mut seen = std::collections::HashSet::new();
    for i in 0..zones.len() {
        if seen.contains(&zones[i].0.id) {
            continue;
        }
        let mut order = zones.to_vec();
        order[..=i].rotate_right(1);
        let one = sort_out(&order);
        seen.extend(one.ids.iter().copied());
        if found.as_ref().is_none_or(|f| one.ids.len() > f.ids.len()) {
            found = Some(one);
        }
    }
    found.unwrap_or_default()
}
/// Around the first.
fn sort_out(zones: &[(&ZoneLine, String)]) -> Merging {
    let mut out = Merging::default();
    let Some((first, net)) = zones.first() else { return out };
    let mut taken = vec![*first];
    let mut rest = vec![];
    let layers = |z: &ZoneLine| z.layers.iter().cloned().collect::<std::collections::BTreeSet<_>>();
    for (z, its) in &zones[1..] {
        let why = match () {
            _ if its != net => Apart::Net,
            _ if z.rule != first.rule => Apart::Kind,
            _ if layers(z) != layers(first) => Apart::Layers,
            _ => {
                rest.push(*z);
                continue;
            }
        };
        out.left.push((z.id, why));
    }
    // One may touch only another that came in after it.
    while let Some(i) = rest.iter().position(|z| taken.iter().any(|t| crate::editors::corners::meet(&t.outline, &z.outline))) {
        taken.push(rest.remove(i));
    }
    out.left.extend(rest.iter().map(|z| (z.id, Apart::Away)));
    out.ids = taken.iter().map(|z| z.id).collect();
    out
}

pub(super) fn point(p: XY) -> R<Point> {
    let n = |v| i32::try_from(units(v)?).map_err(|_| "Coordinate out of range".to_string());
    Ok(Point::new(n(p[0])?, n(p[1])?))
}
pub(super) fn place(p: Point) -> XY {
    [p.x as f64 / 1e6, p.y as f64 / 1e6]
}

/// An arc as the straight pieces that KiCad takes for it (`SHAPE_ARC::ConvertToPolyline`), without its end.
pub(super) fn straightened(a: XY, m: XY, b: XY) -> Vec<XY> {
    // A fifth of what it takes for boards elsewhere, `getArcPolygonizationMaxError`.
    straightened_within(a, m, b, 1000.)
}
/// The same, off the arc by no more than `error` in nm.
pub(super) fn straightened_within(a: XY, m: XY, b: XY, error: f64) -> Vec<XY> {
    let [a, m, b] = [a, m, b].map(|p| p.map(|v| (v * 1e6).round()));
    let (p, q) = ([m[0] - a[0], m[1] - a[1]], [b[0] - a[0], b[1] - a[1]]);
    let d = 2. * (p[0] * q[1] - p[1] * q[0]);
    let start = a.map(|v| v / 1e6);
    let whole = a == b;
    let sagitta = if whole { f64::INFINITY } else { (d / 2.).abs() / q[0].hypot(q[1]) };
    if !whole && (d == 0. || sagitta < error / 2.) {
        return vec![start];
    }
    let c = if whole {
        [(a[0] + m[0]) / 2., (a[1] + m[1]) / 2.]
    } else {
        let (s, t) = (p[0] * p[0] + p[1] * p[1], q[0] * q[0] + q[1] * q[1]);
        [a[0] + (q[1] * s - p[1] * t) / d, a[1] + (p[0] * t - q[0] * s) / d].map(f64::round)
    };
    let mut r = (a[0] - c[0]).hypot(a[1] - c[1]);
    if r < error / 2. {
        return vec![start];
    }
    let angle = |p: XY| (p[1] - c[1]).atan2(p[0] - c[0]);
    let from = angle(a);
    let turn = std::f64::consts::TAU;
    let (mid, end) = ((angle(m) - from).rem_euclid(turn), (angle(b) - from).rem_euclid(turn));
    let sweep = if whole { turn } else if mid < end { end } else { end - turn };
    let parts = |r: f64| (2. * (1. - error / r.floor().max(1.)).max(-1.).acos()).min(turn / 8.);
    let n = ((sweep.abs() / parts(r)).round()).max(2.);
    // The pieces lie on both sides of the arc, half of the error each.
    let round = (n * turn / sweep.abs()).floor().max(3.);
    let over = 1. - (std::f64::consts::PI / round).cos();
    r += (r.floor() * over / (1. - over)).round() / 2.;
    let mut out = vec![start];
    for i in 0..n as usize {
        let t = from + sweep * (2 * i + 1) as f64 / (2. * n);
        out.push([(c[0] + r * t.cos()).round() / 1e6, (c[1] + r * t.sin()).round() / 1e6]);
    }
    out
}
pub(super) fn outline(n: &Sexpr) -> R<Vec<Point>> {
    let mut out = vec![];
    for p in &n.get("pts").ok_or("The zone has no outline")?.items()[1..] {
        match (p.key(), p.xy("start"), p.xy("mid"), p.xy("end")) {
            ("arc", Some(a), Some(m), Some(b)) => {
                out.extend(straightened(a, m, b).into_iter().map(point).collect::<R<Vec<_>>>()?);
                out.push(point(b)?);
            }
            _ => out.push(point([p.num(0).ok_or("Invalid outline")?, p.num(1).ok_or("Invalid outline")?])?),
        }
    }
    out.dedup();
    Ok(out)
}

pub(super) fn combine(a: &[Area], b: &[Area], rule: OverlayRule) -> Vec<Area> {
    Overlay::from_subj_and_clip(a, b).overlay(rule, FillRule::NonZero)
}
/// What a zone covers, whichever way round its outline and its holes are written.
pub(super) fn covered(n: &Sexpr) -> R<Vec<Area>> {
    let mut all = n.all("polygon").map(outline).collect::<R<Vec<_>>>()?;
    if all.is_empty() {
        return Err("The zone has no outline".into());
    }
    // One by one: two holes that overlap, each written another way round, would cancel out.
    let holes = all.split_off(1);
    let whole = combine(&[all], &[], OverlayRule::Subject);
    Ok(holes.into_iter().fold(whole, |area, hole| combine(&area, &[vec![hole]], OverlayRule::Difference)))
}
pub(super) fn size(a: &Area) -> f64 {
    let one = |v: &Vec<Point>| (0..v.len()).map(|i| (v[i], v[(i + 1) % v.len()])).map(|(p, q)| p.x as f64 * q.y as f64 - q.x as f64 * p.y as f64).sum::<f64>().abs() / 2.;
    a.first().map_or(0., one) - a[1..].iter().map(one).sum::<f64>()
}
/// Whether two of its sides touch that do not follow each other: it hangs together at a point only.
fn pinched(area: &Area) -> bool {
    let mut sides: Vec<(usize, usize, usize, Point, Point)> = vec![];
    for (c, v) in area.iter().enumerate() {
        sides.extend((0..v.len()).map(|i| (c, i, v.len(), v[i], v[(i + 1) % v.len()])));
    }
    sides.sort_by_key(|s| s.3.x.min(s.4.x));
    let turn = |a: Point, b: Point, p: Point| {
        let d = |p: i32, q: i32| i128::from(p) - i128::from(q);
        (d(b.x, a.x) * d(p.y, a.y) - d(b.y, a.y) * d(p.x, a.x)).signum()
    };
    let on = |a: Point, b: Point, p: Point| turn(a, b, p) == 0 && (a.x.min(b.x)..=a.x.max(b.x)).contains(&p.x) && (a.y.min(b.y)..=a.y.max(b.y)).contains(&p.y);
    for (k, &(c, i, n, a, b)) in sides.iter().enumerate() {
        for &(d, j, _, p, q) in sides[k + 1..].iter().take_while(|s| s.3.x.min(s.4.x) <= a.x.max(b.x)) {
            if c == d && ((i + 1) % n == j || (j + 1) % n == i) || a.y.max(b.y) < p.y.min(q.y) || p.y.max(q.y) < a.y.min(b.y) {
                continue;
            }
            let crossing = turn(a, b, p) * turn(a, b, q) < 0 && turn(p, q, a) * turn(p, q, b) < 0;
            if crossing || on(a, b, p) || on(a, b, q) || on(p, q, a) || on(p, q, b) {
                return true;
            }
        }
    }
    false
}

fn reshape(n: &mut Sexpr, area: &Area) -> R<()> {
    let items = n.items_mut();
    let at = items.iter().position(|c| c.key() == "polygon").ok_or("The zone has no outline")?;
    items.retain(|c| c.key() != "polygon");
    let all = area.iter().map(|v| list("polygon", [pts(&v.iter().copied().map(place).collect::<Vec<_>>())]));
    items.splice(at..at, all);
    Ok(())
}
pub(super) fn empty(n: &mut Sexpr) {
    n.items_mut().retain(|c| !matches!(c.key(), "filled_polygon" | "fill_segments"));
    if let Some(fill) = n.get_mut("fill").filter(|f| f.arg(0) == "yes") {
        fill.items_mut().remove(1);
    }
}
/// `name`, or with the next free number after it, as KiCad gives them.
fn free_name(name: &str, taken: &[String]) -> String {
    let used = |n: &str| taken.iter().any(|t| t == n);
    if name.is_empty() || !used(name) {
        return name.into();
    }
    let root = match name.rsplit_once('_') {
        Some((root, end)) if !end.is_empty() && end.bytes().all(|b| b.is_ascii_digit()) => root,
        _ => name,
    };
    (1..).map(|i| format!("{root}_{i}")).find(|n| !used(n)).expect("numbers do not end")
}

impl Doc {
    pub(super) fn merging(&mut self, ids: &[u64]) -> R<Merging> {
        let zones = self.zones()?;
        let mut picked = vec![];
        for z in ids.iter().filter_map(|id| zones.iter().find(|z| z.id == *id)) {
            let net = self.properties(z.id)?.into_iter().find(|p| p.0 == "Net").map(|p| p.1);
            picked.push((z, net.unwrap_or_default()));
        }
        Ok(best(&picked))
    }
    /// A zone of the board itself. KiCad looks after teardrops, and a footprint after its own.
    fn board_zone(&self, id: u64) -> R<Sexpr> {
        let t = self.get(id)?;
        let n = self.expression(t)?;
        if n.key() != "zone" || t.parent != KB_NONE || n.get("attr").is_some_and(|a| a.get("teardrop").is_some()) {
            return Err("That is not a zone of the board".into());
        }
        Ok(n)
    }
    /// All as one in the place of the first, with its settings and the highest priority of them.
    pub(super) fn merge_zones(&mut self, ids: &[u64]) -> R<Batch> {
        let all = ids.iter().map(|id| self.board_zone(*id)).collect::<R<Vec<_>>>()?;
        let found = self.merging(ids)?;
        if let Some((_, why)) = found.left.first() {
            return Err(format!("Zones that are {} cannot become one", why.why()));
        }
        if found.ids.len() < 2 || found.ids.len() != ids.len() {
            return Err("Select two or more zones that touch".into());
        }
        let mut area = covered(&all[0])?;
        for n in &all[1..] {
            area = combine(&area, &covered(n)?, OverlayRule::Union);
        }
        let [area] = &area[..] else { return Err("The zones do not overlap enough to become one".into()) };
        if pinched(area) {
            return Err("The zones do not overlap enough to become one".into());
        }
        let rank = |n: &Sexpr| n.get("priority").and_then(|p| p.arg(0).parse::<u32>().ok()).unwrap_or(0);
        let highest = all.iter().map(rank).max().unwrap_or(0);
        let mut n = all[0].clone();
        reshape(&mut n, area)?;
        if highest != rank(&n) {
            self.set_board_property(&mut n, "Priority", &highest.to_string())?;
        }
        let mut batch = Batch { put: vec![n], ..Batch::default() };
        for id in self.groups.deletion(&ids[1..]) {
            batch.gone.push(self.get(id)?);
        }
        Ok(batch)
    }
    /// Without what is inside `points`. The largest piece stays the zone it was; every other
    /// becomes one with the same settings. The copper is poured again.
    pub(super) fn cut_zone(&self, id: u64, points: &[XY]) -> R<Batch> {
        let n = self.board_zone(id)?;
        let hole = points.iter().copied().map(point).collect::<R<Vec<_>>>()?;
        let hole = combine(&[vec![hole]], &[], OverlayRule::Subject);
        let was = covered(&n)?;
        if hole.is_empty() || combine(&was, &hole, OverlayRule::Intersect).is_empty() {
            return Err("The cutout does not touch the zone".into());
        }
        let mut left = combine(&was, &hole, OverlayRule::Difference);
        // Rounding may leave specks beside a side that was cut along.
        left.retain(|a| size(a) >= 1e6);
        left.sort_by(|a, b| size(b).total_cmp(&size(a)));
        let mut batch = Batch { made: if left.is_empty() { vec![] } else { vec![0] }, ..Batch::default() };
        for (i, area) in left.iter().enumerate() {
            let mut piece = n.clone();
            empty(&mut piece);
            reshape(&mut piece, area)?;
            if i > 0 {
                placement::renew(&mut piece);
            }
            batch.put.push(piece);
        }
        if left.is_empty() {
            for id in self.groups.deletion(&[id]) {
                batch.gone.push(self.get(id)?);
            }
        }
        Ok(batch)
    }
    /// A second zone with the settings of this one and without copper: with its own outline or that
    /// of the first moved, and on `layer` alone when given.
    pub(super) fn copy_zone(&self, id: u64, delta: XY, points: Option<&[XY]>, layer: Option<&str>) -> R<Batch> {
        let mut n = self.board_zone(id)?;
        empty(&mut n);
        placement::renew(&mut n);
        if let Some(points) = points {
            let v = points.iter().copied().map(point).collect::<R<Vec<_>>>()?;
            if v.len() < 3 || combine(&[vec![v.clone()]], &[], OverlayRule::Subject).is_empty() {
                return Err("A zone needs three corners".into());
            }
            reshape(&mut n, &vec![v])?;
        }
        if delta != [0.; 2] {
            units(delta[0])?;
            units(delta[1])?;
            shift(&mut n, delta);
        }
        if let Some(layer) = layer {
            self.known_layer(layer)?;
            if n.get("keepout").is_none() && !layer.ends_with(".Cu") {
                return Err("Choose a copper layer for the zone".into());
            }
            let items = n.items_mut();
            let at = items.iter().position(|c| matches!(c.key(), "layer" | "layers")).ok_or("The zone has no layer")?;
            items[at] = list("layer", [quote(layer)]);
            // These say how it is hatched on the layers it had.
            items.retain(|c| c.key() != "property");
        }
        if let Some(name) = n.get("name").map(|c| c.arg(0)) {
            let mut taken = vec![];
            for z in self.zones()? {
                taken.extend(self.expression(self.get(z.id)?)?.get("name").map(|c| c.arg(0)));
            }
            n.set(list("name", [quote(&free_name(&name, &taken))]));
        }
        Ok(Batch { put: vec![n], ..Batch::default() })
    }
}

#[cfg(test)]
#[path = "zone_shapes_tests.rs"]
mod tests;
