//! Outset Items: a drawing around each drawing and pad, or inside it, as in `KiCad`'s
//! `OUTSET_ROUTINE`. The same for a board and for a footprint in its library.
use super::convert::{Ring, Side, drawn, pts, rounded, width};
use super::corner_cuts::{along, center, len, mm_of, nm, sub, turned};
use super::pads::{CIRCLE, Copper, OVAL, RECT, ROUNDED};
use super::board_edits::Batch;
use super::*;
use crate::editors::sexpr::{Sexpr, atom, list, num, quote};
use std::f64::consts::{PI, TAU};

/// How it is drawn. Lengths are in mm.
#[derive(Clone)]
pub struct How<'a> {
    /// Less than zero for inside.
    pub by: f64,
    pub round: bool,
    /// None for that of the original.
    pub layer: Option<&'a str>,
    /// None for that of the original.
    pub width: Option<f64>,
    /// Rectangles grow until they are on this grid.
    pub grid: Option<f64>,
    /// The line width on a layer where the original has none.
    pub usual: &'a dyn Fn(&str) -> f64,
}
impl How<'_> {
    pub fn check(&self) -> R<()> {
        let within = |v: f64, least: f64| v.is_finite() && v >= least && v <= 1000.;
        if !within(self.by, -1000.) {
            return Err("The distance is at most 1000 mm".into());
        }
        if self.width.is_some_and(|w| !within(w, 1e-6)) {
            return Err("Type a line width above zero".into());
        }
        if self.grid.is_some_and(|g| !within(g, 1e-6)) {
            return Err("Type a grid above zero".into());
        }
        Ok(())
    }
}

/// What gets something around it.
#[derive(Clone, Debug)]
pub enum Source {
    /// `gr_rect`, `fp_line` and so on.
    Drawing(Sexpr),
    Pad(Copper),
}

enum Around {
    Ring(Ring),
    Circle(XY, f64),
    Rect(XY, XY),
}

/// From the top left to the bottom right, out to the grid.
fn on_grid([lo, hi]: [XY; 2], grid: Option<f64>) -> [XY; 2] {
    match grid.map(|g| (g * 1e6).round()).filter(|g| *g > 0.) {
        Some(g) => [lo.map(|v| (v / g).floor() * g), hi.map(|v| (v / g).ceil() * g)],
        None => [lo, hi],
    }
}
fn disc(c: XY, r: f64, round: bool, grid: Option<f64>) -> Option<Around> {
    if r <= 0. {
        return None;
    }
    let [lo, hi] = on_grid([c.map(|v| v - r), c.map(|v| v + r)], grid);
    Some(if round { Around::Circle(c, r) } else { Around::Rect(lo, hi) })
}
/// What lies `by` nm around a drawing, or inside it when less than nothing. None when nothing would be left.
fn around(n: &Sexpr, by: f64, round: bool, grid: Option<f64>) -> Option<Around> {
    let xy = |k: &str| n.xy(k).map(nm);
    match n.key().split_once('_').filter(|k| matches!(k.0, "gr" | "fp"))?.1 {
        "rect" => {
            let (a, b) = (xy("start")?, xy("end")?);
            let (l, h) = ([a[0].min(b[0]) - by, a[1].min(b[1]) - by], [a[0].max(b[0]) + by, a[1].max(b[1]) + by]);
            if h[0] <= l[0] || h[1] <= l[1] {
                return None;
            }
            let [l, h] = on_grid([l, h], grid);
            let own = n.get("radius").and_then(|r| r.num(0)).map_or(0., |r| (r * 1e6).round());
            let r = if round { (own + by).max(0.) } else { own };
            Some(if r > 0. { Around::Ring(halves(rounded(l, h, r))) } else { Around::Rect(l, h) })
        }
        "circle" => {
            let c = xy("center")?;
            let r = len(sub(xy("end")?, c)).round() + by;
            disc(c, r, round, grid)
        }
        "line" if by > 0. => {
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
        "arc" if by > 0. => {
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
/// The same around the copper of a pad on one layer. None for a shape that `KiCad` has none for either.
fn around_pad(pad: &Copper, face: &pads::Face, by: f64, round: bool, grid: Option<f64>) -> Option<Around> {
    let at = nm(pad.at);
    let turn = -pad.angle.to_radians();
    let size = nm(face.size);
    let off = nm(face.offset);
    if face.shape == CIRCLE {
        // KiCad does not turn the offset of a round pad with it.
        let c = turned([at[0] + off[0], at[1] + off[1]], at, turn);
        return disc(c, (size[0] / 2.).trunc() + by, round, grid);
    }
    let own = match face.shape {
        RECT => 0.,
        ROUNDED => (size[0].min(size[1]) * face.radius).round(),
        OVAL => (size[0].min(size[1]) / 2.).trunc(),
        _ => return None,
    };
    let lo = [0, 1].map(|i| at[i] - (size[i] / 2.).trunc() + off[i] - by);
    let hi = [0, 1].map(|i| lo[i] + size[i] + 2. * by);
    if hi[0] <= lo[0] || hi[1] <= lo[1] {
        return None;
    }
    let k = if round { (own + by).max(0.) } else { 0. };
    let (w, h) = (hi[0] - lo[0], hi[1] - lo[1]);
    if k > 0. && w == h && 2. * k >= w {
        return Some(Around::Circle(turned([lo[0] + k, lo[1] + k], at, turn), k));
    }
    let straight = pad.angle.rem_euclid(90.) == 0.;
    let there = |p: XY| turned(p, at, turn);
    // KiCad leaves pads off the grid.
    let (lo, hi, there): (XY, XY, &dyn Fn(XY) -> XY) = if straight && grid.is_some() {
        let (p, q) = (there(lo), there(hi));
        let [lo, hi] = on_grid([[p[0].min(q[0]), p[1].min(q[1])], [p[0].max(q[0]), p[1].max(q[1])]], grid);
        (lo, hi, &|p| p)
    } else {
        (lo, hi, &there)
    };
    Some(Around::Ring(halves(rounded(lo, hi, k)).into_iter().map(|s| Side { a: there(s.a), mid: s.mid.map(there), b: there(s.b) }).collect()))
}

/// Two quarters of a circle that meet are one half, as at the ends of an oval.
fn halves(mut ring: Ring) -> Ring {
    let mut i = 0;
    while i < ring.len() && ring.len() > 2 {
        let next = (i + 1) % ring.len();
        if ring[i].mid.is_some() && ring[next].mid.is_some() {
            ring[i] = Side { a: ring[i].a, mid: Some(ring[i].b), b: ring[next].b };
            ring.remove(next);
        }
        i += 1;
    }
    ring
}

/// As it goes into the file. `kind` is `gr_` or `fp_`.
fn nodes(shape: Around, kind: &str, layer: &str, wide: f64) -> Vec<Sexpr> {
    let at = |k: &str, p: XY| list(k, mm_of(p).map(num));
    let (key, body) = match shape {
        // With arcs it is made of lines, as in KiCad; without, it is an outline.
        Around::Ring(r) if r.iter().any(|s| s.mid.is_some()) => {
            let one = |s| {
                let mut n = drawn(s, layer, wide, None, false);
                let key = n.key().replacen("gr_", kind, 1);
                n.items_mut()[0] = atom(&key);
                n
            };
            return r.into_iter().filter(|s| s.a != s.b).map(one).collect();
        }
        Around::Ring(r) => ("poly", vec![pts(&r)]),
        Around::Circle(c, r) => ("circle", vec![at("center", c), at("end", [c[0] + r, c[1]])]),
        Around::Rect(a, b) => ("rect", vec![at("start", a), at("end", b)]),
    };
    let mut n = list(&format!("{kind}{key}"), body);
    n.items_mut().extend([
        list("stroke", [list("width", [num(wide)]), list("type", [atom("solid")])]),
        list("fill", [atom("no")]),
        list("layer", [quote(layer)]),
        placement::fresh(),
    ]);
    vec![n]
}

/// What is drawn around this one; nothing when that cannot be. `kind` is `gr_` or `fp_`.
pub fn outset(source: &Source, how: &How, kind: &str) -> Vec<Sexpr> {
    let by = (how.by * 1e6).round();
    match source {
        Source::Drawing(n) => {
            let Some(shape) = around(n, by, how.round, how.grid) else { return vec![] };
            let own = n.get("layer").map(|l| l.arg(0)).unwrap_or_default();
            let layer = how.layer.unwrap_or(&own);
            nodes(shape, kind, layer, how.width.or_else(|| width(n)).unwrap_or_else(|| (how.usual)(layer)))
        }
        Source::Pad(pad) => {
            let mut out: Vec<Sexpr> = vec![];
            let bare = |n: &Sexpr| Sexpr::List(n.items().iter().filter(|c| c.key() != "uuid").cloned().collect());
            for (own, face) in &pad.faces {
                let Some(shape) = around_pad(pad, face, by, how.round, how.grid) else { continue };
                let layer = how.layer.unwrap_or(own);
                let new = nodes(shape, kind, layer, how.width.unwrap_or_else(|| (how.usual)(layer)));
                // All its layers can be alike.
                for n in new {
                    if !out.iter().any(|o| bare(o) == bare(&n)) {
                        out.push(n);
                    }
                }
            }
            out
        }
    }
}

impl Doc {
    /// What `outset` can go around: a drawing, or the pads of a footprint with their numbers.
    pub(super) fn outset_sources(&self, id: u64) -> R<Vec<(String, Source)>> {
        if pieces::is_pad(id) {
            let (part, place) = self.pad_place(id)?;
            return Ok(self.outset_sources(part)?.into_iter().nth(place).into_iter().collect());
        }
        if pieces::is_piece(id) {
            return Ok(vec![]);
        }
        let t = self.get(id)?;
        if self.kind != KB_DOC_BOARD {
            return Err("This works on a board".into());
        }
        if t.kind == KB_ITEM_FOOTPRINT {
            return Ok(self.coppers(id)?.into_iter().map(|(number, c)| (number, Source::Pad(c))).collect());
        }
        let n = self.expression(t)?;
        Ok(if t.parent == KB_NONE && n.key().starts_with("gr_") { vec![(String::new(), Source::Drawing(n))] } else { vec![] })
    }
    /// These are drawn, and the originals go.
    pub(super) fn draw_outset(&self, made: &[String], gone: &[u64]) -> R<Batch> {
        let mut batch = Batch::default();
        for text in made {
            let n = crate::editors::sexpr::parse(text).map_err(|_| "The new drawing cannot be read")?;
            if !n.key().starts_with("gr_") {
                return Err("Only drawings go around something".into());
            }
            self.known_layer(&n.get("layer").map(|l| l.arg(0)).unwrap_or_default())?;
            batch.put.push(n);
        }
        if batch.put.is_empty() {
            return Err("There is nothing to draw".into());
        }
        for id in self.groups.deletion(gone) {
            batch.gone.push(self.get(id)?);
        }
        batch.made = (0..batch.put.len()).collect();
        Ok(batch)
    }
}

#[cfg(test)]
#[path = "outset_tests.rs"]
mod tests;
