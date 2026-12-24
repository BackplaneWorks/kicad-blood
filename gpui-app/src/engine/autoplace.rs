//! Where the fields of a symbol go, as KiCad's `AUTOPLACER` puts them: on the side with the fewest
//! pins, in rows of the 50 mil grid. Lengths are in KiCad's units for sheets, 100 nm.
use super::update_pcb::said;
use super::*;
use crate::canvas::text_width;
use crate::editors::schematic_review::transform_pin;
use crate::editors::sexpr::{Sexpr, atom, list, num};

const GRID: i64 = 12700;
const MIL: i64 = 254;
/// The width of lines that have none of their own.
const LINE: i64 = 6 * MIL;

type Point = [i64; 2];

fn iu(v: f64) -> i64 {
    (v * 1e4).round() as i64
}
/// A multiple of `step`, away from zero with `up`, as KiCad rounds.
fn rounded(v: i64, step: i64, up: bool) -> i64 {
    if v % step == 0 { v } else { step * (v / step + up as i64) }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Area(Option<[i64; 4]>);

impl Area {
    fn of(points: impl IntoIterator<Item = Point>) -> Self {
        let mut a = Self::default();
        points.into_iter().for_each(|p| a.add([p[0], p[1], p[0], p[1]]));
        a
    }
    fn add(&mut self, b: [i64; 4]) {
        self.0 = Some(self.0.map_or(b, |a| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]));
    }
    fn join(&mut self, other: Self) {
        other.0.into_iter().for_each(|b| self.add(b));
    }
    fn grown(self, by: i64) -> Self {
        Self(self.0.map(|[x, y, r, b]| [x - by, y - by, r + by, b + by]))
    }
    fn mapped(self, f: impl Fn(Point) -> Point) -> Self {
        self.0.map_or(self, |[x, y, r, b]| Self::of([f([x, y]), f([r, b])]))
    }
    fn meets(self, b: [i64; 4]) -> bool {
        self.0.is_some_and(|a| a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3])
    }
}

/// Width and height of a text of this size in KiCad's own font, and the space that KiCad adds below.
fn extent(text: &str, size: [i64; 2], pen: i64) -> (Point, i64) {
    let space = 2 * (pen as f64 * 1.5).round() as i64;
    let line = |t: &str| (text_width(t) * size[0] as f64 - size[0] as f64 * 0.2).round().max(0.) as i64 + space;
    let high = if text.is_empty() { space } else { size[1] + space };
    // A last line that is empty does not count.
    let text = text.strip_suffix('\n').unwrap_or(text);
    let wide = text.split('\n').map(line).max().unwrap_or(space);
    let more = (high as f64 * 0.17).round() as i64;
    let rows = text.split('\n').count() as i64 - 1;
    ([wide, high + rows * (size[1] as f64 * 1.62).round() as i64], more)
}
fn pen(size: i64) -> i64 {
    (size as f64 / 8.).round() as i64
}
/// A field's or text's own size.
fn sized(n: &Sexpr, text: &str) -> Point {
    let font = n.at(&["effects", "font"]);
    let [h, w] = font.and_then(|f| f.xy("size")).unwrap_or([1.27; 2]).map(iu);
    let thick = font.and_then(|f| f.get("thickness")).and_then(|t| t.num(0)).map(iu).filter(|t| *t > 1);
    let bold = font.is_some_and(|f| f.flag("bold"));
    let thick = thick.unwrap_or(if bold { (w as f64 / 5.).round() as i64 } else { pen(w) });
    let (at, more) = extent(text, [w, h], thick.min((w.min(h) as f64 * 0.25).round() as i64));
    [at[0], at[1] + more]
}
fn hidden(p: &Sexpr) -> bool {
    p.flag("hide") || p.get("effects").is_some_and(|e| e.flag("hide"))
}

/// How a symbol stands: its place, angle and mirroring.
struct Stance {
    at: XY,
    angle: f64,
    mirror: [bool; 2],
}
impl Stance {
    fn of(symbol: &Sexpr) -> Option<Self> {
        let mirror = symbol.get("mirror").map(|m| m.arg(0)).unwrap_or_default();
        let at = symbol.xy("at")?;
        Some(Self { at, angle: symbol.get("at").and_then(|a| a.num(2)).unwrap_or(0.), mirror: ["x", "y"].map(|m| mirror == m) })
    }
    /// From the library's drawing, with y down, to the sheet.
    fn put(&self, p: Point) -> Point {
        transform_pin(self.at, self.angle, self.mirror[0], self.mirror[1], [p[0] as f64 / 1e4, -p[1] as f64 / 1e4]).map(iu)
    }
    fn turned(&self, p: Point) -> Point {
        let q = transform_pin([0.; 2], self.angle, self.mirror[0], self.mirror[1], [p[0] as f64, -p[1] as f64]);
        q.map(|v| v.round() as i64)
    }
    fn on_end(&self) -> bool {
        self.angle.rem_euclid(180.) == 90.
    }
}

struct Pin {
    /// Where its wire comes from, as a side of the symbol.
    side: Point,
    area: Area,
}
/// A symbol as it stands on the sheet, without its fields.
struct Body {
    drawing: Area,
    with_pins: Area,
    /// Of all units.
    pins: Vec<Pin>,
}

fn points(n: &Sexpr) -> Vec<Point> {
    n.get("pts").into_iter().flat_map(|p| p.all("xy")).filter_map(|p| Some([iu(p.num(0)?), -iu(p.num(1)?)])).collect()
}
fn drawn(n: &Sexpr) -> Area {
    let at = |k: &str| n.xy(k).map(|[x, y]| [iu(x), -iu(y)]);
    let area = match n.key() {
        "rectangle" => Area::of(at("start").into_iter().chain(at("end"))),
        "circle" => Area::of(at("center")).grown(n.get("radius").and_then(|r| r.num(0)).map_or(0, iu)),
        "polyline" => Area::of(points(n)),
        "bezier" => match points(n)[..] {
            [a, b, c, d] => Area::of((0..=32).map(|i| {
                let t = i as f64 / 32.;
                let u = 1. - t;
                [0, 1].map(|k| (u * u * u * a[k] as f64 + 3. * u * u * t * b[k] as f64 + 3. * u * t * t * c[k] as f64 + t * t * t * d[k] as f64).round() as i64)
            })),
            _ => Area::default(),
        },
        "arc" => {
            let (Some(a), Some(m), Some(b)) = (at("start"), at("mid"), at("end")) else { return Area::default() };
            let mut area = Area::of([a, m, b]);
            let f = |p: Point| p.map(|v| v as f64);
            let ([ax, ay], [mx, my], [bx, by]) = (f(a), f(m), f(b));
            let d = 2. * (ax * (my - by) + mx * (by - ay) + bx * (ay - my));
            if d != 0. {
                let (sa, sm, sb) = (ax * ax + ay * ay, mx * mx + my * my, bx * bx + by * by);
                let c = [(sa * (my - by) + sm * (by - ay) + sb * (ay - my)) / d, (sa * (bx - mx) + sm * (ax - bx) + sb * (mx - ax)) / d];
                let r = (ax - c[0]).hypot(ay - c[1]);
                let side = |p: [f64; 2]| (bx - ax) * (p[1] - ay) - (by - ay) * (p[0] - ax);
                for way in [[1., 0.], [0., 1.], [-1., 0.], [0., -1.]] {
                    // The part of the circle on the same side of the chord as the middle.
                    let p = [c[0] + r * way[0], c[1] + r * way[1]];
                    if side(p) * side([mx, my]) > 0. {
                        area.join(Area::of([p.map(|v| v.round() as i64)]));
                    }
                }
            }
            area
        }
        "text" => {
            // In the drawing of a symbol the angle is in tenths of a degree.
            let up = n.get("at").and_then(|a| a.num(2)).unwrap_or(0.).rem_euclid(1800.) == 900.;
            at("at").map_or(Area::default(), |at| written(n, &n.arg(0), up).mapped(|p| [at[0] + p[0], at[1] + p[1]]))
        }
        _ => return Area::default(),
    };
    let width = n.at(&["stroke", "width"]).and_then(|w| w.num(0)).map_or(0, iu);
    area.grown(width.max(0) / 2)
}

impl Body {
    /// `unit` and `style` choose the drawing. Hidden pins count only on power symbols.
    fn of(library: &Sexpr, symbol: &Sexpr, stance: &Stance) -> Self {
        let number = |k: &str| symbol.get(k).and_then(|u| u.num(0)).map(|u| u as u32);
        let (unit, style) = (number("unit").unwrap_or(1), number("body_style").or(number("convert")).unwrap_or(1));
        let power = said(symbol, "Reference").starts_with('#');
        let shown = |k: &str| library.get(k).is_none_or(|n| !n.flag("hide"));
        let (names, numbers) = (shown("pin_names"), shown("pin_numbers"));
        let inside = library.at(&["pin_names", "offset"]).and_then(|o| o.num(0)).map_or(20 * MIL, iu);
        let (mut drawing, mut with_pins, mut pins) = (Area::default(), Area::default(), vec![]);
        for part in library.all("symbol") {
            let name = part.arg(0);
            let mut last = name.rsplit('_').map(|n| n.parse::<u32>().unwrap_or(0));
            let (its_style, its_unit) = (last.next().unwrap_or(0), last.next().unwrap_or(0));
            if its_style != 0 && its_style != style {
                continue;
            }
            let own = its_unit == 0 || its_unit == unit;
            for n in part.items() {
                if n.key() != "pin" {
                    if own && !n.flag("private") {
                        drawing.join(drawn(n));
                    }
                    continue;
                }
                let Some(at) = n.xy("at").map(|[x, y]| [iu(x), -iu(y)]) else { continue };
                let angle = n.get("at").and_then(|a| a.num(2)).unwrap_or(0.);
                let length = n.get("length").and_then(|l| l.num(0)).map_or(0, iu);
                let seen = !n.flag("hide");
                let along = |p: Point| match angle.rem_euclid(360.) as i64 {
                    90 => [p[1], -p[0]],
                    180 => [-p[0], p[1]],
                    270 => [p[1], p[0]],
                    _ => p,
                };
                let place = |a: Area| a.mapped(|p| { let q = along(p); [at[0] + q[0], at[1] + q[1]] });
                let bare = Area(Some([0, 0, length, 0]));
                if own && seen {
                    drawing.join(place(Area(Some([length, 0, length, 0]))));
                    with_pins.join(place(bare).grown(1));
                }
                if !seen && !power {
                    continue;
                }
                // KiCad counts the ring that marks an open end on every pin.
                let mut area = bare;
                area.add([-15 * MIL, -15 * MIL, 15 * MIL, 15 * MIL]);
                let word = |k: &str| n.get(k).map(|w| (w.arg(0), w)).filter(|w| !w.0.is_empty() && w.0 != "~");
                let label = |(text, w): &(String, &Sexpr)| {
                    let size = w.at(&["effects", "font"]).and_then(|f| f.xy("size")).map_or(GRID, |s| iu(s[0]));
                    extent(text, [size; 2], pen(size)).0
                };
                let clear = 4 * MIL;
                let name = word("name").filter(|_| seen && names);
                if let Some(name) = &name {
                    let [w, h] = label(name);
                    area.add(if inside > 0 { [length + inside, -h / 2, length + inside + w, h / 2] } else { [(length - w) / 2, -h - clear, (length + w) / 2, -clear] });
                }
                if let Some(number) = word("number").filter(|_| seen && numbers) {
                    let [w, h] = label(&number);
                    let top = if name.is_some() && inside == 0 { clear } else { -h - clear };
                    area.add([(length - w) / 2, top, (length + w) / 2, top + h]);
                }
                pins.push(Pin { side: stance.turned(along([-1, 0])), area: place(area).grown(1).mapped(|p| stance.put(p)) });
            }
        }
        with_pins.join(drawing);
        let [drawing, with_pins] = [drawing, with_pins].map(|a| a.mapped(|p| stance.put(p)));
        Self { drawing, with_pins, pins }
    }
}

const RIGHT: Point = [1, 0];
const TOP: Point = [0, -1];
const LEFT: Point = [-1, 0];
const BOTTOM: Point = [0, 1];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Things,
    /// Only wires that run across, between which rows of text fit.
    Wires,
}

/// Something that fields should not lie on.
pub(super) struct Thing {
    area: Area,
    /// A straight wire or line: its ends.
    line: Option<[Point; 2]>,
}

/// What there is on a sheet beside `symbol`, for `arrange`.
pub(super) fn things(sheet: &Sexpr, symbols: &std::collections::BTreeMap<String, &Sexpr>, but: Option<&str>) -> Vec<Thing> {
    let mut out = vec![];
    let mut add = |area: Area, line| out.push(Thing { area, line });
    for n in sheet.items() {
        let at = n.xy("at").map(|p| p.map(iu));
        match n.key() {
            "wire" | "bus" | "polyline" => {
                let ends: Vec<Point> = points(n).into_iter().map(|p| [p[0], -p[1]]).collect();
                let width = n.at(&["stroke", "width"]).and_then(|w| w.num(0)).map(iu).filter(|w| *w > 0);
                let width = width.unwrap_or(if n.key() == "bus" { 2 * LINE } else { LINE });
                for w in ends.windows(2) {
                    add(Area::of([w[0], w[1]]).grown(width / 2), Some([w[0], w[1]]));
                }
            }
            "symbol" if n.get("uuid").map(|u| u.arg(0)).as_deref() != but => {
                let (Some(stance), Some(name)) = (Stance::of(n), n.get("lib_name").or(n.get("lib_id")).map(|l| l.arg(0))) else { continue };
                if let Some(library) = symbols.get(&name) {
                    add(Body::of(library, n, &stance).with_pins, None);
                }
                for f in n.all("property").filter(|f| !hidden(f) && !f.arg(1).is_empty()) {
                    add(lettered(f, &f.arg(1), Some(&stance)), None);
                }
            }
            "sheet" => {
                if let Some((at, size)) = at.zip(n.xy("size").map(|p| p.map(iu))) {
                    add(Area(Some([at[0], at[1], at[0] + size[0], at[1] + size[1]])), None);
                }
                n.all("property").filter(|f| !hidden(f)).for_each(|f| add(lettered(f, &f.arg(1), None), None));
            }
            "label" | "global_label" | "hierarchical_label" | "text" => {
                let mut area = lettered(n, &n.arg(0), None);
                if n.key() != "text" {
                    area.join(Area::of(at));
                }
                add(area, None);
            }
            "junction" => add(Area::of(at).grown(18 * MIL), None),
            "no_connect" => add(Area::of(at).grown(24 * MIL), None),
            "rectangle" | "text_box" => {}
            _ => {}
        }
    }
    out
}

/// The room a text takes about the point that holds it.
fn written(n: &Sexpr, text: &str, up: bool) -> Area {
    let [w, h] = sized(n, text);
    let just = |k: &str| n.at(&["effects", "justify"]).is_some_and(|j| j.flag(k));
    let x = if just("left") { 0 } else if just("right") { -w } else { -w / 2 };
    let y = if just("top") { 0 } else if just("bottom") { -h } else { -h / 2 };
    Area(Some([x, y, x + w, y + h])).mapped(|p| if up { [p[1], -p[0]] } else { p })
}
/// The room a text takes on the sheet.
fn lettered(n: &Sexpr, text: &str, stance: Option<&Stance>) -> Area {
    let Some(at) = n.xy("at").map(|p| p.map(iu)) else { return Area::default() };
    let up = n.get("at").and_then(|a| a.num(2)).unwrap_or(0.).rem_euclid(180.) == 90.;
    let area = written(n, text, up);
    area.mapped(|p| {
        let q = stance.map_or(p, |s| s.turned(p));
        [at[0] + q[0], at[1] + q[1]]
    })
}

/// The fields of `symbol` where KiCad puts them, each on its own when it may be. With `around`
/// they keep clear of those things and inside the border of a page of this size, as when the
/// person asks for it; without, as when a symbol is placed.
pub(super) fn arrange(symbol: &mut Sexpr, library: &Sexpr, around: Option<(&[Thing], XY)>) {
    let Some(stance) = Stance::of(symbol) else { return };
    let body = Body::of(library, symbol, &stance);
    let Some(b) = body.drawing.0 else { return };
    let free = |f: &Sexpr| f.key() == "property" && !hidden(f) && !f.arg(1).is_empty() && !f.flag("do_not_autoplace");
    let sizes: Vec<Point> = symbol.items().iter().filter(|f| free(f)).map(|f| sized(f, &f.arg(1))).collect();
    if sizes.is_empty() {
        return;
    }
    let power = said(symbol, "Reference").starts_with('#');
    let on = |side: Point| body.pins.iter().filter(|p| p.side == side).count();
    let wide = sizes.iter().map(|s| s[0]).max().unwrap_or(0);
    let mut room = [wide, sizes.iter().map(|s| rounded(s[1], GRID, true)).sum()];

    // The sides, the one liked best first.
    let mut sides = [RIGHT, TOP, LEFT, BOTTOM];
    let turn = (stance.angle.rem_euclid(360.) / 90.).round() as i64;
    let [mx, my] = stance.mirror;
    if power {
        // Mirrored by 180 degrees is the other mirroring.
        let turn = match (mx, my, turn) {
            (false, false, t) => t,
            (_, _, 0 | 2) => 0,
            (true, _, t) => t,
            (_, _, t) => 4 - t,
        };
        sides = match turn {
            1 => [LEFT, RIGHT, TOP, BOTTOM],
            2 => [BOTTOM, TOP, LEFT, RIGHT],
            3 => [RIGHT, LEFT, TOP, BOTTOM],
            _ => [TOP, BOTTOM, RIGHT, LEFT],
        };
    } else {
        if mx && turn == 0 || my && turn == 2 {
            sides.swap(0, 2);
        }
        if (b[2] - b[0]) as f64 / (b[3] - b[1]) as f64 > 3. {
            sides.swap(0, 1);
            sides.swap(1, 3);
        }
    }
    let boxed = |side: Point, room: Point| {
        let mut center = [b[0] + (b[2] - b[0]) / 2, b[1] + (b[3] - b[1]) / 2];
        let off = [(b[2] - b[0] + room[0]) / 2 + 25 * MIL, (b[3] - b[1] + room[1]) / 2 + 15 * MIL];
        center = [center[0] + side[0] * off[0], center[1] + side[1] * off[1]];
        let mut at = [center[0] - room[0] / 2, center[1] - room[1] / 2];
        if on(side) > 0 {
            let mut pins = Area::default();
            body.pins.iter().filter(|p| p.side == side).for_each(|p| pins.join(p.area));
            if let Some(p) = pins.0 {
                if side[0] == 0 { at[0] = p[2] + 50 * MIL } else { at[1] = p[1] - room[1] - 30 * MIL }
            }
        }
        at
    };
    let area = |at: Point, room: Point| [at[0], at[1], at[0] + room[0], at[1] + room[1]];
    let hits = |r: [i64; 4]| around.iter().flat_map(|a| a.0).filter(|t| t.area.meets(r)).collect::<Vec<_>>();

    let mut best = (RIGHT, usize::MAX);
    let mut left: Vec<Point> = sides.iter().rev().copied().collect();
    if let Some((_, page)) = around {
        let inner = [100_000, 100_000, iu(page[0]) - 100_000, iu(page[1]) - 100_000];
        let hit = |side: Point| {
            let r = area(boxed(side, room), room);
            let mut hit = (r[0] < inner[0] || r[1] < inner[1] || r[2] > inner[2] || r[3] > inner[3]).then_some(Hit::Things);
            for t in hits(r) {
                let across = side[0] == 0 && t.line.is_some_and(|[a, b]| a[1] == b[1]);
                hit = Some(if across && hit != Some(Hit::Things) { Hit::Wires } else { Hit::Things });
            }
            hit
        };
        let hit: Vec<(Point, Option<Hit>)> = sides.iter().map(|s| (*s, hit(*s))).collect();
        for what in [Hit::Things, Hit::Wires] {
            left.retain(|side| {
                let taken = hit.contains(&(*side, Some(what)));
                if taken && on(*side) <= best.1 {
                    best = (*side, on(*side));
                }
                !taken
            });
        }
    }
    match left.iter().rev().find(|s| on(**s) == 0) {
        Some(side) => best = (*side, 0),
        None => {
            for side in left {
                if on(side) <= best.1 {
                    best = (side, on(side));
                }
            }
        }
    }

    let (side, count) = best;
    let mut at = boxed(side, room);
    let mut even = false;
    if around.is_some() && side[0] == 0 {
        // Rows between wires that lie 100 mil apart.
        let step = 100 * MIL;
        let found = hits(area(at, room));
        let offs: Option<Vec<i64>> = found.iter().map(|t| t.line.filter(|[a, b]| a[1] == b[1]).map(|l| 3 * step / 2 - l[0][1] % step)).collect();
        if offs.is_some_and(|o| !o.is_empty() && o.iter().all(|v| *v == o[0])) {
            even = true;
            room[1] = step * sizes.len() as i64;
            at[1] = rounded(at[1], step, side == BOTTOM);
        }
    }
    // Upright text on a symbol that lies on its side reads level.
    let angle = if stance.on_end() { 90. } else { 0. };
    let flipped = stance.turned(if stance.on_end() { [0, -1] } else { [1, 0] })[0] < 0;
    let just = match (count > 0, side[0]) {
        (true, 0) => -1,
        (true, _) => 0,
        (false, x) => -x,
    };
    let x = match just {
        -1 => at[0],
        1 => at[0] + room[0],
        _ => at[0] + room[0] / 2,
    };
    let mut y = at[1];
    let mut sizes = sizes.iter();
    for f in symbol.items_mut().iter_mut().filter(|f| free(f)) {
        let high = sizes.next().map_or(0, |s| s[1]);
        let (high, space) = if even { (50 * MIL, 50 * MIL) } else { (high, rounded(high, GRID, true) - high) };
        let mut p = [x, y + space / 2 + high / 2];
        y += space + high;
        for i in [0, 1] {
            if side[i] != 0 {
                p[i] = rounded(p[i], GRID, side[i] >= 0);
            }
        }
        f.set(list("at", [num(p[0] as f64 / 1e4), num(p[1] as f64 / 1e4), num(angle)]));
        if f.get("effects").is_none() {
            f.set(list("effects", [list("font", [list("size", [num(1.27), num(1.27)])])]));
        }
        let Some(effects) = f.get_mut("effects") else { continue };
        effects.items_mut().retain(|e| e.key() != "justify");
        match if flipped { -just } else { just } {
            0 => {}
            j => {
                let node = list("justify", [atom(if j < 0 { "left" } else { "right" })]);
                let after = effects.items().iter().position(|e| e.key() == "font").map_or(1, |i| i + 1);
                effects.items_mut().insert(after, node);
            }
        }
    }
    symbol.items_mut().retain(|n| n.key() != "fields_autoplaced");
    let before = symbol.items().iter().position(|n| matches!(n.key(), "uuid" | "property")).unwrap_or(symbol.items().len());
    symbol.items_mut().insert(before, list("fields_autoplaced", [atom("yes")]));
}

#[path = "label_fields.rs"]
pub(super) mod labels;

#[cfg(test)]
#[path = "autoplace_tests.rs"]
mod tests;

impl Doc {
    /// `symbol`, or a label or sheet, has changed. Fields that KiCad put in place are put in place again.
    /// `symbols` keeps the sheet's definitions between calls.
    pub(super) fn resettle(&mut self, symbol: &mut Sexpr, symbols: &mut Option<Sexpr>) -> R<bool> {
        if !symbol.flag("fields_autoplaced") {
            return Ok(false);
        }
        if labels::arranges(symbol) {
            labels::arrange(symbol, &self.ratios());
            return Ok(true);
        }
        if symbol.key() != "symbol" {
            return Ok(false);
        }
        if symbols.is_none() {
            *symbols = Some(sexpr::parse(&decode_snapshot(self.render()?)?).map_err(|e| e.to_string())?);
        }
        let Some(sheet) = symbols else { return Ok(false) };
        let Some(name) = symbol.get("lib_name").or(symbol.get("lib_id")).map(|l| l.arg(0)) else { return Ok(false) };
        let Some(def) = sheet.get("lib_symbols").and_then(|l| l.all("symbol").find(|s| s.arg(0) == name)) else { return Ok(false) };
        arrange(symbol, def, None);
        Ok(true)
    }
    /// The same for an item just written in a transaction.
    pub(super) fn settle(&mut self, tx: u64, t: Raw, symbols: &mut Option<Sexpr>) -> R<()> {
        if self.kind != KB_DOC_SCHEMATIC || !matches!(t.kind, KB_ITEM_SYMBOL | KB_ITEM_LABEL | KB_ITEM_SHEET) {
            return Ok(());
        }
        let (hi, lo) = (t.uuid_hi, t.uuid_lo);
        let raw = read(256, |p, n, r| unsafe { api().kb_item_sexpr(self.h, tx, hi, lo, p, n, r) })?;
        let mut n = sexpr::parse(&decode_snapshot(raw)?).map_err(|e| e.to_string())?;
        if !self.resettle(&mut n, symbols)? {
            return Ok(());
        }
        let text = sections::as_filed(&n);
        status("arrange fields", unsafe { api().kb_tx_put(self.h, tx, hi, lo, text.as_ptr(), text.len()) })
    }
    /// The person asks: beside what else there is, one symbol after the other.
    pub(super) fn autoplace(&mut self, ids: &[u64]) -> R<board_edits::Batch> {
        let text = decode_snapshot(self.render()?)?;
        let mut sheet = sexpr::parse(&text).map_err(|e| e.to_string())?;
        let page = crate::editors::page_settings::parse_page_settings(&text).map_or((297., 210.), |p| p.dimensions_mm());
        let (mut batch, mut ratios) = (board_edits::Batch::default(), None);
        for &id in ids {
            // A field stands for its owner.
            let mut t = self.get(id)?;
            while t.parent != KB_NONE {
                t = *self.items.get(t.parent as usize).ok_or("Invalid parent")?;
            }
            let uuid = uuid_text(t.uuid_hi, t.uuid_lo);
            let own = |n: &Sexpr| (n.key() == "symbol" || labels::arranges(n)) && n.get("uuid").is_some_and(|u| u.arg(0).eq_ignore_ascii_case(&uuid));
            let Some(i) = sheet.items().iter().position(own) else { continue };
            let mut n = sheet.items()[i].clone();
            if n.key() != "symbol" {
                if n.get("property").is_none() {
                    continue;
                }
                labels::arrange(&mut n, ratios.get_or_insert_with(|| self.ratios()));
            } else {
                let symbols = super::back_nets::library(&sheet);
                let name = n.get("lib_name").or(n.get("lib_id")).map(|l| l.arg(0)).unwrap_or_default();
                let Some(def) = symbols.get(&name) else { continue };
                let around = things(&sheet, &symbols, n.get("uuid").map(|u| u.arg(0)).as_deref());
                arrange(&mut n, def, Some((&around, [page.0, page.1])));
            }
            sheet.items_mut()[i] = n.clone();
            batch.put.retain(|p: &Sexpr| !own(p));
            batch.put.push(n);
        }
        if batch.put.is_empty() {
            return Err("Select symbols, labels or sheets with fields to arrange".into());
        }
        Ok(batch)
    }
}
