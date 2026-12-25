//! Drawings of other programs, read from DXF and SVG and written as a board's or a sheet's own
//! items, in the text of a clipboard: placing them is a paste.
use crate::canvas::XY;
use crate::editors::corners::Oval;
use crate::editors::library::uuid;
use crate::editors::sexpr::{Sexpr, atom, list, num, quote};
use i_overlay::{core::fill_rule::FillRule, float::simplify::SimplifyShape};
use lyon::geom::{CubicBezierSegment, point};
use std::collections::BTreeMap;
use std::path::Path;

#[path = "drawing_dxf.rs"]
mod dxf;
#[path = "drawing_svg.rs"]
pub(super) mod svg;

type R<T> = Result<T, String>;

/// One stretch of an outline, in millimetres with y down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Bit {
    Line(XY, XY),
    /// Start, a point on the way, end.
    Arc(XY, XY, XY),
    Curve([XY; 4]),
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Words {
    pub text: String,
    pub at: XY,
    pub angle: f64,
    pub height: f64,
    pub width: f64,
    /// -1 left or top, 0 centre, 1 right or bottom.
    pub across: i8,
    pub along: i8,
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Shape {
    Bit(Bit),
    Circle(XY, f64),
    Ellipse(Oval),
    /// Closed outlines and what is inside them, by the even-odd or the winding rule.
    Area(Vec<Vec<Bit>>, bool),
    /// One closed stroke. Preserve its traversal even where it crosses itself.
    Outline(Vec<Bit>),
    Text(Words),
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Piece {
    pub shape: Shape,
    /// The width of the line. None is as the person wants it, 0 none.
    pub width: Option<f64>,
    pub filled: bool,
    pub layer: String,
    pub line_colour: Option<[u8; 3]>,
    pub fill_colour: Option<[u8; 3]>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Drawing {
    pub pieces: Vec<Piece>,
    /// Whether the file says how long its units are.
    pub sized: bool,
    /// It has lines without a width, and layers.
    pub dxf: bool,
    /// What cannot be brought in, by name.
    pub left_out: BTreeMap<String, usize>,
}

/// How a drawing becomes items.
pub(crate) struct Manner<'a> {
    pub board: bool,
    pub scale: f64,
    /// The place in the file, before scaling, that becomes 0, 0.
    pub origin: XY,
    /// For lines that have no width of their own.
    pub width: f64,
    /// The layer each layer of the file goes to. None leaves it out.
    pub layer: &'a dyn Fn(&str) -> Option<String>,
    /// Ends nearer than this are put together.
    pub gap: f64,
    /// The name of a group for all of it.
    pub group: Option<&'a str>,
}
#[derive(Debug)]
pub(crate) struct Made {
    pub items: Vec<Sexpr>,
    pub closed: usize,
    /// Ends of lines that nothing else reaches.
    pub loose: usize,
}

fn mix(a: XY, b: XY, t: f64) -> XY {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}
fn far(a: XY, b: XY) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}
/// Centre and radius of the circle through three points.
fn through(a: XY, b: XY, c: XY) -> Option<(XY, f64)> {
    let (p, q) = ([b[0] - a[0], b[1] - a[1]], [c[0] - a[0], c[1] - a[1]]);
    let d = 2. * (p[0] * q[1] - p[1] * q[0]);
    let (pp, qq) = (p[0] * p[0] + p[1] * p[1], q[0] * q[0] + q[1] * q[1]);
    if d.abs() < 1e-12 * (pp + qq) || pp + qq == 0. {
        return None;
    }
    let u = [(q[1] * pp - p[1] * qq) / d, (p[0] * qq - q[0] * pp) / d];
    Some(([a[0] + u[0], a[1] + u[1]], u[0].hypot(u[1])))
}

impl Bit {
    fn map(&self, f: impl Fn(XY) -> XY) -> Self {
        match *self {
            Self::Line(a, b) => Self::Line(f(a), f(b)),
            Self::Arc(a, m, b) => Self::Arc(f(a), f(m), f(b)),
            Self::Curve(p) => Self::Curve(p.map(f)),
        }
    }
    fn ends(&self) -> [XY; 2] {
        match *self {
            Self::Line(a, b) | Self::Arc(a, _, b) | Self::Curve([a, _, _, b]) => [a, b],
        }
    }
    fn set_end(&mut self, last: bool, to: XY) {
        match self {
            Self::Line(a, b) | Self::Arc(a, _, b) | Self::Curve([a, _, _, b]) => *if last { b } else { a } = to,
        }
    }
    /// The points after the start of lines that stay this near to it.
    fn flat(&self, near: f64, out: &mut Vec<XY>) {
        match *self {
            Self::Line(_, b) => out.push(b),
            Self::Curve([a, b, c, d]) => {
                let p = |p: XY| point(p[0], p[1]);
                CubicBezierSegment { from: p(a), ctrl1: p(b), ctrl2: p(c), to: p(d) }.for_each_flattened(near, &mut |l| out.push([l.to.x, l.to.y]));
            }
            Self::Arc(a, m, b) => {
                let Some((c, r)) = through(a, m, b) else { return out.push(b) };
                let turn = |from: XY, to: XY| ((to[1] - c[1]).atan2(to[0] - c[0]) - (from[1] - c[1]).atan2(from[0] - c[0])).rem_euclid(std::f64::consts::TAU);
                let whole = if turn(a, m) <= turn(a, b) { turn(a, b) } else { turn(a, b) - std::f64::consts::TAU };
                let step = 2. * (1. - (near / r).min(1.)).acos().max(1e-3);
                let n = (whole.abs() / step).ceil().max(1.) as usize;
                let from = (a[1] - c[1]).atan2(a[0] - c[0]);
                out.extend((1..n).map(|i| from + whole * i as f64 / n as f64).map(|t| [c[0] + r * t.cos(), c[1] + r * t.sin()]));
                out.push(b);
            }
        }
    }
}

/// One outline for an area with holes, joined by lines that go there and back.
fn joined(mut rings: Vec<Vec<XY>>) -> Vec<XY> {
    let mut all = rings.remove(0);
    let left = |r: &[XY]| (0..r.len()).min_by(|&i, &j| r[i][0].total_cmp(&r[j][0])).unwrap_or(0);
    rings.retain(|r| !r.is_empty());
    rings.sort_by(|a, b| a[left(a)][0].total_cmp(&b[left(b)][0]));
    for ring in rings {
        let k = left(&ring);
        let p = ring[k];
        // The nearest edge to the left, at the same height.
        let mut hit: Option<(usize, f64)> = None;
        for i in 0..all.len() {
            let (a, b) = (all[i], all[(i + 1) % all.len()]);
            if (a[1] <= p[1]) != (b[1] <= p[1]) {
                let x = a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
                if x <= p[0] && hit.is_none_or(|h| x > h.1) {
                    hit = Some((i, x));
                }
            }
        }
        let Some((i, x)) = hit else { continue };
        let q = [x, p[1]];
        let way = [q].into_iter().chain((0..=ring.len()).map(|n| ring[(k + n) % ring.len()])).chain([q]);
        all.splice(i + 1..i + 1, way.collect::<Vec<_>>());
    }
    all
}

/// What fills an area, as outlines without holes.
fn filled(rings: &[Vec<Bit>], odd: bool) -> Vec<Vec<XY>> {
    let rings: Vec<Vec<XY>> = rings
        .iter()
        .map(|ring| {
            let mut out = vec![];
            ring.iter().for_each(|b| b.flat(0.005, &mut out));
            out.dedup();
            out
        })
        .filter(|r| r.len() > 2)
        .collect();
    let areas = rings.simplify_shape_as::<i64>(if odd { FillRule::EvenOdd } else { FillRule::NonZero });
    areas.into_iter().filter(|a| a.first().is_some_and(|r| r.len() > 2)).map(joined).collect()
}

impl Drawing {
    /// `unit` is the length in millimetres for a file that does not say.
    pub fn open(path: &Path, unit: f64) -> R<Self> {
        let bytes = std::fs::read(path).map_err(|e| format!("Cannot read the file: {e}"))?;
        let kind = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let drawing = match kind.as_str() {
            "dxf" => dxf::read(&bytes, unit)?,
            "svg" | "svgz" => svg::read(&bytes)?,
            _ => return Err("Only DXF and SVG files can be read".into()),
        };
        if drawing.pieces.is_empty() {
            let what: Vec<_> = drawing.left_out.keys().cloned().collect();
            return Err(if what.is_empty() { "The file has no drawing in it".into() } else { format!("The file only has what cannot be brought in: {}", what.join(", ")) });
        }
        Ok(drawing)
    }
    pub fn layers(&self) -> Vec<String> {
        let mut all: Vec<String> = vec![];
        for p in &self.pieces {
            if !all.contains(&p.layer) {
                all.push(p.layer.clone());
            }
        }
        all
    }
    /// Left, top, right, bottom.
    pub fn area(&self, has: impl Fn(&str) -> bool) -> Option<[f64; 4]> {
        let mut out: Option<[f64; 4]> = None;
        let mut add = |p: XY| {
            let o = out.get_or_insert([p[0], p[1], p[0], p[1]]);
            *o = [o[0].min(p[0]), o[1].min(p[1]), o[2].max(p[0]), o[3].max(p[1])];
        };
        let mut points = vec![];
        for p in self.pieces.iter().filter(|p| has(&p.layer)) {
            match &p.shape {
                Shape::Bit(b) => {
                    add(b.ends()[0]);
                    b.flat(0.01, &mut points);
                }
                Shape::Circle(c, r) => {
                    add([c[0] - r, c[1] - r]);
                    add([c[0] + r, c[1] + r]);
                }
                Shape::Ellipse(o) => {
                    let (s, c) = o.turn.to_radians().sin_cos();
                    let dx = (o.long * c).hypot(o.short * s);
                    let dy = (o.long * s).hypot(o.short * c);
                    add([o.center[0] - dx, o.center[1] - dy]);
                    add([o.center[0] + dx, o.center[1] + dy]);
                }
                Shape::Outline(bits) => bits.iter().for_each(|b| b.flat(0.01, &mut points)),
                Shape::Area(rings, _) => rings.iter().flatten().for_each(|b| b.flat(0.01, &mut points)),
                Shape::Text(w) => add(w.at),
            }
            points.drain(..).for_each(&mut add);
        }
        out
    }

    pub fn items(&self, how: &Manner) -> R<Made> {
        if !(how.scale.is_finite() && how.scale > 0.) {
            return Err("The scale is a number above 0".into());
        }
        let scaled = |p: XY| [(p[0] - how.origin[0]) * how.scale, (p[1] - how.origin[1]) * how.scale];
        let mut pieces: Vec<(Piece, String)> = vec![];
        for p in &self.pieces {
            let Some(layer) = (how.layer)(&p.layer) else { continue };
            let mut p = p.clone();
            match &mut p.shape {
                Shape::Bit(b) => *b = b.map(scaled),
                Shape::Circle(c, r) => (*c, *r) = (scaled(*c), *r * how.scale),
                Shape::Ellipse(o) => {
                    o.center = scaled(o.center);
                    o.long *= how.scale;
                    o.short *= how.scale;
                }
                Shape::Text(w) => (w.at, w.height, w.width) = (scaled(w.at), w.height * how.scale, w.width * how.scale),
                Shape::Outline(bits) => bits.iter_mut().for_each(|b| *b = b.map(scaled)),
                Shape::Area(rings, _) => rings.iter_mut().flatten().for_each(|b| *b = b.map(scaled)),
            }
            p.width = Some(p.width.map_or(how.width, |w| w * how.scale));
            pieces.push((p, layer));
        }
        let (closed, loose) = join_ends(&mut pieces, how.gap);
        let mut items = vec![];
        for (p, layer) in &pieces {
            write(p, layer, how, &mut items);
        }
        for n in &items {
            within(n)?;
        }
        if let (Some(name), true) = (how.group, items.len() > 1) {
            let of = items.iter().filter_map(|n| n.get("uuid")).map(|u| quote(&u.arg(0))).collect::<Vec<_>>();
            items.push(list("group", [quote(name), list("uuid", [uuid()]), list("members", of)]));
        }
        Ok(Made { items, closed, loose })
    }
}

/// KiCad counts in nanometres, up to 2.1 m each way. Half of that leaves room to place it.
fn within(n: &Sexpr) -> R<()> {
    for c in n.items() {
        if matches!(c.key(), "start" | "mid" | "end" | "center" | "xy" | "at") && [0, 1].iter().any(|&i| !c.num(i).is_some_and(|v| v.abs() < 1000.)) {
            return Err("At this scale it goes further than 1 m".into());
        }
        if c.key() == "pts" {
            within(c)?;
        }
    }
    Ok(())
}

/// Puts ends together that are nearer than `gap`, on each layer. Gives how many pairs were joined
/// and how many ends nothing reaches.
fn join_ends(pieces: &mut [(Piece, String)], gap: f64) -> (usize, usize) {
    use std::collections::{HashMap, HashSet};
    let mut all: Vec<(usize, bool, XY)> = vec![];
    for (i, (p, _)) in pieces.iter().enumerate() {
        if let Shape::Bit(b) = &p.shape {
            let [a, z] = b.ends();
            all.extend([(i, false, a), (i, true, z)]);
        }
    }
    // What KiCad would store as the same place.
    let same = |p: XY| p.map(|v| (v * 1e6).round() as i64);
    let mut met: HashMap<(&str, [i64; 2]), usize> = HashMap::new();
    for (i, _, p) in &all {
        *met.entry((&pieces[*i].1, same(*p))).or_default() += 1;
    }
    let open: Vec<(usize, bool, XY)> = all.into_iter().filter(|(i, _, p)| met[&(pieces[*i].1.as_str(), same(*p))] == 1).collect();
    if gap <= 0. {
        return (0, open.len());
    }
    let cell = |p: XY| p.map(|v| (v / gap).floor() as i64);
    let mut grid: HashMap<[i64; 2], Vec<usize>> = HashMap::new();
    for (n, e) in open.iter().enumerate() {
        grid.entry(cell(e.2)).or_default().push(n);
    }
    let mut pairs = vec![];
    for (n, e) in open.iter().enumerate() {
        let [x, y] = cell(e.2);
        for m in (-1..=1).flat_map(|i| (-1..=1).map(move |j| [x + i, y + j])).filter_map(|c| grid.get(&c)).flatten() {
            let o = &open[*m];
            let d = far(e.2, o.2);
            if *m > n && d <= gap && o.0 != e.0 && pieces[o.0].1 == pieces[e.0].1 {
                pairs.push((d, n, *m));
            }
        }
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut done = HashSet::new();
    let mut joined = 0;
    for (_, n, m) in pairs {
        if done.contains(&n) || done.contains(&m) {
            continue;
        }
        done.extend([n, m]);
        joined += 1;
        // A line gives way to an arc or a curve; two alike meet halfway.
        let (a, b) = (open[n], open[m]);
        let stiff = |i: usize| !matches!(pieces[i].0.shape, Shape::Bit(Bit::Line(..)));
        let to = match (stiff(a.0), stiff(b.0)) {
            (true, false) => a.2,
            (false, true) => b.2,
            _ => mix(a.2, b.2, 0.5),
        };
        for (i, last, _) in [a, b] {
            if let Shape::Bit(bit) = &mut pieces[i].0.shape {
                bit.set_end(last, to);
            }
        }
    }
    (joined, open.len() - 2 * joined)
}

/// The curves of an arc, for one too flat for an arc of KiCad's.
fn curves(a: XY, m: XY, b: XY) -> Vec<Bit> {
    let Some((c, _)) = through(a, m, b) else { return vec![Bit::Line(a, b)] };
    let mut out = vec![];
    let mut points = vec![a];
    // Quarters are near enough: 0.03 % of the radius.
    let turn = |from: XY, to: XY| ((to[1] - c[1]).atan2(to[0] - c[0]) - (from[1] - c[1]).atan2(from[0] - c[0])).rem_euclid(std::f64::consts::TAU);
    let whole = if turn(a, m) <= turn(a, b) { turn(a, b) } else { turn(a, b) - std::f64::consts::TAU };
    let n = (whole.abs() / std::f64::consts::FRAC_PI_4).ceil().max(1.) as usize;
    let t = whole / n as f64;
    let (s, k) = t.sin_cos();
    for _ in 1..n {
        let [x, y] = *points.last().expect("it has the start");
        let d = [x - c[0], y - c[1]];
        points.push([c[0] + d[0] * k - d[1] * s, c[1] + d[0] * s + d[1] * k]);
    }
    points.push(b);
    let h = 4. / 3. * (t / 4.).tan();
    for w in points.windows(2) {
        let side = |p: XY, h: f64| [p[0] - (p[1] - c[1]) * h, p[1] + (p[0] - c[0]) * h];
        out.push(Bit::Curve([w[0], side(w[0], h), side(w[1], -h), w[1]]));
    }
    out
}

fn write(p: &Piece, layer: &str, how: &Manner, out: &mut Vec<Sexpr>) {
    let xy = |key: &str, p: XY| list(key, p.map(num));
    let points = |all: &[XY]| list("pts", all.iter().map(|p| xy("xy", *p)));
    let colour = |c: Option<[u8; 3]>| c.map(|c| list("color", c.map(|v| atom(&v.to_string())).into_iter().chain([atom("1")])));
    let mut put = |board: &str, sheet: &str, mut n: Vec<Sexpr>, area: bool, filled: bool| {
        let width = p.width.unwrap_or(how.width);
        let mut stroke = vec![list("width", [num(width)]), list("type", [atom("solid")])];
        if how.board {
            n.push(list("stroke", stroke));
            if area {
                n.push(list("fill", [atom(if filled { "yes" } else { "no" })]));
            }
            n.push(list("layer", [quote(layer)]));
        } else {
            // Width 0 is a line of the usual width on a sheet; less than 0 is none.
            if filled && width == 0. {
                stroke[0] = list("width", [atom("-0.0001")]);
            }
            stroke.extend(colour(p.line_colour));
            n.push(list("stroke", stroke));
            n.push(match (filled, colour(p.fill_colour)) {
                (true, Some(c)) => list("fill", [list("type", [atom("color")]), c]),
                (true, None) => list("fill", [list("type", [atom("outline")])]),
                _ => list("fill", [list("type", [atom("none")])]),
            });
        }
        n.push(list("uuid", [uuid()]));
        out.push(list(if how.board { board } else { sheet }, n));
    };
    let mut bit = |b: &Bit| {
        // Shorter than KiCad keeps.
        if let Bit::Line(a, b) = b && far(*a, *b) < 2e-5 {
            return;
        }
        match *b {
            Bit::Line(a, b) if how.board => put("gr_line", "", vec![xy("start", a), xy("end", b)], false, false),
            Bit::Line(a, b) => put("", "polyline", vec![points(&[a, b])], false, false),
            Bit::Arc(a, m, b) => put("gr_arc", "arc", vec![xy("start", a), xy("mid", m), xy("end", b)], false, false),
            Bit::Curve(p) => put("gr_curve", "bezier", vec![points(&p)], false, false),
        }
    };
    match &p.shape {
        Shape::Bit(b) => match *b {
            Bit::Arc(a, m, c) if through(a, m, c).is_none_or(|(_, r)| r > 1000.) => curves(a, m, c).iter().for_each(bit),
            b => bit(&b),
        },
        Shape::Ellipse(o) => put("gr_ellipse", "ellipse", super::ellipses::nodes(o), true, p.filled),
        Shape::Circle(c, r) if how.board => put("gr_circle", "", vec![xy("center", *c), xy("end", [c[0] + r, c[1]])], true, p.filled),
        Shape::Circle(c, r) => put("", "circle", vec![xy("center", *c), list("radius", [num(*r)])], true, p.filled),
        Shape::Outline(bits) => {
            // Flatten after scaling, at the same tolerance as filled paths.
            // The board closes polygons implicitly, the sheet needs the last point.
            let mut ring = vec![bits[0].ends()[0]];
            bits.iter().for_each(|b| b.flat(0.005, &mut ring));
            ring.dedup();
            if ring.first() == ring.last() {
                ring.pop();
            }
            // A stroke can simply double back along a line.
            if ring.len() < 3 || ring[2..].iter().all(|p| {
                let [a, b] = ring[0];
                (ring[1][0] - a) * (p[1] - b) == (ring[1][1] - b) * (p[0] - a)
            }) {
                bits.iter().for_each(bit);
            } else {
                if !how.board {
                    ring.push(ring[0]);
                }
                put("gr_poly", "polyline", vec![points(&ring)], true, false);
            }
        }
        Shape::Area(rings, odd) => {
            for mut ring in filled(rings, *odd) {
                if !how.board {
                    ring.push(ring[0]);
                }
                put("gr_poly", "polyline", vec![points(&ring)], true, true);
            }
        }
        Shape::Text(w) => {
            let pen = w.height / 8.;
            let font = list("font", [list("size", [num(w.height), num(w.width)]), list("thickness", [num(pen)])]);
            let side = |v: i8, [low, high]: [&str; 2]| (v != 0).then(|| atom(if v < 0 { low } else { high }));
            let sides: Vec<_> = side(w.across, ["left", "right"]).into_iter().chain(side(w.along, ["top", "bottom"])).collect();
            let effects = list("effects", [font].into_iter().chain((!sides.is_empty()).then(|| list("justify", sides))));
            let at = list("at", [num(w.at[0]), num(w.at[1]), num(w.angle.rem_euclid(360.))]);
            let mut n = vec![quote(&w.text)];
            if how.board {
                n.extend([at, list("layer", [quote(layer)])]);
            } else {
                n.extend([list("exclude_from_sim", [atom("no")]), at]);
            }
            n.extend([effects, list("uuid", [uuid()])]);
            out.push(list(if how.board { "gr_text" } else { "text" }, n));
        }
    }
}

#[cfg(test)]
#[path = "drawing_import_tests.rs"]
mod tests;
