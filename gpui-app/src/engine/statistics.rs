//! What a board is made of, in numbers, as KiCad's Board Statistics counts it
//! (`board_statistics_report.cpp`). Round copper is counted with the same corners as there, so that
//! the areas are the same too.
use super::convert::{Made, Ring, closed_within, made_of};
use super::cleanup::Solid;
use super::zone_shapes::{Area, Point, combine, size, straightened_within};
use super::*;
use crate::editors::sexpr::{self, Sexpr, atom};
use i_overlay::core::{fill_rule::FillRule, overlay::Overlay, overlay_rule::OverlayRule};
use std::collections::{BTreeSet, hash_map::Entry};
use std::f64::consts::{PI, TAU};

/// How far a line may be from the arc it stands for, `ARC_LOW_DEF`.
const ROUGH: f64 = 0.02;
/// The same for outlines.
const FINE: f64 = 0.005;
/// How near two ends must be to meet, on the edge of the board and around a part.
const EDGE: f64 = 0.01;
const YARD: f64 = 0.02;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// Leave out footprints that have no pads.
    pub padless: bool,
    /// Take the holes from the area of the board.
    pub board_holes: bool,
    /// Take the holes from the areas of copper.
    pub copper_holes: bool,
}

/// Holes of one kind.
#[derive(Clone, Debug, PartialEq)]
pub struct Drill {
    pub count: usize,
    pub slot: bool,
    pub size: [f64; 2],
    pub plated: bool,
    pub pad: bool,
    /// From and to, by the names the board gives its layers.
    pub layers: Option<[String; 2]>,
    /// Where they are among the copper layers.
    pub depth: [usize; 2],
}

/// Lengths are in mm and areas in mm².
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Statistics {
    /// Through hole, SMD and unspecified parts in front and at the back.
    pub parts: [[usize; 2]; 3],
    /// Through hole, SMD, connector, unplated and not of a component.
    pub pads: [usize; 5],
    /// Castellated and press-fit.
    pub special: [usize; 2],
    /// Through, blind, buried and micro.
    pub vias: [usize; 4],
    /// Width, height and area, when the outline is closed.
    pub outline: Option<[f64; 3]>,
    pub copper: [f64; 2],
    /// What the parts take up on each side.
    pub taken: [f64; 2],
    pub gap: Option<f64>,
    pub track: Option<f64>,
    pub drill: Option<f64>,
    pub thickness: f64,
    pub drills: Vec<Drill>,
}
impl Statistics {
    /// How much of each side the parts take up, in percent.
    pub fn density(&self) -> Option<[f64; 2]> {
        self.outline.map(|o| self.taken.map(|t| t * 100. / o[2]))
    }
}

/// A shape on copper with what it belongs to.
struct Piece {
    shape: Shape,
    layer: usize,
    net: u64,
    kind: u32,
    owner: u32,
    /// Taken away from what the same item has.
    cut: bool,
    /// The radius of a via's hole, where the via has no copper unless something joins it there.
    bare: Option<f64>,
}
/// The box around letters that run at this angle.
fn boxed<'a>(shapes: impl Iterator<Item = &'a Shape>, angle: f64) -> Option<Contour> {
    let (there, back) = (way(angle), way(-angle));
    let mut area = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for p in shapes.flat_map(|s| covers(s, 0.)).flatten() {
        let [x, y] = turned([p.x as f64 / 1e6, p.y as f64 / 1e6], back);
        area = [area[0].min(x), area[1].min(y), area[2].max(x), area[3].max(y)];
    }
    let [l, t, r, b] = area;
    (l < r).then(|| [[l, t], [r, t], [r, b], [l, b]].map(|p| corner(turned(p, there))).to_vec())
}
/// What a text box or a cell of a table covers.
fn ground(n: &Sexpr) -> Option<Shape> {
    if let Some(pts) = n.get("pts") {
        return Some(Shape::Polygon(pts.all("xy").filter_map(|p| Some([p.num(0)?, p.num(1)?])).collect(), 0.));
    }
    let (a, b) = (n.xy("start")?, n.xy("end")?);
    Some(Shape::Polygon([a, [b[0], a[1]], b, [a[0], b[1]]].into(), 0.))
}
/// A board to be counted, detached from the document it came from.
pub struct Counting {
    text: Vec<u8>,
    copper: Vec<Piece>,
    /// Which way the texts on copper run.
    texts: HashMap<u32, f64>,
    /// Which pad of the file each owner is.
    pads: HashMap<u32, usize>,
    /// The clearance that a net's class asks for, where it is less than the usual one.
    close: HashMap<String, f64>,
    usual: f64,
}

pub(super) type Contour = Vec<Point>;

pub(super) fn corner(p: XY) -> Point {
    let n = |v: f64| (v * 1e6).round().clamp(-2e9, 2e9) as i32;
    Point::new(n(p[0]), n(p[1]))
}
pub(super) fn turned([x, y]: XY, [s, c]: [f64; 2]) -> XY {
    [x * c + y * s, y * c - x * s]
}
pub(super) fn way(degrees: f64) -> [f64; 2] {
    degrees.to_radians().sin_cos().into()
}
/// How many lines stand for a whole circle.
pub(super) fn sides(r: f64, error: f64) -> f64 {
    sides_exact(r, error).round()
}
fn sides_exact(r: f64, error: f64) -> f64 {
    360. / (2. * (1. - error / r.max(1e-6)).max(-1.).acos().to_degrees()).min(45.)
}
pub(super) fn eighths(n: f64) -> f64 {
    (n / 8.).ceil() * 8.
}
fn around(c: XY, r: f64, n: f64) -> Contour {
    (0..n as usize).map(|i| (TAU * (i as f64 + 0.5) / n).sin_cos()).map(|(s, k)| corner([c[0] + r * k, c[1] + r * s])).collect()
}
/// A circle inside the real one, or around it.
fn disc(c: XY, r: f64, least: f64, outside: bool, error: f64) -> Contour {
    let n = eighths(sides(r, error).max(least));
    around(c, if outside { r / (PI / n).cos() } else { r }, n)
}
/// A line with round ends.
fn capsule(a: XY, b: XY, r: f64, least: f64, error: f64) -> Contour {
    ended(a, b, r, eighths(sides(r, error).max(least)), true)
}
/// The same with this many corners to a circle. Around a real one the lines along it stay as
/// they are, so that only the ends reach further out.
pub(super) fn ended(a: XY, b: XY, r: f64, n: f64, inside: bool) -> Contour {
    let along = (b[1] - a[1]).atan2(b[0] - a[0]);
    let half = (n / 2.) as usize;
    let end = |c: XY, from: f64| {
        let mut out = vec![];
        out.extend(inside.then_some(from));
        out.extend((0..half).map(|i| from + TAU * (i as f64 + 0.5) / n));
        out.extend(inside.then_some(from + PI));
        out.into_iter().map(move |t| corner([c[0] + r * t.cos(), c[1] + r * t.sin()]))
    };
    end(b, along - PI / 2.).chain(end(a, along + PI / 2.)).collect()
}
/// A rectangle with corners of this radius.
fn block(c: XY, half: XY, r: f64, turn: f64, error: f64) -> Contour {
    let by = way(turn);
    let put = |p: XY| {
        let [x, y] = turned(p, by);
        corner([c[0] + x, c[1] + y])
    };
    if r <= 0. {
        return [[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]].map(|[x, y]| put([x * half[0], y * half[1]])).to_vec();
    }
    let step = 360. / sides(r, error).max(16.);
    let mut rest = 90.;
    while rest > step {
        rest -= step;
    }
    let mut angles = vec![0.];
    let mut at = (step + rest) / 2.;
    while at < 90. {
        angles.push(at);
        at += step;
    }
    angles.push(90.);
    let core = [half[0] - r, half[1] - r];
    let quarter = |k: usize, sign: XY| {
        let of = angles.clone();
        of.into_iter().map(move |a| {
            let (s, c) = (a + 90. * k as f64).to_radians().sin_cos();
            put([sign[0] * core[0] + r * c, sign[1] * core[1] + r * s])
        })
    };
    quarter(0, [1., 1.]).chain(quarter(1, [-1., 1.])).chain(quarter(2, [-1., -1.])).chain(quarter(3, [1., -1.])).collect()
}
/// The contours that a shape on copper covers, wider by `more` all around.
fn covers(shape: &Shape, more: f64) -> Vec<Contour> {
    covers_within(shape, more, ROUGH)
}
/// The same, off anything round by no more than `error`.
pub(super) fn covers_within(shape: &Shape, more: f64, error: f64) -> Vec<Contour> {
    let run = |v: &[XY], r: f64| -> Vec<Contour> {
        if v.len() == 1 { vec![disc(v[0], r, 8., false, error)] } else { v.windows(2).map(|w| capsule(w[0], w[1], r, 8., error)).collect() }
    };
    match shape {
        Shape::Line(a, b, w) => vec![capsule(*a, *b, w / 2. + more, 8., error)],
        Shape::Circle(c, r, 0.) => vec![disc(*c, r + more, 8., false, error)],
        Shape::Strokes(lines, w, ..) => lines.iter().filter(|l| !l.is_empty()).flat_map(|l| run(l, w / 2. + more)).collect(),
        Shape::Polygon(v, w) => {
            let mut out = vec![];
            if *w == 0. && v.len() > 2 {
                out.push(v.iter().copied().map(corner).collect());
            }
            if w / 2. + more > 0. && !v.is_empty() {
                let ring: Vec<XY> = v.iter().chain(v.first()).copied().collect();
                out.extend(run(&ring, w / 2. + more));
            }
            out
        }
        Shape::Arc(c, r, from, sweep, w) => {
            let half = w / 2. + more;
            let steps = |r: f64, sweep: f64| ((sweep.abs() / (360. / sides_exact(r, error))).round().max(2.)) + 1.;
            let on = |c: XY, r: f64, a: f64| {
                let p = turned([r, 0.], way(a));
                [c[0] + p[0], c[1] + p[1]]
            };
            let run = |c: XY, r: f64, from: f64, sweep: f64| {
                let n = steps(r, sweep);
                (0..=n as usize).map(|i| on(c, r, from + sweep * i as f64 / n)).collect::<Vec<XY>>()
            };
            let end = from + sweep;
            let back = 180. * sweep.signum();
            // Inside of the real one everywhere, so that the inner side lies further out.
            let mut ring = run(on(*c, *r, *from), half, from + 180., back);
            ring.extend(run(*c, r + half, *from, *sweep));
            ring.extend(run(on(*c, *r, end), half, end, back));
            if *r > half {
                let n = steps(r - half, *sweep);
                let far = (r - half) / (PI / (n * 360. / sweep.abs()).round()).cos();
                ring.push(on(*c, r - half, end));
                ring.extend((0..n as usize).map(|i| on(*c, far, end - sweep * (i as f64 + 0.5) / n)));
                ring.push(on(*c, r - half, *from));
            }
            vec![ring.into_iter().map(corner).collect()]
        }
        Shape::Circle(c, r, w) => {
            let half = w / 2. + more;
            if *r <= half {
                return vec![disc(*c, r + half, 8., false, error)];
            }
            let (outer, inner) = (disc(*c, r + half, 8., false, error), disc(*c, r - half, 8., true, error));
            combine(&[vec![outer]], &[vec![inner]], OverlayRule::Difference).into_iter().flat_map(|a| cut_apart(&a)).collect()
        }
        Shape::Rect(c, [w, h], angle, round) => vec![block(*c, [w / 2. + more, h / 2. + more], round + more, *angle, error)],
        Shape::Text(..) => vec![],
    }
}
/// Whether two sets of shapes lie on one another by more than an edge, the second wider by `more`.
pub fn overlap(a: &[Shape], b: &[Shape], more: f64) -> bool {
    let all = |s: &[Shape], more: f64| s.iter().flat_map(|s| covers(s, more)).collect::<Vec<_>>();
    square(&combine(&joined(all(a, 0.)), &joined(all(b, more)), OverlayRule::Intersect)) > 1e-9
}
/// All of it as one. Contours may run either way round.
pub(super) fn joined(contours: Vec<Contour>) -> Vec<Area> {
    let twice = |v: &Contour| (0..v.len()).map(|i| (v[i], v[(i + 1) % v.len()])).map(|(p, q)| p.x as f64 * q.y as f64 - q.x as f64 * p.y as f64).sum::<f64>();
    let all: Vec<Area> = contours.into_iter().filter(|c| c.len() > 2).map(|mut c| {
        if twice(&c) < 0. {
            c.reverse();
        }
        vec![c]
    }).collect();
    combine(&all, &[], OverlayRule::Subject)
}
fn square(areas: &[Area]) -> f64 {
    areas.iter().map(size).fold(0., |a, b| a + b) / 1e12
}

/// A pad as its own text has it, where it is on the board.
struct Pad<'a> {
    n: &'a Sexpr,
    /// What it is on the copper in front and at the back, unless only the drawing tells.
    form: [Option<Shape>; 2],
    at: XY,
    turn: f64,
    clearance: Option<f64>,
}
/// Where a footprint is and which way it is turned.
struct Place {
    at: XY,
    turn: f64,
    scale: XY,
}
impl Place {
    fn of(n: &Sexpr) -> Self {
        // KiCad 11 has `(transform (translate 1 2) (rotate 90) (scale 1 1))` in place of `(at 1 2 90)`.
        let new = n.get("transform");
        Self {
            at: new.and_then(|t| t.xy("translate")).or_else(|| n.xy("at")).unwrap_or_default(),
            turn: new.map_or_else(|| n.get("at")?.num(2), |t| t.get("rotate")?.num(0)).unwrap_or(0.),
            scale: new.and_then(|t| t.xy("scale")).unwrap_or([1.; 2]),
        }
    }
    fn put(&self, [x, y]: XY) -> XY {
        let [x, y] = turned([x * self.scale[0], y * self.scale[1]], way(self.turn));
        [self.at[0] + x, self.at[1] + y]
    }
}
fn layers(n: &Sexpr) -> impl Iterator<Item = String> + '_ {
    n.get("layers").into_iter().flat_map(|l| l.items().iter().skip(1)).map(Sexpr::text)
}
/// Whether a pad is on the copper in front and at the back.
fn faces(n: &Sexpr) -> [bool; 2] {
    let on = |own: &str| layers(n).any(|l| l == "*.Cu" || l == "F&B.Cu" || l == own);
    [on("F.Cu"), on("B.Cu")]
}
fn hole(n: &Sexpr) -> Option<([f64; 2], bool)> {
    let drill = n.get("drill")?;
    let slot = drill.arg(0) == "oval";
    let first = usize::from(slot);
    let x = drill.num(first).filter(|x| *x > 0.)?;
    Some(([x, drill.num(first + 1).filter(|_| slot).unwrap_or(x)], slot)).filter(|h| h.0[1] > 0.)
}

impl<'a> Pad<'a> {
    fn read(n: &'a Sexpr, place: &Place, clearance: Option<f64>) -> Self {
        let turn = n.get("at").and_then(|a| a.num(2)).unwrap_or(0.);
        let at = place.put(n.xy("at").unwrap_or_default());
        let own = |k: &str| n.get(k).and_then(|c| c.num(0));
        // A pad may be another one on each layer. Its own words are for the front.
        let back = n.get("padstack").and_then(|p| p.all("layer").find(|l| l.arg(0) == "B.Cu"));
        let form = [Self::form(n, n.arg(2), n.get("drill"), at, turn), match back {
            Some(l) => Self::form(l, l.get("shape").map_or_else(|| n.arg(2), |s| s.arg(0)), Some(l), at, turn),
            None => Self::form(n, n.arg(2), n.get("drill"), at, turn),
        }];
        Self { n, at, turn, form, clearance: own("clearance").or(clearance) }
    }
    fn form(n: &Sexpr, shape: String, shifted: Option<&Sexpr>, at: XY, turn: f64) -> Option<Shape> {
        let [w, h] = n.xy("size")?.map(f64::abs);
        let shift = shifted.and_then(|d| d.xy("offset")).unwrap_or_default();
        let by = turned(shift, way(turn));
        let at = [at[0] + by[0], at[1] + by[1]];
        let long = |w: f64, h: f64| {
            let r = w.min(h) / 2.;
            let d = turned([w / 2. - r, h / 2. - r], way(turn));
            Shape::Line([at[0] - d[0], at[1] - d[1]], [at[0] + d[0], at[1] + d[1]], 2. * r)
        };
        Some(match shape.as_str() {
            "circle" => Shape::Circle(at, w / 2., 0.),
            "oval" if w == h => Shape::Circle(at, w / 2., 0.),
            "oval" => long(w, h),
            "rect" => Shape::Rect(at, [w, h], turn, 0.),
            "roundrect" if n.get("chamfer").is_none() => {
                let part = n.get("roundrect_rratio").and_then(|r| r.num(0)).unwrap_or(0.25);
                Shape::Rect(at, [w, h], turn, w.min(h) * part)
            }
            _ => return None,
        })
    }
    /// Its copper, wider by `more`. A pad has at least sixteen corners to a circle.
    fn covers(&self, side: usize, drawn: &[&Piece], more: f64) -> Vec<Contour> {
        match &self.form[side] {
            Some(Shape::Circle(c, r, _)) => vec![disc(*c, r + more, 16., false, ROUGH)],
            Some(Shape::Line(a, b, w)) => vec![capsule(*a, *b, w / 2. + more, 16., ROUGH)],
            Some(shape) => covers(shape, more),
            None => drawn.iter().flat_map(|p| covers(&p.shape, more)).collect(),
        }
    }
    fn drilled(&self, outside: bool) -> Option<Contour> {
        let ([x, y], _) = hole(self.n)?;
        let r = x.min(y) / 2.;
        let d = turned([x / 2. - r, y / 2. - r], way(self.turn));
        let [a, b] = [-1., 1.].map(|k| [self.at[0] + k * d[0], self.at[1] + k * d[1]]);
        let n = eighths(sides(r, ROUGH));
        Some(if x == y { disc(self.at, r, 8., outside, ROUGH) } else { ended(a, b, if outside { r / (PI / n).cos() } else { r }, n, !outside) })
    }
}

/// The areas within closed lines, or nothing when one of them does not close. Lines within
/// others are holes.
fn within(shapes: &[Made], near: f64) -> Option<Vec<Area>> {
    let mut rings: Vec<Ring> = vec![];
    let mut open = vec![];
    for m in shapes {
        match m {
            Made::Closed(all) => rings.extend(all.iter().flatten().cloned()),
            Made::Open(sides) => open.push(sides.clone()),
        }
    }
    let round = closed_within(&open, near * 1e6);
    if round.iter().map(|r| r.1.len()).sum::<usize>() < open.len() {
        return None;
    }
    rings.extend(round.into_iter().map(|r| r.0));
    let contours: Vec<Contour> = rings.iter().map(|ring| {
        let mm = |p: XY| p.map(|v| v / 1e6);
        ring.iter().flat_map(|s| match s.mid {
            Some(m) => straightened_within(mm(s.a), mm(m), mm(s.b), FINE * 1e6),
            None => vec![mm(s.a)],
        }).map(corner).collect()
    }).collect();
    Some(Overlay::from_subj_and_clip(&contours[..], &[] as &[Contour]).overlay(OverlayRule::Subject, FillRule::EvenOdd))
}
/// The drawings of a layer. `place` is where the footprint is that has them.
fn drawings(n: &Sexpr, layer: &str, place: Option<&Place>) -> Vec<Made> {
    let begins = if place.is_some() { "fp_" } else { "gr_" };
    let own = n.items().iter().filter(|i| i.key().starts_with(begins) && i.get("layer").is_some_and(|l| l.arg(0) == layer));
    own.filter_map(|i| {
        let mut i = i.clone();
        let key = format!("gr_{}", &i.key()[3..]);
        i.items_mut()[0] = atom(&key);
        // A line without length is no line, but it does not leave the outline open either.
        let made = made_of(&i).ok().flatten()?;
        let Some(place) = place else { return Some(made) };
        let put = |p: XY| place.put(p.map(|v| v / 1e6)).map(|v| (v * 1e6).round());
        let side = |s: &super::convert::Side| super::convert::Side { a: put(s.a), mid: s.mid.map(put), b: put(s.b) };
        Some(match made {
            Made::Closed(all) => Made::Closed(all.iter().map(|a| a.iter().map(|r| r.iter().map(side).collect()).collect()).collect()),
            Made::Open(sides) => Made::Open(sides.iter().map(side).collect()),
        })
    }).collect()
}
/// A little less than an area, by as much as an arc in it may be off. KiCad lets courtyards touch so.
fn trimmed(areas: Vec<Area>) -> Vec<Area> {
    let mut rims = vec![];
    for ring in areas.iter().flatten() {
        for i in 0..ring.len() {
            let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
            let (x, y) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
            let k = FINE * 1e6 / x.hypot(y).max(1.);
            let (u, v) = ((-y * k).round() as i32, (x * k).round() as i32);
            let at = |p: Point, k: i32| Point::new(p.x + k * u, p.y + k * v);
            rims.push(vec![at(a, 1), at(b, 1), at(b, -1), at(a, -1)]);
        }
    }
    combine(&areas, &joined(rims), OverlayRule::Difference)
}

/// The smallest gap between tracks and vias on different nets, in mm.
fn narrowest(copper: &[Piece]) -> Option<f64> {
    let mut by_layer: BTreeMap<usize, Vec<(Solid, u64)>> = BTreeMap::new();
    // What may join the vias that have copper only where something does.
    let bare: std::collections::HashSet<(usize, u64)> = copper.iter().filter(|p| p.bare.is_some()).map(|p| (p.layer, p.net)).collect();
    let mut joins: HashMap<(usize, u64), Vec<Solid>> = HashMap::new();
    for p in copper.iter().filter(|p| matches!(p.kind, KB_ITEM_TRACK | KB_ITEM_PAD) && bare.contains(&(p.layer, p.net))) {
        joins.entry((p.layer, p.net)).or_default().extend(Solid::of(&p.shape));
    }
    for p in copper.iter().filter(|p| matches!(p.kind, KB_ITEM_TRACK | KB_ITEM_VIA)) {
        let Some(mut solid) = Solid::of(&p.shape) else { continue };
        if let (Some(r), Shape::Circle(c, ..)) = (p.bare, &p.shape)
            && !joins.get(&(p.layer, p.net)).is_some_and(|all| all.iter().any(|j| j.touches(&solid)))
            && let Some(hole) = Solid::of(&Shape::Circle(*c, r, 0.))
        {
            solid = hole;
        }
        by_layer.entry(p.layer).or_default().push((solid, p.net));
    }
    let mut best = f64::INFINITY;
    for solids in by_layer.values_mut() {
        solids.sort_by(|a, b| a.0.area[0].total_cmp(&b.0.area[0]));
        // Those that still reach as far as the next one.
        let mut near: Vec<usize> = vec![];
        for i in 0..solids.len() {
            let (s, net) = &solids[i];
            near.retain(|&j| solids[j].0.area[2] + best > s.area[0]);
            for &j in &near {
                let (o, other) = &solids[j];
                if net != other && o.area[1] < s.area[3] + best && s.area[1] < o.area[3] + best {
                    best = best.min(s.gap(o));
                }
            }
            near.push(i);
        }
    }
    best.is_finite().then_some(best)
}

fn thickness(setup: Option<&Sexpr>, layers: Option<&Sexpr>, board: f64) -> f64 {
    let mut all = stackup_table::stored(setup);
    if all.is_empty() {
        all = stackup_table::default(layers, drills::nm(board));
    }
    let counts = |l: &&stackup_table::Layer| l.name.as_ref().is_none_or(|n| n.ends_with(".Cu") || n.ends_with(".Mask"));
    all.iter().filter(counts).flat_map(|l| &l.sheets).map(|s| s.thick).sum::<i64>() as f64 / 1e6
}

/// The units that lengths are shown in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Mm,
    Mils,
    Inch,
}
fn told(v: f64, digits: usize) -> String {
    let text = format!("{v:.digits$}");
    // What is not nothing does not read as nothing.
    if v == 0. || text.bytes().any(|b| (b'1'..=b'9').contains(&b)) {
        return text;
    }
    let (n, e) = (v.abs().log10().floor(), v.signum());
    format!("{:.3}e-{:02}", e * v.abs() / 10f64.powf(n), -n as i32)
}
impl Unit {
    pub fn length(self, mm: f64) -> String {
        match self {
            Self::Mm => format!("{} mm", told(mm, 4)),
            Self::Inch => format!("{} in", told(mm / 25.4, 4)),
            Self::Mils => format!("{} mils", told(mm / 0.0254, 2)),
        }
    }
    pub fn area(self, mm: f64) -> String {
        match self {
            Self::Inch => format!("{} in²", told(mm / 645.16, 3)),
            Self::Mm => {
                let text = told(mm, 3);
                // A last nothing is left out, as in KiCad.
                let short = text.strip_suffix('0').filter(|t| t.rfind('.').is_some_and(|i| t.len() == i + 3));
                format!("{} mm²", short.unwrap_or(&text))
            }
            Self::Mils => format!("{} mils²", told(mm / 0.0254 / 0.0254, 0)),
        }
    }
}
pub const PARTS: [&str; 3] = ["THT", "SMD", "Unspecified"];
pub const PADS: [&str; 5] = ["Through hole", "SMD", "Connector", "NPTH", "Non-component"];
pub const SPECIAL: [&str; 2] = ["Castellated", "Press-fit"];
pub const VIAS: [&str; 4] = ["Through vias", "Blind vias", "Buried vias", "Micro vias"];
const UNKNOWN: &str = "unknown";

impl Drill {
    pub const COLUMNS: [&'static str; 8] = ["Count", "Shape", "X Size", "Y Size", "Plated", "Via/Pad", "Start Layer", "Stop Layer"];
    pub fn cells(&self, unit: Unit) -> [String; 8] {
        let [from, to] = self.layers.clone().unwrap_or(["N/A".into(), "N/A".into()]);
        [
            self.count.to_string(),
            if self.slot { "Slot" } else { "Round" }.into(),
            unit.length(self.size[0]),
            unit.length(self.size[1]),
            if self.plated { "PTH" } else { "NPTH" }.into(),
            if self.pad { "Pad" } else { "Via" }.into(),
            from,
            to,
        ]
    }
    /// Which of two comes first in a column.
    pub fn order(&self, other: &Self, column: usize) -> std::cmp::Ordering {
        match column {
            0 => self.count.cmp(&other.count),
            1 => self.slot.cmp(&other.slot),
            2 | 3 => self.size[column - 2].total_cmp(&other.size[column - 2]),
            4 => self.plated.cmp(&other.plated),
            5 => self.pad.cmp(&other.pad),
            _ => self.depth[usize::from(column > 6)].cmp(&other.depth[usize::from(column > 6)]),
        }
    }
}
/// The lines of a table in plain text. The first is its head; the first column may be labels.
fn table(rows: &[Vec<String>], labels: bool) -> String {
    let wide = |s: &str| s.chars().count();
    let widths: Vec<usize> = (0..rows[0].len()).map(|c| rows.iter().map(|r| wide(&r[c])).max().unwrap_or(0)).collect();
    let mut out = String::new();
    for (i, row) in rows.iter().enumerate() {
        out.push('|');
        for (c, (cell, w)) in row.iter().zip(&widths).enumerate() {
            if labels && i > 0 && c == 0 {
                out += &format!("{cell:<w$}  |");
            } else {
                out += &format!(" {cell:>w$} |");
            }
        }
        out.push('\n');
        if i == 0 {
            out.push('|');
            widths.iter().for_each(|w| out += &format!("{}|", "-".repeat((w + 2).max(3))));
            out.push('\n');
        }
    }
    out
}
impl Statistics {
    /// The numbers of the board as a whole, each with what it is.
    pub fn board(&self, unit: Unit) -> Vec<(&'static str, String)> {
        let least = |v: Option<f64>| v.map_or(UNKNOWN.into(), |v| unit.length(v));
        let mut out = match self.outline {
            Some([w, h, area]) => vec![("Width", unit.length(w)), ("Height", unit.length(h)), ("Area", unit.area(area))],
            None => vec![("Dimensions", UNKNOWN.into()), ("Area", UNKNOWN.into())],
        };
        out.extend([
            ("Front copper area", unit.area(self.copper[0])),
            ("Back copper area", unit.area(self.copper[1])),
            ("Min track clearance", least(self.gap)),
            ("Min track width", least(self.track)),
            ("Min drill diameter", least(self.drill)),
            ("Board stackup thickness", unit.length(self.thickness)),
        ]);
        out
    }
    /// What the parts take up.
    pub fn density_lines(&self, unit: Unit) -> Vec<(&'static str, String)> {
        let part = |side: usize| self.density().map_or(UNKNOWN.into(), |d| format!("{:.2} %", d[side]));
        vec![
            ("Front footprint area", unit.area(self.taken[0])),
            ("Back footprint area", unit.area(self.taken[1])),
            ("Front component density", part(0)),
            ("Back component density", part(1)),
        ]
    }
    /// Matches the typed fields of kicad-cli pcb export stats --format json.
    pub fn json_report(&self, unit: Unit, project: &str, board: &str) -> String {
        use serde_json::json;
        let sides = |[front, back]: [usize; 2]| json!({"front": front, "back": back, "total": front + back});
        let total = [0, 1].map(|i| self.parts.iter().map(|p| p[i]).sum());
        let density = |i: usize| self.density().map(|d| format!("{:.2}", d[i]));
        let holes: Vec<_> = self.drills.iter().map(|drill| {
            let [_, shape, x, y, _, source, start, stop] = drill.cells(unit);
            json!({
                "count": drill.count, "shape": shape, "x_size": x, "y_size": y,
                "plated": drill.plated, "source": source, "start_layer": start, "stop_layer": stop,
            })
        }).collect();
        let report = json!({
            "metadata": {
                "date": text_vars::iso_now(), "generator": concat!("KiCad Blood ", env!("CARGO_PKG_VERSION")),
                "project": project, "board_name": board,
            },
            "board": {
                "has_outline": self.outline.is_some(),
                "width": self.outline.map(|o| unit.length(o[0])),
                "height": self.outline.map(|o| unit.length(o[1])),
                "area": self.outline.map(|o| unit.area(o[2])),
                "front_component_density": density(0), "back_component_density": density(1),
                "front_copper_area": unit.area(self.copper[0]), "back_copper_area": unit.area(self.copper[1]),
                "min_track_clearance": self.gap.map(|v| unit.length(v)),
                "min_track_width": self.track.map(|v| unit.length(v)),
                "min_drill_diameter": self.drill.map(|v| unit.length(v)),
                "board_thickness": unit.length(self.thickness),
                "front_footprint_area": unit.area(self.taken[0]), "back_footprint_area": unit.area(self.taken[1]),
                "front_footprint_density": density(0), "back_footprint_density": density(1),
            },
            "pads": {
                "through_hole": self.pads[0], "smd": self.pads[1], "connector": self.pads[2],
                "npth": self.pads[3], "non_component": self.pads[4],
                "castellated": self.special[0], "press_fit": self.special[1],
            },
            "vias": {"through": self.vias[0], "blind": self.vias[1], "buried": self.vias[2], "micro": self.vias[3]},
            "components": {
                "tht": sides(self.parts[0]), "smd": sides(self.parts[1]),
                "unspecified": sides(self.parts[2]), "total": sides(total),
            },
            "drill_holes": holes,
        });
        serde_json::to_string_pretty(&report).expect("JSON value")
    }

    /// The report that KiCad writes, `FormatBoardStatisticsReport`.
    pub fn report(&self, unit: Unit, project: &str, board: &str) -> String {
        let lines = |all: Vec<(&str, String)>| all.into_iter().map(|(k, v)| format!("- {k}: {v}\n")).collect::<String>();
        let counts = |names: &[&str], n: &[usize]| names.iter().zip(n).map(|(k, n)| format!("- {k}: {n}\n")).collect::<String>();
        let mut parts = vec![["", "Front Side", "Back Side", "Total"].map(String::from).to_vec()];
        let row = |name: &str, [a, b]: [usize; 2]| vec![format!("{name}:"), a.to_string(), b.to_string(), (a + b).to_string()];
        parts.extend(PARTS.iter().zip(self.parts).map(|(k, n)| row(k, n)));
        parts.push(row("Total", [0, 1].map(|i| self.parts.iter().map(|p| p[i]).sum())));
        let mut drills = vec![Drill::COLUMNS.map(String::from).to_vec()];
        drills.extend(self.drills.iter().map(|d| d.cells(unit).to_vec()));
        format!(
            "PCB statistics report\n=====================\n- Date: {}\n- Project: {project}\n- Board name: {board}\n\n\
             Board\n-----\n{}\n{}Pads\n----\n{}{}\nVias\n----\n{}\nComponents\n----------\n\n{}\nDrill holes\n-----------\n\n{}",
            text_vars::now(), lines(self.board(unit)), lines(self.density_lines(unit)), counts(&PADS, &self.pads), counts(&SPECIAL, &self.special),
            counts(&VIAS, &self.vias), table(&parts, true), table(&drills, false),
        )
    }
}

impl Counting {
    /// May take a while on a large board.
    pub fn count(&self, options: Options) -> Result<Statistics, String> {
        let board = sexpr::parse(&String::from_utf8_lossy(&self.text)).map_err(|e| format!("Board parse: {e:?}"))?;
        let mut out = Statistics::default();
        let names: HashMap<String, String> = board.get("layers").into_iter().flat_map(|l| l.items().iter().skip(1)).map(|l| {
            let own = l.arg(2);
            (l.arg(0), if own.is_empty() { l.arg(0) } else { own })
        }).collect();
        let copper: Vec<&String> = {
            let mut all: Vec<&String> = names.keys().filter(|n| n.ends_with(".Cu")).collect();
            all.sort_by_key(|n| drills::ordinal(n));
            all
        };
        let old = board.get("version").and_then(|v| v.num(0)).is_some_and(|v| v < 20_200_826.);
        // Boards of that time have the net classes too.
        let classes: Vec<(&Sexpr, f64)> = board.all("net_class").filter_map(|c| Some((c, c.get("clearance")?.num(0)?))).collect();
        let usual = classes.iter().find(|c| c.0.arg(0) == "Default").map_or(self.usual, |c| c.1);
        let mut close: HashMap<String, f64> = self.close.clone();
        for (c, clearance) in &classes {
            close.extend(c.all("add_net").map(|n| (n.arg(0), *clearance)));
        }
        let parts: Vec<(&Sexpr, Place)> = board.items().iter().filter(|n| matches!(n.key(), "footprint" | "module")).map(|n| (n, Place::of(n))).collect();
        let mut pads: Vec<Pad> = vec![];
        let mut starts = vec![];
        for (n, place) in &parts {
            let clearance = n.get("clearance").and_then(|c| c.num(0));
            starts.push(pads.len());
            pads.extend(n.all("pad").map(|p| Pad::read(p, place, clearance)));
            let words: Vec<String> = n.get("attr").map(|a| a.items().iter().skip(1).map(Sexpr::text).collect()).unwrap_or_default();
            let has = |w: &str| words.iter().any(|x| x == w);
            if options.padless && *starts.last().unwrap() == pads.len() {
                continue;
            }
            // Before 2020 a part that says nothing is a through hole one.
            let kind = if has("through_hole") || old && words.is_empty() { 0 } else if has("smd") { 1 } else { 2 };
            out.parts[kind][usize::from(n.get("layer").is_some_and(|l| l.arg(0) == "B.Cu"))] += 1;
        }
        starts.push(pads.len());

        let mut bore = |size: [f64; 2], slot: bool, plated: bool, pad: bool, ends: Option<[&str; 2]>| {
            let depth = ends.map_or([usize::MAX; 2], |e| e.map(drills::ordinal));
            let same = |d: &&mut Drill| d.size == size && d.slot == slot && d.plated == plated && d.pad == pad && d.depth == depth;
            match out.drills.iter_mut().find(same) {
                Some(d) => d.count += 1,
                None => {
                    let layers = ends.map(|e| e.map(|l| names.get(l).cloned().unwrap_or_else(|| l.to_owned())));
                    out.drills.push(Drill { count: 1, slot, size, plated, pad, layers, depth });
                }
            }
        };
        let mut holes = 0.;
        for p in &pads {
            match p.n.arg(1).as_str() {
                "thru_hole" => out.pads[0] += 1,
                "smd" => out.pads[1] += 1,
                "connect" => out.pads[2] += 1,
                "np_thru_hole" => out.pads[3] += 1,
                "non_component" => out.pads[4] += 1,
                _ => {}
            }
            match p.n.get("property").map(|p| p.arg(0)).as_deref() {
                Some("pad_prop_castellated") => out.special[0] += 1,
                Some("pad_prop_pressfit") => out.special[1] += 1,
                _ => {}
            }
            if let Some((size, slot)) = hole(p.n) {
                let all = layers(p.n).any(|l| l == "*.Cu");
                let own: BTreeSet<String> = layers(p.n).collect();
                let outer = own.contains("F&B.Cu");
                let on: Vec<&&String> = copper.iter().filter(|c| all || own.contains(**c) || outer && matches!(c.as_str(), "F.Cu" | "B.Cu")).collect();
                let ends = on.first().zip(on.last()).map(|(a, b)| [a.as_str(), b.as_str()]);
                bore(size, slot, p.n.arg(1) != "np_thru_hole", true, ends);
                let (w, l) = (size[0].min(size[1]), size[0].max(size[1]));
                holes += (l - w) * w + PI / 4. * w * w;
            }
        }
        // The holes in each side.
        let mut pierced: [Vec<Contour>; 2] = [vec![], vec![]];
        for v in board.all("via") {
            let is = |w: &str| v.items().iter().skip(1).any(|i| i.key().is_empty() && i.text() == w);
            let kind = if is("blind") { 1 } else if is("buried") { 2 } else if is("micro") { 3 } else { 0 };
            out.vias[kind] += 1;
            let Some(d) = v.get("drill").and_then(|d| d.num(0)).filter(|d| *d > 0.) else { continue };
            let mut ends = v.get("layers").map(|l| [l.arg(0), l.arg(1)]).unwrap_or(["F.Cu".into(), "B.Cu".into()]);
            ends.sort_by_key(|l| drills::ordinal(l));
            bore([d; 2], false, true, false, Some([&ends[0], &ends[1]]));
            holes += PI / 4. * d * d;
            for (i, _) in ["F.Cu", "B.Cu"].iter().enumerate().filter(|(i, l)| ends[*i] == **l) {
                pierced[i].push(disc(v.xy("at").unwrap_or_default(), d / 2., 8., true, ROUGH));
            }
        }
        out.drills.sort_by_key(|d| std::cmp::Reverse(d.count));
        let least = |all: &mut dyn Iterator<Item = f64>| all.reduce(f64::min);
        out.drill = least(&mut out.drills.iter().filter(|d| !d.slot).map(|d| d.size[0]));
        out.track = least(&mut board.items().iter().filter(|n| matches!(n.key(), "segment" | "arc")).filter_map(|n| n.get("width")?.num(0)));
        out.gap = narrowest(&self.copper);
        let general = board.get("general").and_then(|g| g.get("thickness")).and_then(|t| t.num(0)).unwrap_or(1.6);
        out.thickness = thickness(board.get("setup"), board.get("layers"), general);

        let mut drawn: HashMap<usize, Vec<&Piece>> = HashMap::new();
        for p in self.copper.iter().filter(|p| p.kind == KB_ITEM_PAD) {
            if let Some(k) = self.pads.get(&p.owner) {
                drawn.entry(*k).or_default().push(p);
            }
        }
        let of_pad = |k: usize, side: usize| -> Vec<&Piece> {
            drawn.get(&k).into_iter().flatten().filter(|p| p.layer == [0, 31][side]).copied().collect()
        };

        // The outline of the board. Lines of a footprint with copper beyond them are a hole in it.
        let mut edges = drawings(&board, "Edge.Cuts", None);
        let mut inner = vec![];
        let mut closes = false;
        for (i, (n, place)) in parts.iter().enumerate() {
            let own = drawings(n, "Edge.Cuts", Some(place));
            if own.is_empty() {
                continue;
            }
            let area = within(&own, EDGE).filter(|a| a.len() < 2);
            closes = area.is_some();
            let beyond = area.as_ref().is_some_and(|area| (starts[i]..starts[i + 1]).any(|k| {
                let side = usize::from(!faces(pads[k].n)[0]);
                let copper = joined(pads[k].covers(side, &of_pad(k, side), 0.));
                !copper.is_empty() && combine(area, &copper, OverlayRule::Intersect).is_empty()
            }));
            match area.filter(|_| beyond) {
                Some(area) => inner.extend(area),
                None => edges.extend(own),
            }
        }
        let outline = if edges.is_empty() { closes.then(Vec::new) } else { within(&edges, EDGE) };
        if let Some(mut areas) = outline.filter(|a| !a.is_empty()) {
            if !inner.is_empty() {
                areas = combine(&areas, &inner, OverlayRule::Difference);
            }
            let all = || areas.iter().filter_map(|a| a.first()).flatten();
            let span = |of: fn(&Point) -> i32| all().map(of).max().zip(all().map(of).min()).map_or(0., |(b, a)| (f64::from(b) - f64::from(a)) / 1e6);
            let whole = if options.board_holes {
                square(&areas) - holes
            } else {
                areas.iter().map(|a| size(&a[..1].to_vec())).sum::<f64>() / 1e12
            };
            out.outline = Some([span(|p| p.x), span(|p| p.y), whole]);
        }

        // What the parts take up: their courtyards, and pads and holes that go through to the other side.
        for side in 0..2 {
            let mut taken = vec![];
            for (n, place) in &parts {
                if let Some(yard) = within(&drawings(n, ["F.CrtYd", "B.CrtYd"][side], Some(place)), YARD) {
                    taken.extend(trimmed(yard).into_iter().flat_map(|a| cut_apart(&a)));
                }
            }
            for (k, p) in pads.iter().enumerate().filter(|(_, p)| hole(p.n).is_some()) {
                if p.n.arg(1) == "np_thru_hole" {
                    taken.extend(p.drilled(false));
                    continue;
                }
                let net = p.n.get("net").map(|n| if n.items().len() > 2 { n.arg(1) } else { n.arg(0) }).unwrap_or_default();
                let own = p.clearance.or_else(|| close.get(&net).copied()).unwrap_or(usual);
                taken.extend(p.covers(side, &of_pad(k, side), own.min(usual)));
            }
            out.taken[side] = square(&joined(taken));
        }

        for (side, pierced) in pierced.iter_mut().enumerate() {
            let layer = [0, 31][side];
            let mut all = vec![];
            for (k, p) in pads.iter().enumerate() {
                if faces(p.n)[side] {
                    all.extend(p.covers(side, &of_pad(k, side), 0.));
                }
                pierced.extend(p.drilled(true));
            }
            // Letters cut out of their ground are cut out of nothing else.
            let cut: BTreeSet<u32> = self.copper.iter().filter(|p| p.cut && p.layer == layer).map(|p| p.owner).collect();
            let mut own: BTreeMap<u32, [Vec<Contour>; 2]> = BTreeMap::new();
            // A text counts as the box around it, as in KiCad.
            let mut texts: BTreeMap<u32, Vec<&Shape>> = BTreeMap::new();
            for p in self.copper.iter().filter(|p| p.layer == layer && p.kind != KB_ITEM_PAD) {
                if self.texts.contains_key(&p.owner) && !cut.contains(&p.owner) {
                    texts.entry(p.owner).or_default().push(&p.shape);
                    continue;
                }
                let shapes = covers(&p.shape, 0.);
                if cut.contains(&p.owner) {
                    own.entry(p.owner).or_default()[usize::from(p.cut)].extend(shapes);
                } else {
                    all.extend(shapes);
                }
            }
            all.extend(texts.into_iter().filter_map(|(owner, shapes)| boxed(shapes.into_iter(), self.texts[&owner])));
            for [ground, letters] in own.into_values() {
                all.extend(combine(&joined(ground), &joined(letters), OverlayRule::Difference).into_iter().flat_map(|a| cut_apart(&a)));
            }
            let mut copper = joined(all);
            if options.copper_holes {
                copper = combine(&copper, &joined(std::mem::take(pierced)), OverlayRule::Difference);
            }
            out.copper[side] = square(&copper);
        }
        Ok(out)
    }
}
/// An area with holes as contours without.
fn cut_apart(area: &Area) -> Vec<Contour> {
    let mut todo = vec![area.clone()];
    let mut out = vec![];
    while let Some(area) = todo.pop() {
        if area.len() < 2 {
            out.extend(area);
            continue;
        }
        let all = || area.iter().flatten();
        let (l, r) = (all().map(|p| p.x).min().unwrap_or(0), all().map(|p| p.x).max().unwrap_or(0));
        let (t, b) = (all().map(|p| p.y).min().unwrap_or(0), all().map(|p| p.y).max().unwrap_or(0));
        // Through the middle of a hole, which then is none.
        let xs = || area[1].iter().map(|p| p.x);
        let mid = xs().min().unwrap_or(0) / 2 + xs().max().unwrap_or(0) / 2;
        let half = |l: i32, r: i32| vec![vec![Point::new(l, t), Point::new(r, t), Point::new(r, b), Point::new(l, b)]];
        for h in [half(l, mid), half(mid, r)] {
            todo.extend(combine(std::slice::from_ref(&area), &[h], OverlayRule::Intersect));
        }
    }
    out
}

impl Doc {
    /// The radius of the hole of a via that leaves out copper nothing joins, and the layers it has
    /// copper on all the same.
    fn dropped(&self, t: Raw) -> R<(Option<f64>, Vec<usize>)> {
        if (t.uuid_hi, t.uuid_lo) == (0, 0) || !self.source(t)?.contains("(remove_unused_layers") {
            return Ok((None, vec![]));
        }
        let n = self.expression(t)?;
        let says = |k: &str| n.get(k).is_some_and(|v| v.arg(0) != "no");
        if !says("remove_unused_layers") {
            return Ok((None, vec![]));
        }
        let named = |k: &str| n.get(k).into_iter().flat_map(|l| l.items().iter().skip(1)).map(|l| drills::ordinal(&l.text())).collect::<Vec<_>>();
        let mut always = named("zone_layer_connections");
        if says("keep_end_layers") {
            always.extend(named("layers"));
        }
        Ok((n.get("drill").and_then(|d| d.num(0)).map(|d| d / 2.), always))
    }
    /// Everything that counting the board needs, so that it can be done elsewhere.
    pub(super) fn counting(&mut self, path: &Path) -> R<Counting> {
        if self.kind != KB_DOC_BOARD {
            return Err("Only a board has statistics".into());
        }
        let text = self.render()?;
        let scene = self.scene()?;
        let place: HashMap<i32, usize> = self.layers.iter().filter(|l| l.copper).map(|l| (l.id, drills::ordinal(&l.name))).collect();
        let mut copper = vec![];
        let mut texts = HashMap::new();
        let mut grounds: HashMap<u32, bool> = HashMap::new();
        let mut vias: HashMap<u32, (Option<f64>, Vec<usize>)> = HashMap::new();
        for (item, &owner) in scene.items().iter().zip(&self.owners) {
            let Some(&layer) = place.get(&item.layer) else { continue };
            let t = self.items[owner as usize];
            // The outline of a zone is not copper, and the number of a pad neither.
            let counts = match (&item.shape, t.kind) {
                (Shape::Text(..), _) => false,
                (Shape::Polygon(_, w), KB_ITEM_ZONE) => *w == 0.,
                (_, KB_ITEM_ZONE) => false,
                // Nor is the text of a dimension counted.
                (Shape::Strokes(..) | Shape::Polygon(..), KB_ITEM_DIMENSION) => false,
                _ => true,
            };
            if !counts {
                continue;
            }
            if matches!(t.kind, KB_ITEM_TEXT | KB_ITEM_FIELD) {
                let boxes = match grounds.get(&owner) {
                    Some(known) => *known,
                    None => {
                        // One without an id cannot be looked up, and is taken for a plain text.
                        let cells: Vec<Shape> = match self.expression(t) {
                            Ok(n) if n.key().ends_with("text_box") => ground(&n).into_iter().collect(),
                            Ok(n) if n.key() == "table" => n.get("cells").into_iter().flat_map(|c| c.all("table_cell")).filter_map(ground).collect(),
                            _ => vec![],
                        };
                        let found = !cells.is_empty();
                        copper.extend(cells.into_iter().map(|shape| Piece { shape, layer, net: 0, kind: t.kind, owner, cut: false, bare: None }));
                        grounds.insert(owner, found);
                        found
                    }
                };
                match (boxes, &item.shape) {
                    // Its letters are within it.
                    (true, Shape::Strokes(..) | Shape::Polygon(_, 0.)) => continue,
                    (true, _) => {}
                    _ => drop(texts.insert(owner, mm(t.angle.into()))),
                }
            }
            let net = if t.net_len == 0 { 0 } else { crate::canvas::net_key(self.text_at(t.net_off, t.net_len)?) };
            let bare = match t.kind {
                KB_ITEM_VIA => {
                    let (radius, always) = match vias.entry(owner) {
                        Entry::Occupied(known) => known.into_mut(),
                        Entry::Vacant(new) => new.insert(self.dropped(t)?),
                    };
                    radius.filter(|_| !always.contains(&layer))
                }
                _ => None,
            };
            copper.push(Piece { shape: item.shape.clone(), layer, net, kind: t.kind, owner, cut: item.color == 0x10161eff, bare });
        }
        let mut pads = HashMap::new();
        let mut nets = BTreeSet::new();
        for (i, t) in self.items.iter().enumerate().filter(|(_, t)| t.kind == KB_ITEM_PAD) {
            pads.insert(i as u32, pads.len());
            nets.insert(self.text_at(t.net_off, t.net_len)?.to_owned());
        }
        let project = path.with_extension("kicad_pro");
        let settings: Value = std::fs::read(&project).ok().and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default();
        let classes: Vec<(String, f64)> = settings.pointer("/net_settings/classes").and_then(Value::as_array).into_iter().flatten()
            .filter_map(|c| Some((c["name"].as_str()?.to_owned(), c["clearance"].as_f64()?))).collect();
        let usual = classes.iter().find(|c| c.0 == "Default").map_or(0.2, |c| c.1);
        let mut close = HashMap::new();
        if classes.iter().any(|c| c.1 < usual) {
            for net in nets {
                let found = dispatch("pcb.query_netclass", &serde_json::json!({ "project": project, "net": net }))?;
                let own = classes.iter().find(|c| Some(c.0.as_str()) == found["primary"].as_str()).map(|c| c.1);
                close.extend(own.filter(|c| *c < usual).map(|c| (net, c)));
            }
        }
        Ok(Counting { text, copper, texts, pads, close, usual })
    }
}

#[cfg(test)]
#[path = "statistics_tests.rs"]
mod tests;
