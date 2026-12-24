//! ASCII and binary DXF: pairs of a number and a value. Places are kept as millimetres with y down.
use super::*;
use std::collections::HashMap;
use std::f64::consts::{PI, TAU};

#[path = "drawing_dxf_binary.rs"]
mod binary;
#[path = "drawing_hatch.rs"]
mod hatch;

type Pair<'a> = (i32, &'a str);
/// Blocks may hold blocks, and a small file may ask for a great many.
const DEEPEST: usize = 16;
const MOST: usize = 500_000;

struct Entity<'a> {
    kind: &'a str,
    data: Vec<Pair<'a>>,
    /// The corners of an old polyline.
    corners: Vec<Vec<Pair<'a>>>,
}
struct Block<'a> {
    base: XY,
    entities: Vec<Entity<'a>>,
}
#[derive(Default)]
struct File<'a> {
    unit: Option<i32>,
    /// Hundredths of a millimetre, by layer.
    weights: HashMap<&'a str, i32>,
    /// How wide the letters of a style are.
    styles: HashMap<&'a str, f64>,
    blocks: HashMap<&'a str, Block<'a>>,
    entities: Vec<Entity<'a>>,
}

/// x' = a x + c y + e, y' = b x + d y + f.
#[derive(Clone, Copy)]
struct Map([f64; 6]);
impl Map {
    fn at(&self, [x, y]: XY) -> XY {
        let [a, b, c, d, e, f] = self.0;
        [a * x + c * y + e, b * x + d * y + f]
    }
    /// This after `first`.
    fn after(&self, first: Map) -> Map {
        let o = self.at([first.0[4], first.0[5]]);
        let way = |x: f64, y: f64| {
            let p = self.at([x, y]);
            [p[0] - self.0[4], p[1] - self.0[5]]
        };
        let (x, y) = (way(first.0[0], first.0[1]), way(first.0[2], first.0[3]));
        Map([x[0], x[1], y[0], y[1], o[0], o[1]])
    }
    /// How much it enlarges, when circles stay circles.
    fn even(&self) -> Option<f64> {
        let [a, b, c, d, ..] = self.0;
        let (x, y) = (a.hypot(b), c.hypot(d));
        ((x - y).abs() <= 1e-9 * x.max(y) && (a * c + b * d).abs() <= 1e-9 * x * y).then_some(x)
    }
    fn grown(&self) -> f64 {
        let [a, b, c, d, ..] = self.0;
        (a * d - b * c).abs().sqrt()
    }
}

fn number(d: &[Pair], code: i32) -> Option<f64> {
    d.iter().find(|p| p.0 == code).and_then(|p| p.1.parse().ok()).filter(|v: &f64| v.is_finite())
}
fn word<'a>(d: &[Pair<'a>], code: i32) -> &'a str {
    d.iter().find(|p| p.0 == code).map_or("", |p| p.1)
}
fn whole(d: &[Pair], code: i32) -> i32 {
    number(d, code).unwrap_or(0.) as i32
}
fn place(d: &[Pair], x: i32) -> XY {
    [number(d, x).unwrap_or(0.), number(d, x + 10).unwrap_or(0.)]
}

/// The plane an entity is drawn on, seen from above: the file gives only its normal.
fn plane(d: &[Pair]) -> Map {
    let n = [210, 220].map(|c| number(d, c).unwrap_or(0.));
    let [x, y, z] = [n[0], n[1], number(d, 230).unwrap_or(1.)];
    let long = (x * x + y * y + z * z).sqrt();
    if long == 0. || (x == 0. && y == 0. && z > 0.) {
        return Map([1., 0., 0., 1., 0., 0.]);
    }
    let [x, y, z] = [x / long, y / long, z / long];
    // The way across is square to the normal and to y, or to z when the normal is not near it.
    let a = if x.abs() < 1. / 64. && y.abs() < 1. / 64. { [z, 0., -x] } else { [-y, x, 0.] };
    let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    let a = a.map(|v| v / l);
    let b = [y * a[2] - z * a[1], z * a[0] - x * a[2]];
    let up = number(d, 38).or(number(d, 30)).unwrap_or(0.);
    Map([a[0], a[1], b[0], b[1], x * up, y * up])
}

fn millimetres(unit: i32) -> Option<f64> {
    Some(match unit {
        1 => 25.4,
        2 => 304.8,
        3 => 1_609_344.,
        4 => 1.,
        5 => 10.,
        6 => 1000.,
        7 => 1e6,
        8 => 2.54e-5,
        9 => 0.0254,
        10 => 914.4,
        11 => 1e-7,
        12 => 1e-6,
        13 => 1e-3,
        14 => 100.,
        15 => 1e4,
        16 => 1e5,
        _ => return None,
    })
}

fn parse(text: &str) -> R<File<'_>> {
    let mut pairs: Vec<Pair> = vec![];
    let mut lines = text.lines();
    while let Some(code) = lines.next() {
        let Ok(code) = code.trim().parse() else {
            if code.trim().is_empty() && lines.clone().all(|l| l.trim().is_empty()) {
                break;
            }
            return Err("This is not a DXF file".into());
        };
        let Some(value) = lines.next() else { break };
        // Spaces count in a text only.
        pairs.push((code, if matches!(code, 1 | 3) { value.trim_end_matches('\r') } else { value.trim() }));
    }
    parse_pairs(&pairs)
}

fn parse_pairs<'a>(pairs: &[Pair<'a>]) -> R<File<'a>> {
    let mut file = File::default();
    let (mut section, mut table, mut i) = ("", "", 0);
    let mut block: Option<(&str, Block)> = None;
    while i < pairs.len() {
        let (code, value) = pairs[i];
        i += 1;
        if section == "HEADER" && (code, value) == (9, "$INSUNITS") {
            file.unit = pairs.get(i).and_then(|p| p.1.parse().ok());
        }
        if code != 0 {
            continue;
        }
        let from = i;
        while pairs.get(i).is_some_and(|p| p.0 != 0) && !(value == "SECTION" && i > from) {
            i += 1;
        }
        let data = &pairs[from..i];
        match value {
            "SECTION" => section = word(data, 2),
            "ENDSEC" => section = "",
            "EOF" => break,
            "TABLE" => table = word(data, 2),
            _ if section == "TABLES" => match (value, table) {
                ("LAYER", "LAYER") => {
                    file.weights.insert(word(data, 2), number(data, 370).unwrap_or(-3.) as i32);
                }
                ("STYLE", "STYLE") => {
                    file.styles.insert(word(data, 2), number(data, 41).filter(|w| *w > 0.).unwrap_or(1.));
                }
                _ => {}
            },
            "BLOCK" if section == "BLOCKS" => block = Some((word(data, 2), Block { base: place(data, 10), entities: vec![] })),
            "ENDBLK" if section == "BLOCKS" => file.blocks.extend(block.take()),
            _ if section == "ENTITIES" || block.is_some() => {
                let all = block.as_mut().map_or(&mut file.entities, |b| &mut b.1.entities);
                match (value, all.last_mut()) {
                    ("VERTEX", Some(p)) if p.kind == "POLYLINE" => p.corners.push(data.to_vec()),
                    ("SEQEND", _) => {}
                    _ => all.push(Entity { kind: value, data: data.to_vec(), corners: vec![] }),
                }
            }
            _ => {}
        }
    }
    Ok(file)
}

pub(super) fn read(bytes: &[u8], unit: f64) -> R<Drawing> {
    if bytes.starts_with(b"AutoCAD Binary DXF") {
        let pairs = binary::decode(bytes)?;
        let refs: Vec<Pair> = pairs.iter().map(|(code, value)| (*code, value.as_str())).collect();
        return draw(parse_pairs(&refs)?, unit);
    }
    // Older files are in the code page of their computer.
    let text = match std::str::from_utf8(bytes) {
        Ok(t) => t.trim_start_matches('\u{feff}').to_owned(),
        Err(_) => bytes.iter().map(|b| *b as char).collect(),
    };
    draw(parse(&text)?, unit)
}

fn draw(file: File, unit: f64) -> R<Drawing> {
    let known = file.unit.and_then(millimetres);
    let mut out = Drawing { sized: known.is_some(), dxf: true, ..Drawing::default() };
    let mm = known.unwrap_or(unit);
    let mut making = Making { file: &file, out: &mut out, many: false };
    making.all(&file.entities, Map([mm, 0., 0., -mm, 0., 0.]), "", 0);
    if making.many {
        return Err(format!("The drawing has more than {MOST} items"));
    }
    Ok(out)
}

struct Making<'a, 'b> {
    file: &'b File<'a>,
    out: &'b mut Drawing,
    many: bool,
}

impl Making<'_, '_> {
    fn all(&mut self, entities: &[Entity], map: Map, over: &str, deep: usize) {
        for e in entities {
            if self.out.pieces.len() > MOST {
                self.many = true;
                return;
            }
            self.one(e, map, over, deep);
        }
    }

    fn one(&mut self, e: &Entity, map: Map, over: &str, deep: usize) {
        let d = &e.data[..];
        let own = match word(d, 8) {
            "" => "0",
            l => l,
        };
        // What a block has on layer 0 is on the layer of the block.
        let layer = if own == "0" && !over.is_empty() { over } else { own };
        let weight = match number(d, 370).map_or(-1, |v| v as i32) {
            -1 => self.file.weights.get(layer).copied().unwrap_or(-3),
            w => w,
        };
        let width = (weight >= 0).then_some(weight as f64 / 100.);
        let put = |out: &mut Drawing, shape, width| {
            out.pieces.push(Piece { shape, width, filled: false, layer: layer.to_owned(), line_colour: None, fill_colour: None });
        };
        let flat = map.after(plane(d));
        match e.kind {
            "LINE" => put(self.out, Shape::Bit(Bit::Line(map.at(place(d, 10)), map.at(place(d, 11)))), width),
            "CIRCLE" | "ARC" => {
                let (c, r) = (place(d, 10), number(d, 40).unwrap_or(0.).abs());
                if r == 0. {
                    return;
                }
                let turn = if e.kind == "CIRCLE" { None } else {
                    let [a, b] = [50, 51].map(|c| number(d, c).unwrap_or(0.).to_radians());
                    Some((a, (b - a).rem_euclid(TAU))).filter(|t| t.1 > 1e-9)
                };
                round(c, [r, 0.], [0., r], turn, &flat).into_iter().for_each(|s| put(self.out, s, width));
            }
            "ELLIPSE" => {
                // Its places are the world's; the normal only says which way it goes round.
                let m = place(d, 11);
                let down = if number(d, 230).unwrap_or(1.) < 0. { -1. } else { 1. };
                let k = number(d, 40).unwrap_or(1.) * down;
                let (a, b) = (number(d, 41).unwrap_or(0.), number(d, 42).unwrap_or(TAU));
                let turn = (b - a).rem_euclid(TAU);
                let turn = (turn > 1e-9 && turn < TAU - 1e-9).then_some((a, turn));
                round(place(d, 10), m, [-m[1] * k, m[0] * k], turn, &map).into_iter().for_each(|s| put(self.out, s, width));
            }
            "HATCH" => match hatch::read(d, &flat, MOST.saturating_sub(self.out.pieces.len())) {
                Ok(shapes) => for shape in shapes {
                    if matches!(shape, Shape::Area(..)) {
                        self.out.pieces.push(Piece { shape, width: Some(0.), filled: true, layer: layer.to_owned(), line_colour: None, fill_colour: None });
                    } else {
                        put(self.out, shape, width);
                    }
                },
                Err(reason) => *self.out.left_out.entry(reason.into()).or_default() += 1,
            },
            "LWPOLYLINE" => {
                let mut corners: Vec<(XY, f64, f64)> = vec![];
                let all = number(d, 43).unwrap_or(0.);
                for &(code, v) in d {
                    let v = v.parse().unwrap_or(0.);
                    match (code, corners.last_mut()) {
                        (10, _) => corners.push(([v, 0.], 0., all)),
                        (20, Some(c)) => c.0[1] = v,
                        (42, Some(c)) => c.1 = v,
                        (40, Some(c)) if v > 0. => c.2 = v,
                        _ => {}
                    }
                }
                self.line(&corners, whole(d, 70) & 1 != 0, &flat, &mut |out, s, w| put(out, s, w.or(width)));
            }
            "POLYLINE" => {
                if whole(d, 70) & (16 | 64) != 0 {
                    *self.out.left_out.entry("meshes".into()).or_default() += 1;
                    return;
                }
                let all = number(d, 40).unwrap_or(0.);
                // The frame of a spline is not part of the line.
                let corners = e.corners.iter().filter(|c| whole(c, 70) & 16 == 0);
                let corners: Vec<_> = corners.map(|c| (place(c, 10), number(c, 42).unwrap_or(0.), number(c, 40).filter(|w| *w > 0.).unwrap_or(all))).collect();
                let flat = if whole(d, 70) & 8 != 0 { map } else { flat };
                self.line(&corners, whole(d, 70) & 1 != 0, &flat, &mut |out, s, w| put(out, s, w.or(width)));
            }
            "SPLINE" => match spline(d) {
                Some(bits) => bits.iter().for_each(|b| put(self.out, Shape::Bit(b.map(|p| map.at(p))), width)),
                None => *self.out.left_out.entry("splines without control points".into()).or_default() += 1,
            },
            "POINT" => {
                let r = number(d, 39).unwrap_or(0.).max(0.01) * map.grown();
                self.out.pieces.push(Piece {
                    shape: Shape::Circle(map.at(place(d, 10)), r),
                    width: Some(0.),
                    filled: true,
                    layer: layer.to_owned(),
                    line_colour: None,
                    fill_colour: None,
                });
            }
            "TEXT" | "MTEXT" => {
                let several = e.kind == "MTEXT";
                let map = if several { map } else { flat };
                let raw: String = d.iter().filter(|p| p.0 == 3 && several).chain(d.iter().filter(|p| p.0 == 1)).map(|p| p.1).collect();
                let text = letters(&raw, several);
                if text.trim().is_empty() {
                    return;
                }
                let (h, v) = (whole(d, 72), whole(d, 73));
                let (at, across, along) = if several {
                    let k = whole(d, 71).clamp(1, 9) - 1;
                    (place(d, 10), k % 3 - 1, k / 3 - 1)
                } else {
                    let second = (h, v) != (0, 0) && !matches!(h, 3 | 5) && number(d, 11).is_some();
                    let across = match h { 1 | 4 => 0, 2 => 1, _ => -1 };
                    (place(d, if second { 11 } else { 10 }), across, match v { 2 => 0, 3 => -1, _ if h == 4 => 0, _ => 1 })
                };
                let turn = number(d, 50).unwrap_or(0.).to_radians();
                let way = if several && number(d, 11).is_some() { place(d, 11) } else { [turn.cos(), turn.sin()] };
                let (o, x) = (map.at([0.; 2]), map.at(way));
                let height = number(d, 40).unwrap_or(1.).abs() * map.grown();
                let wide = self.file.styles.get(word(d, 7)).copied().unwrap_or(1.);
                let wide = if several { wide } else { number(d, 41).filter(|w| *w > 0.).unwrap_or(wide) };
                let words = Words {
                    text,
                    at: map.at(at),
                    angle: (o[1] - x[1]).atan2(x[0] - o[0]).to_degrees(),
                    height,
                    // KiCad's letters are this much wider.
                    width: height * 0.9 * wide,
                    across: across as i8,
                    along: along as i8,
                };
                put(self.out, Shape::Text(words), None);
            }
            "DIMENSION" | "ARC_DIMENSION" | "LARGE_RADIAL_DIMENSION" => {
                // The saved picture already includes the style, measured value,
                // rotation and definition points. Only group 12 translates it.
                let block = self.file.blocks.get(word(d, 2));
                let before = self.out.pieces.len();
                if let Some(block) = block.filter(|_| deep < DEEPEST) {
                    let [x, y] = place(d, 12);
                    let transform = flat.after(Map([1., 0., 0., 1., x, y]));
                    for child in &block.entities {
                        if child.kind == "POINT" && word(&child.data, 8).eq_ignore_ascii_case("defpoints") {
                            continue;
                        }
                        self.all(std::slice::from_ref(child), transform, layer, deep + 1);
                        if self.many {
                            return;
                        }
                    }
                }
                if self.out.pieces.len() == before {
                    *self.out.left_out.entry("dimensions without graphics".into()).or_default() += 1;
                }
            }
            "SOLID" | "TRACE" => {
                // Filled arrowheads typically repeat point 12 as point 13.
                // DXF stores the second edge in the same direction as the first.
                let a = flat.at(place(d, 10));
                let b = flat.at(place(d, 11));
                let c = flat.at(place(d, 12));
                let last = if number(d, 13).is_some() { flat.at(place(d, 13)) } else { c };
                let ring = [a, b, last, c, a].windows(2)
                    .filter(|pair| pair[0] != pair[1])
                    .map(|pair| Bit::Line(pair[0], pair[1]))
                    .collect::<Vec<_>>();
                if ring.len() >= 3 {
                    self.out.pieces.push(Piece {
                        shape: Shape::Area(vec![ring], false),
                        width: Some(0.),
                        filled: true,
                        layer: layer.to_owned(),
                        line_colour: None,
                        fill_colour: None,
                    });
                }
            }
            "INSERT" => {
                let Some(block) = self.file.blocks.get(word(d, 2)) else { return };
                if deep == DEEPEST {
                    return;
                }
                let (at, turn) = (place(d, 10), number(d, 50).unwrap_or(0.).to_radians());
                let [sx, sy] = [41, 42].map(|c| number(d, c).unwrap_or(1.));
                let (s, c) = turn.sin_cos();
                let [columns, rows] = [70, 71].map(|c| whole(d, c).clamp(1, 1000));
                for (i, j) in (0..rows).flat_map(|j| (0..columns).map(move |i| (i, j))) {
                    let step = [i as f64 * number(d, 44).unwrap_or(0.), j as f64 * number(d, 45).unwrap_or(0.)];
                    let mut m = Map([c * sx, s * sx, -s * sy, c * sy, at[0] + step[0] * c - step[1] * s, at[1] + step[0] * s + step[1] * c]);
                    let b = m.at(block.base);
                    m.0[4] += m.0[4] - b[0];
                    m.0[5] += m.0[5] - b[1];
                    self.all(&block.entities, flat.after(m), layer, deep + 1);
                    if self.many {
                        return;
                    }
                }
            }
            "ATTDEF" | "ATTRIB" | "VIEWPORT" | "SEQEND" => {}
            other => *self.out.left_out.entry(other.to_lowercase()).or_default() += 1,
        }
    }

    /// Corners, each with the bulge and the width of what follows it.
    fn line(&mut self, corners: &[(XY, f64, f64)], closed: bool, map: &Map, put: &mut dyn FnMut(&mut Drawing, Shape, Option<f64>)) {
        let n = corners.len();
        for i in 0..if closed && n > 1 { n } else { n.saturating_sub(1) } {
            let ((a, bulge, wide), (b, ..)) = (corners[i], corners[(i + 1) % n]);
            let width = (wide > 0.).then(|| wide * map.grown());
            segment(a, b, bulge, map, |bit| put(self.out, Shape::Bit(bit), width));
        }
    }
}

fn segment(a: XY, b: XY, bulge: f64, map: &Map, mut emit: impl FnMut(Bit)) {
    let long = far(a, b);
    // The bulge is the height of the arc over half its chord, to the right of the way.
    if (bulge * long / 2. * map.grown()).abs() < 1e-4 {
        emit(Bit::Line(map.at(a), map.at(b)));
        return;
    }
    let half = mix(a, b, 0.5);
    let top = [half[0] + (b[1] - a[1]) / 2. * bulge, half[1] - (b[0] - a[0]) / 2. * bulge];
    if map.even().is_some() {
        emit(Bit::Arc(map.at(a), map.at(top), map.at(b)));
    } else {
        curves(a, top, b).iter().for_each(|c| emit(c.map(|p| map.at(p))));
    }
}

/// A circle or an ellipse with these half axes, or the part of it from an angle on.
fn round(c: XY, x: XY, y: XY, turn: Option<(f64, f64)>, map: &Map) -> Vec<Shape> {
    let on = |t: f64| map.at([c[0] + x[0] * t.cos() + y[0] * t.sin(), c[1] + x[1] * t.cos() + y[1] * t.sin()]);
    let own = Map([x[0], x[1], y[0], y[1], c[0], c[1]]);
    match (map.after(own).even(), turn) {
        (Some(r), None) => vec![Shape::Circle(map.at(c), r)],
        (Some(_), Some((a, t))) => vec![Shape::Bit(Bit::Arc(on(a), on(a + t / 2.), on(a + t)))],
        (None, turn) => {
            let (a, whole) = turn.unwrap_or((0., TAU));
            let n = (whole / (PI / 4.)).ceil().max(1.) as usize;
            let step = whole / n as f64;
            let h = 4. / 3. * (step / 4.).tan();
            let all = map.after(own);
            let way = |t: f64, h: f64| all.at([t.cos() - t.sin() * h, t.sin() + t.cos() * h]);
            (0..n).map(|i| a + step * i as f64).map(|t| Shape::Bit(Bit::Curve([on(t), way(t, h), way(t + step, -h), on(t + step)]))).collect()
        }
    }
}

/// A spline as curves of the third degree: exact up to that degree without weights, else in short steps.
fn spline(d: &[Pair]) -> Option<Vec<Bit>> {
    let p = whole(d, 71).max(1) as usize;
    let all = |code| d.iter().filter(move |c| c.0 == code).filter_map(|c| c.1.parse::<f64>().ok());
    let knots: Vec<f64> = all(40).collect();
    let weights: Vec<f64> = all(41).collect();
    let points: Vec<XY> = all(10).zip(all(20)).map(|(x, y)| [x, y]).collect();
    if points.len() <= p || p > 16 || knots.len() != points.len() + p + 1 || knots.windows(2).any(|w| w[0] > w[1]) {
        return None;
    }
    let even = weights.len() != points.len() || weights.windows(2).all(|w| w[0] == w[1]);
    let points: Vec<[f64; 3]> = points.iter().enumerate().map(|(i, q)| {
        let w = if even { 1. } else { weights[i] };
        [q[0] * w, q[1] * w, w]
    }).collect();
    // The blossom of the piece over knots k and k + 1.
    let blossom = |k: usize, at: &[f64]| {
        let mut b: Vec<[f64; 3]> = points[k - p..=k].to_vec();
        for (r, t) in at.iter().enumerate() {
            for j in (r + 1..=p).rev() {
                let (low, high) = (knots[k - p + j], knots[k + j - r]);
                let s = if high > low { (t - low) / (high - low) } else { 0. };
                b[j] = std::array::from_fn(|i| b[j - 1][i] * (1. - s) + b[j][i] * s);
            }
        }
        b[p]
    };
    let real = |q: [f64; 3]| [q[0] / q[2], q[1] / q[2]];
    let mut out = vec![];
    for k in p..points.len() {
        let (a, b) = (knots[k], knots[k + 1]);
        if b <= a {
            continue;
        }
        if even && p <= 3 {
            let c: Vec<XY> = (0..=p).map(|i| real(blossom(k, &(0..p).map(|j| if j < p - i { a } else { b }).collect::<Vec<_>>()))).collect();
            out.push(match c[..] {
                [a, b] => Bit::Line(a, b),
                [a, c, b] => Bit::Curve([a, mix(a, c, 2. / 3.), mix(b, c, 2. / 3.), b]),
                _ => Bit::Curve([c[0], c[1], c[2], c[3]]),
            });
            continue;
        }
        const STEPS: usize = 8;
        // The place and the way it goes there.
        let on = |t: f64| {
            let q = blossom(k, &vec![t; p]);
            let ahead = |to: f64| {
                let mut at = vec![t; p];
                at[p - 1] = to;
                blossom(k, &at)
            };
            let (lo, hi) = (ahead(a), ahead(b));
            let v: [f64; 3] = std::array::from_fn(|i| (hi[i] - lo[i]) * p as f64 / (b - a));
            let at = real(q);
            (at, [(v[0] - at[0] * v[2]) / q[2], (v[1] - at[1] * v[2]) / q[2]])
        };
        let h = (b - a) / STEPS as f64;
        for i in 0..STEPS {
            let ((p0, v0), (p1, v1)) = (on(a + h * i as f64), on(a + h * (i + 1) as f64));
            out.push(Bit::Curve([p0, [p0[0] + v0[0] * h / 3., p0[1] + v0[1] * h / 3.], [p1[0] - v1[0] * h / 3., p1[1] - v1[1] * h / 3.], p1]));
        }
    }
    Some(out).filter(|b| !b.is_empty())
}

/// The letters without the codes for how they look.
pub(super) fn letters(raw: &str, several: bool) -> String {
    let mut out = String::new();
    let mut it = raw.chars().peekable();
    // Depth of braces, and where an overbar began.
    let (mut deep, mut bar) = (0, None);
    while let Some(c) = it.next() {
        match c {
            '%' if it.peek() == Some(&'%') => {
                it.next();
                match it.next() {
                    Some('c' | 'C') => out.push('⌀'),
                    Some('d' | 'D') => out.push('°'),
                    Some('p' | 'P') => out.push('±'),
                    Some('%') => out.push('%'),
                    // Lines under and over it, turned on and off.
                    Some('u' | 'U' | 'o' | 'O' | 'k' | 'K') => {}
                    Some(other) => out.extend(['%', '%', other]),
                    None => out.push_str("%%"),
                }
            }
            '\\' if it.peek().is_some_and(|c| *c == 'U') && it.clone().nth(1) == Some('+') => {
                let code: String = it.clone().skip(2).take(4).collect();
                match u32::from_str_radix(&code, 16).ok().and_then(char::from_u32) {
                    Some(c) => {
                        it.nth(5);
                        out.push(c);
                    }
                    None => out.push('\\'),
                }
            }
            _ if !several => out.push(c),
            '{' => deep += 1,
            '}' => {
                if bar == Some(deep) {
                    out.push('}');
                    bar = None;
                }
                deep -= 1;
            }
            '^' => match it.next() {
                Some('I') => out.push('\t'),
                Some('J') => out.push('\n'),
                Some(' ') => out.push('^'),
                _ => {}
            },
            '\\' => match it.next() {
                Some('P' | 'X') => out.push('\n'),
                Some('~') => out.push('\u{a0}'),
                Some('S') => {
                    let part: String = it.by_ref().take_while(|c| *c != ';').collect();
                    match part.split_once('#') {
                        Some((a, b)) => out.push_str(&format!("^{{{a}}}/_{{{b}}}")),
                        None => out.push_str(&part.replace("^ ", "/").replace('^', "/")),
                    }
                }
                Some('O') if bar.is_none() => {
                    out.push_str("~{");
                    bar = Some(deep);
                }
                Some('o') if bar == Some(deep) => {
                    out.push('}');
                    bar = None;
                }
                Some('O' | 'o' | 'L' | 'l' | 'K' | 'k' | 'N') => {}
                Some('p' | 'Q' | 'H' | 'W' | 'F' | 'f' | 'A' | 'C' | 'c' | 'T') => {
                    it.by_ref().find(|c| *c == ';');
                }
                Some(c) => out.push(c),
                None => {}
            },
            c => out.push(c),
        }
    }
    if bar.is_some() {
        out.push('}');
    }
    out
}
