//! The points by which a zone or a drawing is taken hold of, and what it becomes when one of them
//! is moved, added or removed. The rules are KiCad's point editor's: a side keeps its direction
//! and slides between its neighbours, the corner across from a rectangle's stays.
use crate::{canvas::XY, engine::Dimension};
use serde::{Deserialize, Serialize};
use std::f64::consts::TAU;

/// The points of an item, without its width, layer or fill.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Figure {
    Line(XY, XY),
    Rect(XY, XY),
    /// A rectangle with a centre handle and an optional corner radius (0 when sharp).
    RoundedRect(XY, XY, f64),
    /// The centre, and a point on it.
    Circle(XY, XY),
    /// Start, a point on the way, end.
    Arc(XY, XY, XY),
    Curve([XY; 4]),
    Oval(Oval),
    /// Lines one after another that do not close.
    Path(Vec<XY>),
    /// Closed outlines: the first is the shape or the zone, the others its holes.
    Poly(Vec<Vec<XY>>),
    Dimension(Box<Dimension>),
    /// A reference image resized uniformly around its opposite corner or moved by its centre.
    Picture(Box<PictureBox>),
    /// A table resized by dragging its column and row divider handles.
    Table(Box<TableBox>),
}

/// A table's top-left origin, rotation in degrees, column widths and row heights in mm.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TableBox {
    pub origin: XY,
    pub angle: f64,
    pub widths: Vec<f64>,
    pub heights: Vec<f64>,
}
impl TableBox {
    fn to_world(&self, local: XY) -> XY {
        let (s, c) = self.angle.to_radians().sin_cos();
        exact([
            self.origin[0] + c * local[0] + s * local[1],
            self.origin[1] + c * local[1] - s * local[0],
        ])
    }
    fn to_local(&self, world: XY) -> XY {
        let (s, c) = self.angle.to_radians().sin_cos();
        let [dx, dy] = sub(world, self.origin);
        [c * dx - s * dy, s * dx + c * dy]
    }
    fn grips(&self) -> Vec<(Grip, XY)> {
        let mut out = Vec::with_capacity(self.widths.len() + self.heights.len());
        let mut x = 0.;
        for (c, &w) in self.widths.iter().enumerate() {
            x += w;
            out.push((Grip::Point(c), self.to_world([x, 0.])));
        }
        let cols = self.widths.len();
        let mut y = 0.;
        for (r, &h) in self.heights.iter().enumerate() {
            y += h;
            out.push((Grip::Point(cols + r), self.to_world([0., y])));
        }
        out
    }
    fn moved(&mut self, grip: Grip, to: XY) {
        let Grip::Point(i) = grip else { return };
        let [lx, ly] = self.to_local(to);
        if i < self.widths.len() {
            let before: f64 = self.widths[..i].iter().sum();
            self.widths[i] = ((lx - before).max(0.5) * 1e6).round() / 1e6;
        } else if let Some(r) = i.checked_sub(self.widths.len()).filter(|&r| r < self.heights.len()) {
            let before: f64 = self.heights[..r].iter().sum();
            self.heights[r] = ((ly - before).max(0.5) * 1e6).round() / 1e6;
        }
    }
    fn lines(&self) -> Vec<Vec<XY>> {
        let total_w: f64 = self.widths.iter().sum();
        let total_h: f64 = self.heights.iter().sum();
        let mut out = Vec::with_capacity(self.widths.len() + self.heights.len() + 2);
        let mut x = 0.;
        out.push(vec![self.to_world([0., 0.]), self.to_world([0., total_h])]);
        for &w in &self.widths {
            x += w;
            out.push(vec![self.to_world([x, 0.]), self.to_world([x, total_h])]);
        }
        let mut y = 0.;
        out.push(vec![self.to_world([0., 0.]), self.to_world([total_w, 0.])]);
        for &h in &self.heights {
            y += h;
            out.push(vec![self.to_world([0., y]), self.to_world([total_w, y])]);
        }
        out
    }
    fn flat(&self) -> bool {
        self.widths.is_empty()
            || self.heights.is_empty()
            || self.widths.iter().chain(&self.heights).any(|&v| v < 1e-3)
    }
}

/// A reference image's centre, unscaled dimensions in mm, uniform scale and rotation in degrees.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PictureBox {
    pub center: XY,
    pub base_mm: XY,
    pub scale: f64,
    pub angle: f64,
}
impl PictureBox {
    pub fn corners(&self) -> [XY; 4] {
        let (s, c) = self.angle.to_radians().sin_cos();
        let [hw, hh] = [self.base_mm[0] * self.scale / 2., self.base_mm[1] * self.scale / 2.];
        [[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]].map(|[kx, ky]| {
            let [x, y] = [kx * hw, ky * hh];
            exact([self.center[0] + x * c + y * s, self.center[1] - x * s + y * c])
        })
    }
    fn moved(&mut self, grip: Grip, to: XY) {
        match grip {
            Grip::Point(0) => self.center = exact(to),
            Grip::Corner(_, i) => {
                let c = self.corners();
                let opp = c[(i + 2) % 4];
                let diag = sub(c[i], opp);
                let len2 = dot(diag, diag);
                if len2 < 1e-12 {
                    return;
                }
                let proj = dot(sub(to, opp), diag) / len2;
                let max_base = self.base_mm[0].max(self.base_mm[1]).max(1e-6);
                let min_base = self.base_mm[0].min(self.base_mm[1]).max(1e-6);
                let lo = (1e-3 / min_base).max(1e-4);
                let hi = (2000. / max_base).min(1e4);
                let new_scale = ((self.scale * proj).clamp(lo, hi) * 1e6).round() / 1e6;
                let ratio = new_scale / self.scale;
                self.center = exact([
                    opp[0] + (self.center[0] - opp[0]) * ratio,
                    opp[1] + (self.center[1] - opp[1]) * ratio,
                ]);
                self.scale = new_scale;
            }
            _ => {}
        }
    }
}

fn clamp_radius(a: XY, b: XY, r: f64) -> f64 {
    let max_r = (a[0] - b[0]).abs().min((a[1] - b[1]).abs()) / 2.;
    (r.clamp(0., max_r) * 1e6).round() / 1e6
}

fn rounded_outline(a: XY, b: XY, r: f64) -> Vec<XY> {
    let v = square(a, b);
    let r = clamp_radius(a, b, r);
    if r < 1e-6 {
        return v.iter().chain(v.first()).copied().collect();
    }
    let (x0, y0, x1, y1) = (v[0][0], v[0][1], v[2][0], v[2][1]);
    let arcs = [
        ([x1 - r, y0 + r], -TAU / 4., 0.),
        ([x1 - r, y1 - r], 0., TAU / 4.),
        ([x0 + r, y1 - r], TAU / 4., TAU / 2.),
        ([x0 + r, y0 + r], TAU / 2., 3. * TAU / 4.),
    ];
    let mut out = Vec::with_capacity(4 * 9 + 1);
    for (c, from, to) in arcs {
        for k in 0..=8 {
            let t = from + (to - from) * (k as f64 / 8.);
            out.push([c[0] + r * t.cos(), c[1] + r * t.sin()]);
        }
    }
    if let Some(&first) = out.first() {
        out.push(first);
    }
    out
}

/// An ellipse, or the part of one between two angles. All angles are in degrees.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Oval {
    pub center: XY,
    pub long: f64,
    pub short: f64,
    /// Where the long radius points: 0 right, 90 down.
    pub turn: f64,
    #[serde(default)]
    pub part: Option<[f64; 2]>,
}
impl Oval {
    /// The upright one that fills a box.
    pub fn between(a: XY, b: XY) -> Self {
        let half = [0, 1].map(|i| ((a[i] - b[i]).abs() * 5e5).round() / 1e6);
        let center = exact([(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.]);
        let (long, short, turn) = if half[0] >= half[1] { (half[0], half[1], 0.) } else { (half[1], half[0], 90.) };
        Self { center, long, short, turn, part: None }
    }
    pub fn at(&self, angle: f64) -> XY {
        let ((s, c), (y, x)) = (self.turn.to_radians().sin_cos(), angle.to_radians().sin_cos());
        let (x, y) = (self.long * x, self.short * y);
        [self.center[0] + x * c - y * s, self.center[1] + x * s + y * c]
    }
    pub fn ends(&self) -> Option<[XY; 2]> {
        self.part.map(|p| p.map(|a| self.at(a)))
    }
    /// The angle towards `p`, the one within half a turn of `near`.
    pub fn angle_to(&self, p: XY, near: f64) -> f64 {
        let (s, c) = self.turn.to_radians().sin_cos();
        let d = sub(p, self.center);
        let least = |v: f64| v.max(1e-6);
        let a = ((-d[0] * s + d[1] * c) / least(self.short)).atan2((d[0] * c + d[1] * s) / least(self.long)).to_degrees();
        let a = a + ((near - a) / 360.).round() * 360.;
        (a * 1e6).round() / 1e6
    }
    fn moved(&mut self, i: usize, to: XY) {
        let v = sub(to, self.center);
        match (i, self.part) {
            (0, _) => self.center = to,
            (1, _) => {
                self.long = (v[0].hypot(v[1]) * 1e6).round() / 1e6;
                self.turn = (v[1].atan2(v[0]).to_degrees() * 1e6).round() / 1e6;
            }
            (2, _) => {
                let (s, c) = self.turn.to_radians().sin_cos();
                self.short = ((v[1] * c - v[0] * s).abs() * 1e6).round() / 1e6;
            }
            // Its beginning takes the end along.
            (3, Some([from, to_angle])) => {
                let a = self.angle_to(to, from);
                self.part = Some([a, a + to_angle - from]);
            }
            (_, Some([from, end])) => self.part = Some([from, self.angle_to(to, end)]),
            _ => {}
        }
    }
    pub fn line(&self) -> Vec<XY> {
        let [from, to] = self.part.unwrap_or([0., 360.]);
        let sweep = if (to - from).abs() >= 360. { 360. } else { (to - from).rem_euclid(360.) };
        (0..=72).map(|k| self.at(from + sweep * k as f64 / 72.)).collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grip {
    /// Of this outline, this corner.
    Corner(usize, usize),
    /// The side after that corner.
    Side(usize, usize),
    /// One of the few points of the other shapes, in their order.
    Point(usize),
}

/// What removing a corner leaves.
#[derive(Clone, Debug, PartialEq)]
pub enum Left {
    Figure(Figure),
    /// Three corners less one is nothing.
    Nothing,
}

/// The points that are far enough apart, at this scale, to tell them from the item itself.
pub fn spread(all: Vec<(Grip, XY)>, reach: f64) -> Vec<(Grip, XY)> {
    let least = 6. * reach;
    let far = |a: XY, b: XY| dist(a, b) >= least;
    if !all.iter().any(|g| far(g.1, all[0].1)) {
        return vec![];
    }
    let corner = |g: Grip| all.iter().find(|a| a.0 == g).map(|a| a.1);
    let wide = |g: &(Grip, XY)| match g.0 {
        Grip::Side(c, i) => corner(Grip::Corner(c, i)).is_some_and(|a| far(a, g.1) || dist(a, g.1) * 2. >= least),
        _ => true,
    };
    all.iter().filter(|g| wide(g)).copied().collect()
}
/// The one nearest to `at` within `reach`. A corner comes before a side beside it,
/// while point grips (centre, radius, table dividers) compete with both by distance.
pub fn nearest_grip(grips: &[(Grip, XY)], at: XY, reach: f64) -> Option<Grip> {
    let best = |pred: fn(&Grip) -> bool| {
        grips
            .iter()
            .filter(|(g, _)| pred(g))
            .map(|&(g, p)| (dist(p, at), g))
            .filter(|&(d, _)| d <= reach)
            .min_by(|a, b| a.0.total_cmp(&b.0))
    };
    let corner = best(|g| matches!(g, Grip::Corner(..)));
    let point = best(|g| matches!(g, Grip::Point(..)));
    let side = best(|g| matches!(g, Grip::Side(..)));
    let base = corner.or(side);
    match (point, base) {
        (Some(p), Some(b)) => Some(if p.0 < b.0 { p.1 } else { b.1 }),
        (Some(p), None) => Some(p.1),
        (None, Some(b)) => Some(b.1),
        (None, None) => None,
    }
}
fn sub(a: XY, b: XY) -> XY {
    [a[0] - b[0], a[1] - b[1]]
}
fn dot(a: XY, b: XY) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn cross(a: XY, b: XY) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn dist(a: XY, b: XY) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}
fn along(a: XY, b: XY, t: f64) -> XY {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}
/// To the nanometre that KiCad keeps.
fn exact(p: XY) -> XY {
    p.map(|v| (v * 1e6).round() / 1e6)
}
fn nearest(a: XY, b: XY, p: XY) -> XY {
    let d = sub(b, a);
    let len = dot(d, d);
    if len == 0. { a } else { along(a, b, (dot(sub(p, a), d) / len).clamp(0., 1.)) }
}
/// The corners from the upper left, clockwise.
fn square(a: XY, b: XY) -> [XY; 4] {
    let (x0, y0, x1, y1) = (a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1]));
    [[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
}
/// Centre, radius, first angle and turn of the arc through three points.
fn circle(a: XY, m: XY, b: XY) -> Option<(XY, f64, f64, f64)> {
    let (u, v) = (sub(m, a), sub(b, a));
    let d = 2. * cross(u, v);
    if d.abs() < 1e-9 {
        return None;
    }
    let (p, q) = (dot(u, u), dot(v, v));
    let c = [a[0] + (v[1] * p - u[1] * q) / d, a[1] + (u[0] * q - v[0] * p) / d];
    let angle = |p: XY| (p[1] - c[1]).atan2(p[0] - c[0]);
    let from = angle(a);
    let (mid, end) = ((angle(m) - from).rem_euclid(TAU), (angle(b) - from).rem_euclid(TAU));
    Some((c, dist(c, a), from, if mid < end { end } else { end - TAU }))
}
fn round(points: &[XY]) -> impl Iterator<Item = (XY, XY)> + '_ {
    points.iter().copied().zip(points.iter().copied().cycle().skip(1))
}

/// The side after corner `i`, slid so that it passes through `to`.
fn slide(points: &[XY], i: usize, to: XY) -> (XY, XY) {
    let n = points.len();
    slid(Some(points[(i + n - 1) % n]), points[i], points[(i + 1) % n], Some(points[(i + 2) % n]), to)
}
/// The side from `a` to `b` with what is before and after it, if anything is.
fn slid(before: Option<XY>, a: XY, b: XY, after: Option<XY>, to: XY) -> (XY, XY) {
    let d = sub(b, a);
    let len = d[0].hypot(d[1]).max(1e-12);
    let normal = [-d[1] / len, d[0] / len];
    let by = dot(sub(to, a), normal);
    // Along its neighbour, or straight across when that runs nearly the same way as the side.
    let end = |corner: XY, neighbour: Option<XY>| {
        let straight = [corner[0] + normal[0] * by, corner[1] + normal[1] * by];
        let Some(neighbour) = neighbour else { return exact(straight) };
        let way = sub(corner, neighbour);
        let rise = dot(way, normal);
        if rise.abs() < 0.1 * way[0].hypot(way[1]) {
            return exact(straight);
        }
        exact([corner[0] + way[0] * by / rise, corner[1] + way[1] * by / rise])
    };
    (end(a, before), end(b, after))
}

impl Figure {
    pub fn grips(&self) -> Vec<(Grip, XY)> {
        let point = |v: &[XY]| v.iter().enumerate().map(|(i, p)| (Grip::Point(i), *p)).collect::<Vec<_>>();
        let ring = |c: usize, v: &[XY]| {
            let corners = v.iter().enumerate().map(|(i, p)| (Grip::Corner(c, i), *p));
            let sides = round(v).enumerate().map(|(i, (a, b))| (Grip::Side(c, i), along(a, b, 0.5)));
            corners.chain(sides).collect::<Vec<_>>()
        };
        match self {
            Self::Line(a, b) => point(&[*a, *b]),
            Self::Circle(c, e) => point(&[*c, *e]),
            Self::Arc(a, m, b) => point(&[*a, *m, *b]),
            Self::Curve(v) => point(v),
            Self::Dimension(d) => point(&d.grips()),
            Self::Rect(a, b) => ring(0, &square(*a, *b)),
            Self::RoundedRect(a, b, r) => {
                let v = square(*a, *b);
                let mut all = ring(0, &v);
                let center = exact([(v[0][0] + v[2][0]) / 2., (v[0][1] + v[2][1]) / 2.]);
                let cr = clamp_radius(*a, *b, *r);
                let inset = ((v[2][1] - v[0][1]) * 0.15).min(0.5);
                all.push((Grip::Point(0), center));
                all.push((Grip::Point(1), exact([v[1][0] - cr, v[0][1] + inset])));
                all
            }
            Self::Picture(p) => {
                let mut all: Vec<_> = p.corners().into_iter().enumerate().map(|(i, pt)| (Grip::Corner(0, i), pt)).collect();
                all.push((Grip::Point(0), p.center));
                all
            }
            Self::Table(t) => t.grips(),
            Self::Oval(o) => point(&[o.center, o.at(0.), o.at(90.)].into_iter().chain(o.ends().into_iter().flatten()).collect::<Vec<_>>()),
            Self::Path(v) => {
                let mut all = ring(0, v);
                all.pop();
                all
            }
            Self::Poly(all) => all.iter().enumerate().flat_map(|(c, v)| ring(c, v)).collect(),
        }
    }
    pub fn grip_at(&self, at: XY, reach: f64) -> Option<Grip> {
        nearest_grip(&self.grips(), at, reach)
    }

    /// What it becomes with that grip at `to`.
    pub fn moved(&self, grip: Grip, to: XY) -> Figure {
        let mut new = self.clone();
        match (&mut new, grip) {
            (Self::Line(a, b), Grip::Point(i)) => *(if i == 0 { a } else { b }) = to,
            (Self::Arc(a, m, b), Grip::Point(i)) => *[a, m, b][i.min(2)] = to,
            (Self::Curve(v), Grip::Point(i)) => {
                // An end takes its handle along.
                let by = sub(to, v[i]);
                v[i] = to;
                if let Some(h) = [1, usize::MAX, usize::MAX, 2].get(i).filter(|h| **h < 4) {
                    v[*h] = exact([v[*h][0] + by[0], v[*h][1] + by[1]]);
                }
            }
            (Self::Circle(c, e), Grip::Point(0)) => {
                *e = exact([e[0] + to[0] - c[0], e[1] + to[1] - c[1]]);
                *c = to;
            }
            (Self::Circle(_, e), Grip::Point(_)) => *e = to,
            (Self::Dimension(d), Grip::Point(i)) => **d = d.moved(i, to),
            (Self::Rect(a, b), Grip::Corner(_, i)) => {
                let across = square(*a, *b)[(i + 2) % 4];
                let v = square(across, to);
                (*a, *b) = (v[0], v[2]);
            }
            (Self::Rect(a, b), Grip::Side(_, i)) => {
                let mut v = square(*a, *b);
                match i {
                    0 => v[0][1] = to[1],
                    1 => v[2][0] = to[0],
                    2 => v[2][1] = to[1],
                    _ => v[0][0] = to[0],
                }
                let v = square(v[0], v[2]);
                (*a, *b) = (v[0], v[2]);
            }
            (Self::RoundedRect(a, b, r), Grip::Corner(_, i)) => {
                let across = square(*a, *b)[(i + 2) % 4];
                let v = square(across, to);
                (*a, *b) = (v[0], v[2]);
                *r = clamp_radius(*a, *b, *r);
            }
            (Self::RoundedRect(a, b, r), Grip::Side(_, i)) => {
                let mut v = square(*a, *b);
                match i {
                    0 => v[0][1] = to[1],
                    1 => v[2][0] = to[0],
                    2 => v[2][1] = to[1],
                    _ => v[0][0] = to[0],
                }
                let v = square(v[0], v[2]);
                (*a, *b) = (v[0], v[2]);
                *r = clamp_radius(*a, *b, *r);
            }
            (Self::RoundedRect(a, b, _), Grip::Point(0)) => {
                let c = [(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.];
                let d = sub(to, c);
                *a = exact([a[0] + d[0], a[1] + d[1]]);
                *b = exact([b[0] + d[0], b[1] + d[1]]);
            }
            (Self::RoundedRect(a, b, r), Grip::Point(1)) => {
                let v = square(*a, *b);
                *r = clamp_radius(*a, *b, v[2][0] - to[0]);
            }
            (Self::Picture(p), g) => p.moved(g, to),
            (Self::Table(t), g) => t.moved(g, to),
            (Self::Oval(o), Grip::Point(i)) => o.moved(i, to),
            (Self::Path(v), Grip::Corner(_, i)) => v[i] = to,
            (Self::Path(v), Grip::Side(_, i)) => {
                let before = i.checked_sub(1).map(|i| v[i]);
                (v[i], v[i + 1]) = slid(before, v[i], v[i + 1], v.get(i + 2).copied(), to);
            }
            (Self::Poly(all), Grip::Corner(c, i)) => all[c][i] = to,
            (Self::Poly(all), Grip::Side(c, i)) => {
                let v = &mut all[c];
                let n = v.len();
                (v[i], v[(i + 1) % n]) = slide(v, i, to);
            }
            _ => {}
        }
        new
    }

    /// A corner where it is nearest to `at`. A line or an arc falls in two there.
    pub fn with_corner(&self, at: XY) -> Option<(Figure, Option<Figure>)> {
        match self {
            Self::Poly(all) => {
                let sides = all.iter().enumerate().flat_map(|(c, v)| round(v).enumerate().map(move |(i, s)| (c, i, s)));
                let (c, i, (a, b)) = sides.min_by(|x, y| dist(nearest(x.2.0, x.2.1, at), at).total_cmp(&dist(nearest(y.2.0, y.2.1, at), at)))?;
                let mut new = all.clone();
                new[c].insert(i + 1, cut(a, b, at));
                Some((Self::Poly(new), None))
            }
            Self::Path(v) => {
                let off = |s: &[XY]| dist(nearest(s[0], s[1], at), at);
                let (i, s) = v.windows(2).enumerate().min_by(|x, y| off(x.1).total_cmp(&off(y.1)))?;
                let mut new = v.clone();
                new.insert(i + 1, cut(s[0], s[1], at));
                Some((Self::Path(new), None))
            }
            Self::Line(a, b) => {
                let p = cut(*a, *b, at);
                Some((Self::Line(*a, p), Some(Self::Line(p, *b))))
            }
            Self::Arc(a, m, b) => {
                let (c, r, from, turn) = circle(*a, *m, *b)?;
                let on = |t: f64| exact([c[0] + r * (from + turn * t).cos(), c[1] + r * (from + turn * t).sin()]);
                let asked = ((at[1] - c[1]).atan2(at[0] - c[0]) - from) * turn.signum();
                let t = asked.rem_euclid(TAU) / turn.abs();
                let t = if (0.001..0.999).contains(&t) { t } else { 0.5 };
                Some((Self::Arc(*a, on(t / 2.), on(t)), Some(Self::Arc(on(t), on((1. + t) / 2.), *b))))
            }
            _ => None,
        }
    }
    pub fn without(&self, grip: Grip) -> Option<Left> {
        if let (Self::Path(v), Grip::Corner(_, i)) = (self, grip) {
            let mut v = v.clone();
            v.remove(i);
            return Some(Left::Figure(if let [a, b] = v[..] { Self::Line(a, b) } else { Self::Path(v) }));
        }
        let (Self::Poly(all), Grip::Corner(c, i)) = (self, grip) else { return None };
        let mut new = all.clone();
        if new.get(c)?.len() > 3 {
            new[c].remove(i);
        } else if c > 0 {
            new.remove(c);
        } else {
            return Some(Left::Nothing);
        }
        Some(Left::Figure(Self::Poly(new)))
    }

    /// Whether an outline crosses itself or another, which KiCad does not take.
    pub fn crosses(&self) -> bool {
        let Self::Poly(all) = self else { return false };
        let sides: Vec<(usize, usize, usize, XY, XY)> =
            all.iter().enumerate().flat_map(|(c, v)| round(v).enumerate().map(move |(i, (a, b))| (c, i, v.len(), a, b))).collect();
        sides.iter().enumerate().any(|(k, &(c, i, n, a, b))| {
            sides[k + 1..].iter().any(|&(d, j, _, p, q)| {
                let beside = c == d && (j == i + 1 || i == 0 && j == n - 1);
                if beside || a[0].max(b[0]) < p[0].min(q[0]) || p[0].max(q[0]) < a[0].min(b[0]) || a[1].max(b[1]) < p[1].min(q[1]) || p[1].max(q[1]) < a[1].min(b[1]) {
                    return false;
                }
                let (u, v) = (sub(b, a), sub(q, p));
                let (s1, s2) = (cross(u, sub(p, a)), cross(u, sub(q, a)));
                let (s3, s4) = (cross(v, sub(a, p)), cross(v, sub(b, p)));
                s1 * s2 < -1e-18 && s3 * s4 < -1e-18
            })
        })
    }
    /// Whether anything is left to see of it.
    pub fn flat(&self) -> bool {
        const LEAST: f64 = 1e-6;
        match self {
            Self::Line(a, b) | Self::Circle(a, b) => dist(*a, *b) < LEAST,
            Self::Dimension(d) => d.flat(),
            Self::Rect(a, b) | Self::RoundedRect(a, b, _) => (a[0] - b[0]).abs() < LEAST || (a[1] - b[1]).abs() < LEAST,
            Self::Picture(p) => p.scale <= 0. || p.base_mm[0] * p.scale < 1e-3 || p.base_mm[1] * p.scale < 1e-3,
            Self::Table(t) => t.flat(),
            Self::Arc(a, m, b) => circle(*a, *m, *b).is_none(),
            Self::Curve(v) => v.iter().all(|p| dist(*p, v[0]) < LEAST),
            Self::Oval(o) => o.long < LEAST || o.short < LEAST,
            Self::Path(v) => v.iter().all(|p| dist(*p, v[0]) < LEAST),
            Self::Poly(all) => all.iter().any(|v| v.len() < 3 || round(v).map(|(a, b)| cross(a, b)).sum::<f64>().abs() < LEAST * LEAST),
        }
    }

    /// Its lines, for drawing it while it changes.
    pub fn lines(&self) -> Vec<Vec<XY>> {
        let bent = |f: &dyn Fn(f64) -> XY| vec![(0..=48).map(|k| f(k as f64 / 48.)).collect::<Vec<XY>>()];
        let closed = |v: &[XY]| v.iter().chain(v.first()).copied().collect::<Vec<XY>>();
        match self {
            Self::Line(a, b) => vec![vec![*a, *b]],
            Self::Dimension(d) => d.art().lines.iter().map(|l| l.to_vec()).collect(),
            Self::Rect(a, b) => vec![closed(&square(*a, *b))],
            Self::RoundedRect(a, b, r) => vec![rounded_outline(*a, *b, *r)],
            Self::Picture(p) => vec![closed(&p.corners())],
            Self::Table(t) => t.lines(),
            Self::Circle(c, e) => bent(&|t| [c[0] + dist(*c, *e) * (t * TAU).cos(), c[1] + dist(*c, *e) * (t * TAU).sin()]),
            Self::Arc(a, m, b) => match circle(*a, *m, *b) {
                Some((c, r, from, turn)) => bent(&|t| [c[0] + r * (from + turn * t).cos(), c[1] + r * (from + turn * t).sin()]),
                None => vec![vec![*a, *m, *b]],
            },
            Self::Curve([a, b, c, d]) => {
                let mut out = bent(&|t| {
                    let (p, q, r) = (along(*a, *b, t), along(*b, *c, t), along(*c, *d, t));
                    along(along(p, q, t), along(q, r, t), t)
                });
                out.extend([vec![*a, *b], vec![*c, *d]]);
                out
            }
            Self::Oval(o) => vec![o.line()],
            Self::Path(v) => vec![v.clone()],
            Self::Poly(all) => all.iter().map(|v| closed(v)).collect(),
        }
    }
}
/// Whether two areas have anything in common, given their outlines with the holes after them.
pub fn meet(a: &[Vec<XY>], b: &[Vec<XY>]) -> bool {
    let bounds = |all: &[Vec<XY>]| {
        let none = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
        all.iter().flatten().fold(none, |r, p| [r[0].min(p[0]), r[1].min(p[1]), r[2].max(p[0]), r[3].max(p[1])])
    };
    let (p, q) = (bounds(a), bounds(b));
    if p[0] > q[2] || q[0] > p[2] || p[1] > q[3] || q[1] > p[3] {
        return false;
    }
    // Sides that touch count.
    let hit = |(a, b): (XY, XY), (p, q): (XY, XY)| {
        let (u, v) = (sub(b, a), sub(q, p));
        let near = [p, q].iter().any(|x| dist(nearest(a, b, *x), *x) < 1e-6) || [a, b].iter().any(|x| dist(nearest(p, q, *x), *x) < 1e-6);
        near || cross(u, sub(p, a)) * cross(u, sub(q, a)) < 0. && cross(v, sub(a, p)) * cross(v, sub(b, p)) < 0.
    };
    let inside = |all: &[Vec<XY>], p: XY| {
        let crossed = |(a, b): &(XY, XY)| (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0];
        all.iter().flat_map(|v| round(v)).filter(crossed).count() % 2 == 1
    };
    let first = |all: &[Vec<XY>]| all.first().and_then(|v| v.first()).copied();
    a.iter().flat_map(|v| round(v)).any(|s| b.iter().flat_map(|v| round(v)).any(|t| hit(s, t)))
        || first(b).is_some_and(|p| inside(a, p))
        || first(a).is_some_and(|p| inside(b, p))
}
/// The point on a line nearest to `at`, or its middle when that would be an end.
fn cut(a: XY, b: XY, at: XY) -> XY {
    let p = exact(nearest(a, b, at));
    if dist(p, a) < 1e-6 || dist(p, b) < 1e-6 { exact(along(a, b, 0.5)) } else { p }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ell() -> Figure {
        Figure::Poly(vec![vec![[0., 0.], [10., 0.], [10., 4.], [4., 4.], [4., 10.], [0., 10.]]])
    }
    fn first(f: &Figure) -> &[XY] {
        let Figure::Poly(all) = f else { panic!() };
        &all[0]
    }

    #[test]
    fn corners_come_before_sides() {
        let f = ell();
        assert_eq!(f.grips().len(), 12);
        assert_eq!(f.grip_at([10.1, 0.1], 0.5), Some(Grip::Corner(0, 1)));
        assert_eq!(f.grip_at([5.1, 0.], 0.5), Some(Grip::Side(0, 0)));
        // Beside a corner the corner wins, even when the middle of a short side is nearer.
        let small = Figure::Rect([0., 0.], [1., 1.]);
        assert_eq!(small.grip_at([0.4, 0.], 0.5), Some(Grip::Corner(0, 0)));
        assert_eq!(f.grip_at([7., 7.], 0.5), None);
    }
    #[test]
    fn a_side_slides_between_its_neighbours() {
        let f = ell().moved(Grip::Side(0, 1), [12., 9.]);
        assert_eq!(first(&f)[1..3], [[12., 0.], [12., 4.]]);
        // A slanted neighbour is followed.
        let f = Figure::Poly(vec![vec![[0., 0.], [10., 0.], [8., 4.], [2., 4.]]]);
        assert_eq!(first(&f.moved(Grip::Side(0, 2), [5., 2.]))[2..], [[9., 2.], [1., 2.]]);
        // Neighbours that run on in the same line do not send the corner away.
        let f = Figure::Poly(vec![vec![[0., 0.], [5., 0.], [10., 0.], [10., 5.], [0., 5.]]]);
        assert_eq!(first(&f.moved(Grip::Side(0, 0), [2., -1.]))[..2], [[0., -1.], [5., -1.]]);
    }
    #[test]
    fn shapes_change_by_their_points() {
        let r = Figure::Rect([4., 3.], [0., 0.]);
        assert_eq!(r.moved(Grip::Corner(0, 0), [1., 1.]), Figure::Rect([1., 1.], [4., 3.]));
        assert_eq!(r.moved(Grip::Side(0, 1), [6., 9.]), Figure::Rect([0., 0.], [6., 3.]));
        // Past the other side it is still a rectangle.
        assert_eq!(r.moved(Grip::Side(0, 3), [5., 0.]), Figure::Rect([4., 0.], [5., 3.]));
        let c = Figure::Circle([0., 0.], [2., 0.]);
        assert_eq!(c.moved(Grip::Point(0), [1., 1.]), Figure::Circle([1., 1.], [3., 1.]));
        assert_eq!(c.moved(Grip::Point(1), [0., 5.]), Figure::Circle([0., 0.], [0., 5.]));
        let b = Figure::Curve([[0., 0.], [1., 1.], [2., 1.], [3., 0.]]);
        assert_eq!(b.moved(Grip::Point(3), [4., 0.]), Figure::Curve([[0., 0.], [1., 1.], [3., 1.], [4., 0.]]));
        assert_eq!(b.moved(Grip::Point(1), [0., 2.]), Figure::Curve([[0., 0.], [0., 2.], [2., 1.], [3., 0.]]));
    }
    #[test]
    fn corners_are_added_and_removed() {
        let (f, other) = ell().with_corner([6., -1.]).unwrap();
        assert_eq!((first(&f)[1], first(&f).len(), other), ([6., 0.], 7, None));
        // At a corner already there: the middle of the side instead.
        assert_eq!(first(&ell().with_corner([-1., -1.]).unwrap().0)[1], [5., 0.]);
        assert_eq!(f.without(Grip::Corner(0, 1)), Some(Left::Figure(ell())));
        let holed = Figure::Poly(vec![vec![[0., 0.], [9., 0.], [0., 9.]], vec![[1., 1.], [2., 1.], [1., 2.]]]);
        assert_eq!(holed.without(Grip::Corner(1, 0)), Some(Left::Figure(Figure::Poly(vec![vec![[0., 0.], [9., 0.], [0., 9.]]]))));
        assert_eq!(holed.without(Grip::Corner(0, 0)), Some(Left::Nothing));
        assert_eq!(holed.without(Grip::Side(0, 0)), None);
        assert_eq!(Figure::Line([0., 0.], [4., 0.]).with_corner([1., 1.]), Some((Figure::Line([0., 0.], [1., 0.]), Some(Figure::Line([1., 0.], [4., 0.])))));
        let (a, b) = Figure::Arc([1., 0.], [0., 1.], [-1., 0.]).with_corner([0., 7.]).unwrap();
        let s = std::f64::consts::FRAC_1_SQRT_2;
        assert_eq!(a, Figure::Arc([1., 0.], exact([s, s]), [0., 1.]));
        assert_eq!(b, Some(Figure::Arc([0., 1.], exact([-s, s]), [-1., 0.])));
        assert!(Figure::Rect([0., 0.], [1., 1.]).with_corner([0., 0.]).is_none());
    }
    #[test]
    fn ellipses_change_by_their_points() {
        let o = Oval::between([10., 0.], [0., 30.]);
        assert_eq!(o, Oval { center: [5., 15.], long: 15., short: 5., turn: 90., part: None });
        let near = |a: XY, b: XY| dist(a, b) < 1e-6;
        assert!(near(o.at(0.), [5., 30.]) && near(o.at(90.), [0., 15.]));
        let f = Figure::Oval(Oval { center: [0., 0.], long: 10., short: 4., turn: 0., part: Some([0., 90.]) });
        assert_eq!(f.grips().len(), 5);
        let of = |f: Figure| if let Figure::Oval(o) = f { o } else { panic!() };
        let o = of(f.moved(Grip::Point(1), [0., 12.]));
        assert_eq!((o.long, o.turn, o.short), (12., 90., 4.));
        assert_eq!(of(f.moved(Grip::Point(2), [3., -6.])).short, 6.);
        assert_eq!(of(f.moved(Grip::Point(3), [0., 9.])).part, Some([90., 180.]));
        assert_eq!(of(f.moved(Grip::Point(4), [-7., 0.])).part, Some([0., 180.]));
        let line = &f.lines()[0];
        assert!(near(line[0], [10., 0.]) && near(line[72], [0., 4.]));
    }
    #[test]
    fn open_lines_stay_open() {
        let path = Figure::Path(vec![[0., 0.], [4., 0.], [4., 4.]]);
        assert_eq!(path.grips().len(), 5, "no side from the last to the first");
        assert_eq!(path.moved(Grip::Side(0, 0), [1., 1.]), Figure::Path(vec![[0., 1.], [4., 1.], [4., 4.]]));
        assert_eq!(path.moved(Grip::Side(0, 1), [6., 1.]), Figure::Path(vec![[0., 0.], [6., 0.], [6., 4.]]));
        assert_eq!(path.with_corner([2., 0.1]).unwrap().0, Figure::Path(vec![[0., 0.], [2., 0.], [4., 0.], [4., 4.]]));
        assert_eq!(path.without(Grip::Corner(0, 1)), Some(Left::Figure(Figure::Line([0., 0.], [4., 4.]))));
    }
    #[test]
    fn outlines_that_cross_are_told() {
        assert!(!ell().crosses());
        assert!(ell().moved(Grip::Corner(0, 2), [-3., 6.]).crosses());
        let hole = |x: f64| Figure::Poly(vec![vec![[0., 0.], [9., 0.], [9., 9.], [0., 9.]], vec![[x, 1.], [x + 2., 1.], [x + 2., 3.]]]);
        assert!(!hole(1.).crosses() && hole(8.).crosses());
        assert!(Figure::Line([1., 1.], [1., 1.]).flat() && !ell().flat());
        assert!(Figure::Arc([0., 0.], [1., 0.], [2., 0.]).flat());
    }
    #[test]
    fn rounded_rect_has_centre_and_corner_radius_handles() {
        let r = Figure::RoundedRect([0., 0.], [10., 6.], 1.);
        let grips = r.grips();
        assert_eq!(grips.len(), 10); // 4 corners + 4 sides + centre + radius
        assert_eq!(grips[8], (Grip::Point(0), [5., 3.]));
        assert_eq!(grips[9], (Grip::Point(1), [9., 0.5]));
        // Distinct grip_at for sharp (r=0) and max-radius square (r=5), with zero jump on grab.
        for sq in [Figure::RoundedRect([0., 0.], [10., 10.], 0.), Figure::RoundedRect([0., 0.], [10., 10.], 5.)] {
            let rad_pos = sq.grips()[9].1;
            assert_eq!(sq.grip_at(rad_pos, 0.25), Some(Grip::Point(1)));
            assert_eq!(sq.grip_at(rad_pos, 0.5), Some(Grip::Point(1)));
            assert_eq!(sq.grip_at([10., 0.], 0.5), Some(Grip::Corner(0, 1)));
            assert_eq!(sq.grip_at([5., 0.], 0.5), Some(Grip::Side(0, 0)));
            assert_eq!(sq.moved(Grip::Point(1), rad_pos), sq);
        }
        // Dragging centre moves the whole rectangle and keeps corner radius.
        assert_eq!(r.moved(Grip::Point(0), [8., 5.]), Figure::RoundedRect([3., 2.], [13., 8.], 1.));
        // Dragging radius handle clamps to [0, min(w, h)/2].
        assert_eq!(r.moved(Grip::Point(1), [8., 0.5]), Figure::RoundedRect([0., 0.], [10., 6.], 2.));
        assert_eq!(r.moved(Grip::Point(1), [1., 0.5]), Figure::RoundedRect([0., 0.], [10., 6.], 3.));
        assert_eq!(r.moved(Grip::Point(1), [15., 0.5]), Figure::RoundedRect([0., 0.], [10., 6.], 0.));
        // Shrinking the rectangle clamps the existing corner radius.
        assert_eq!(
            Figure::RoundedRect([0., 0.], [10., 6.], 3.).moved(Grip::Side(0, 2), [5., 2.]),
            Figure::RoundedRect([0., 0.], [10., 2.], 1.)
        );
        assert!(r.lines()[0].len() > 5, "rounded outline has arc segments");
        assert_eq!(Figure::RoundedRect([0., 0.], [10., 6.], 0.).lines()[0].len(), 5);
    }
    #[test]
    fn table_handles_resize_columns_and_rows() {
        let t = Figure::Table(Box::new(TableBox {
            origin: [10., 20.],
            angle: 0.,
            widths: vec![5., 5.],
            heights: vec![5., 5.],
        }));
        let grips = t.grips();
        assert_eq!(grips.len(), 4);
        assert_eq!(grips[0], (Grip::Point(0), [15., 20.]));
        assert_eq!(grips[1], (Grip::Point(1), [20., 20.]));
        assert_eq!(grips[2], (Grip::Point(2), [10., 25.]));
        assert_eq!(grips[3], (Grip::Point(3), [10., 30.]));
        assert_eq!(t.grip_at([15., 20.], 0.5), Some(Grip::Point(0)));
        assert_eq!(t.grip_at([10., 25.], 0.5), Some(Grip::Point(2)));
        let Figure::Table(widen) = t.moved(Grip::Point(0), [17., 20.]) else { panic!() };
        assert_eq!(widen.widths, vec![7., 5.]);
        let Figure::Table(taller) = t.moved(Grip::Point(3), [10., 32.]) else { panic!() };
        assert_eq!(taller.heights, vec![5., 7.]);
        assert_eq!(t.lines().len(), 6);
    }
    #[test]
    fn picture_handles_move_and_scale_about_opposite_corner() {
        let pic = Figure::Picture(Box::new(PictureBox {
            center: [10., 10.],
            base_mm: [4., 2.],
            scale: 1.,
            angle: 0.,
        }));
        let grips = pic.grips();
        assert_eq!(grips.len(), 5);
        assert_eq!(grips[0], (Grip::Corner(0, 0), [8., 9.]));
        assert_eq!(grips[2], (Grip::Corner(0, 2), [12., 11.]));
        assert_eq!(grips[4], (Grip::Point(0), [10., 10.]));
        // Moving centre keeps scale and shifts corners.
        let Figure::Picture(moved) = pic.moved(Grip::Point(0), [15., 12.]) else { panic!() };
        assert_eq!((moved.center, moved.scale), ([15., 12.], 1.));
        // Dragging bottom-right corner to double the diagonal doubles scale and pins top-left [8, 9].
        let Figure::Picture(scaled) = pic.moved(Grip::Corner(0, 2), [16., 13.]) else { panic!() };
        assert_eq!(scaled.scale, 2.);
        assert_eq!(scaled.corners()[0], [8., 9.]);
        assert_eq!(scaled.corners()[2], [16., 13.]);
        // Rotated 90 degrees: opposite corner stays pinned under corner drag.
        let rot = Figure::Picture(Box::new(PictureBox {
            center: [10., 10.],
            base_mm: [4., 2.],
            scale: 1.,
            angle: 90.,
        }));
        let opp_before = rot.grips()[0].1;
        let Figure::Picture(rot_scaled) = rot.moved(Grip::Corner(0, 2), [14., 2.]) else { panic!() };
        assert!(rot_scaled.scale > 1.);
        assert!(dist(rot_scaled.corners()[0], opp_before) < 1e-5);
    }
}
