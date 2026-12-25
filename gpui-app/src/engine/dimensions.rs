//! Dimensions: what one measures, says and draws, by KiCad's rules (pcb_dimension.cpp), and how it
//! changes when one of its points is dragged (pcb_point_editor.cpp).
use crate::{
    canvas::{Shape, XY, text_width},
    editors::sexpr::{Sexpr, atom, list, num, quote},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Aligned,
    Orthogonal,
    Radial,
    Leader,
    Center,
}
impl Kind {
    pub const ALL: [Kind; 5] = [Kind::Aligned, Kind::Orthogonal, Kind::Radial, Kind::Leader, Kind::Center];
    fn word(self) -> &'static str {
        match self {
            Kind::Aligned => "aligned",
            Kind::Orthogonal => "orthogonal",
            Kind::Radial => "radial",
            Kind::Leader => "leader",
            Kind::Center => "center",
        }
    }
    /// With a bar between two extension lines.
    pub fn barred(self) -> bool {
        matches!(self, Kind::Aligned | Kind::Orthogonal)
    }
}

/// Where the text is: beside the bar, in it, or where it was put.
pub const OUTSIDE: u8 = 0;
pub const INLINE: u8 = 1;
pub const MANUAL: u8 = 2;

/// Its text, as far as the lines depend on it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Words {
    pub text: String,
    pub at: XY,
    pub angle: f64,
    pub size: XY,
    pub pen: f64,
    pub mirror: bool,
    /// -1 for left or top, 1 for right or bottom.
    pub justify: [i8; 2],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Dimension {
    pub kind: Kind,
    pub start: XY,
    pub end: XY,
    pub height: f64,
    /// An orthogonal one measures up and down.
    pub upright: bool,
    pub leader: f64,
    pub prefix: String,
    pub suffix: String,
    /// Inch, mil, mm, or 3 for what the board is shown in.
    pub units: u8,
    /// No unit, plain, or in brackets.
    pub unit_style: u8,
    pub precision: u8,
    /// Said instead of the measure.
    pub instead: Option<String>,
    pub short: bool,
    pub width: f64,
    pub arrow: f64,
    pub place: u8,
    pub inward: bool,
    pub over: f64,
    pub gap: f64,
    /// None, a rectangle or a circle around a leader's text.
    pub frame: u8,
    /// The text turns with the bar.
    pub turns: bool,
    pub words: Words,
}

/// What it draws besides its text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Art {
    pub lines: Vec<[XY; 2]>,
    pub ring: Option<(XY, f64)>,
}

const TIP: f64 = 27.5;

fn add(a: XY, b: XY) -> XY {
    [a[0] + b[0], a[1] + b[1]]
}
fn sub(a: XY, b: XY) -> XY {
    [a[0] - b[0], a[1] - b[1]]
}
fn long(v: XY) -> f64 {
    v[0].hypot(v[1])
}
fn half(a: XY, b: XY) -> XY {
    [(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.]
}
fn exact(p: XY) -> XY {
    p.map(|v| (v * 1e6).round() / 1e6 + 0.)
}
/// `v` made this long.
fn sized(v: XY, len: f64) -> XY {
    let l = long(v);
    if l < 1e-9 { [0.; 2] } else { [v[0] * len / l, v[1] * len / l] }
}
/// Turned as KiCad turns: counter-clockwise on the screen.
fn turn([x, y]: XY, degrees: f64) -> XY {
    let (s, c) = degrees.to_radians().sin_cos();
    [y * s + x * c, y * c - x * s]
}
fn heading(v: XY) -> f64 {
    if long(v) == 0. { 0. } else { v[1].atan2(v[0]).to_degrees() }
}
/// The direction that text along `v` has, never upside down.
fn reading(v: XY) -> f64 {
    let a = (-heading(v)).rem_euclid(360.);
    if a > 90. && a <= 270. { a - 180. } else { a }
}
fn cross(a: XY, b: XY) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

/// Where the way from `p` to `q` comes to the frame; the end when it does not. None from inside.
fn meets(ring: &[XY; 4], p: XY, q: XY) -> Option<XY> {
    let sides = || (0..4).map(|i| (ring[i], ring[(i + 1) % 4]));
    let (mut left, mut right) = (false, false);
    for (a, b) in sides() {
        let c = cross(sub(b, a), sub(p, a));
        left |= c > 0.;
        right |= c < 0.;
    }
    let way = sub(q, p);
    if !(left && right) || long(way) == 0. {
        return None;
    }
    let mut first = 1.;
    for (a, b) in sides() {
        let side = sub(b, a);
        let d = cross(way, side);
        if d.abs() > 1e-15 {
            let (t, u) = (cross(sub(a, p), side) / d, cross(sub(a, p), way) / d);
            if (0. ..=1.).contains(&t) && (0. ..=1.).contains(&u) {
                first = f64::min(first, t);
            }
        }
    }
    (first > 0.).then(|| add(p, [way[0] * first, way[1] * first]))
}
fn meets_ring(c: XY, r: f64, p: XY, q: XY) -> Option<XY> {
    let (from, way) = (sub(p, c), sub(q, p));
    let off = from[0] * from[0] + from[1] * from[1] - r * r;
    if off <= 0. || long(way) == 0. {
        return None;
    }
    let a = way[0] * way[0] + way[1] * way[1];
    let b = from[0] * way[0] + from[1] * way[1];
    let root = b * b - a * off;
    let t = if root < 0. { 1. } else { (-b - root.sqrt()) / a };
    let t = if (0. ..=1.).contains(&t) { t } else { 1. };
    Some(add(p, [way[0] * t, way[1] * t]))
}

impl Words {
    fn read(t: &Sexpr) -> Option<Self> {
        let size = t.at(&["effects", "font", "size"])?;
        let size = [size.num(1)?, size.num(0)?];
        let bold = t.at(&["effects", "font"]).is_some_and(|f| f.flag("bold"));
        let pen = t.at(&["effects", "font", "thickness"]).and_then(|w| w.num(0)).filter(|w| *w > 0.);
        let pen = pen.unwrap_or(size[0] / if bold { 5. } else { 8. }).min(size[0].min(size[1]) / 4.);
        let has = |w: &str| t.at(&["effects", "justify"]).is_some_and(|j| j.items()[1..].iter().any(|v| v.text() == w));
        let side = |low, high| if has(low) { -1 } else { i8::from(has(high)) };
        let at = t.get("at")?;
        Some(Words {
            text: t.arg(0),
            at: [at.num(0)?, at.num(1)?],
            angle: at.num(2).unwrap_or(0.),
            size,
            pen,
            mirror: has("mirror"),
            justify: [side("left", "right"), side("top", "bottom")],
        })
    }
    /// Its box before it is turned, by KiCad's measure of its letters.
    fn area(&self) -> [f64; 4] {
        let mut lines: Vec<&str> = self.text.split('\n').collect();
        if lines.len() > 1 && lines.last() == Some(&"") {
            lines.pop();
        }
        let grow = 3. * self.pen;
        // The room after the last letter does not count.
        let w = (lines.iter().map(|l| text_width(l)).fold(0., f64::max) - 0.2) * self.size[0] + grow;
        let tall = self.size[1] + grow;
        let more = tall * 0.17;
        let h = tall + more + (lines.len() - 1) as f64 * self.size[1] * 1.68 * 0.9583;
        let [mut x, mut y] = self.at;
        let across = if self.mirror { -self.justify[0] } else { self.justify[0] };
        x -= w * f64::from(across + 1) / 2.;
        y -= match self.justify[1] {
            -1 => more,
            0 => h / 2.,
            _ => h - more,
        };
        [x, y, x + w, y + h]
    }
    /// The turned box, `dy` higher and lower.
    fn frame(&self, dy: f64) -> ([XY; 4], XY, f64) {
        let [x, y, r, b] = self.area();
        let (x, y, r, b) = (x - self.size[0] / 2., y - dy, r + self.size[0] / 2., b + dy);
        let c = half([x, y], [r, b]);
        ([[x, y], [x, b], [r, b], [r, y]].map(|p| add(c, turn(sub(p, c), self.angle))), c, r - x)
    }
}

impl Art {
    /// What of the line is outside the text.
    fn outside(&mut self, ring: &[XY; 4], p: XY, q: XY) {
        let on = meets(ring, p, q);
        self.lines.extend(on.map(|x| [p, x]));
        if let Some(y) = meets(ring, q, p) {
            if on.is_none_or(|x| long(sub(x, q)) > 1e-9) {
                self.lines.push([y, q]);
            }
        }
    }
    fn arrow(&mut self, at: XY, degrees: f64, len: f64, tail: f64) {
        if tail > 0. {
            self.lines.push([at, add(at, turn([tail, 0.], -degrees))]);
        }
        self.lines.extend([TIP, -TIP].map(|s| [at, add(at, turn([len, 0.], s - degrees))]));
    }
    fn cross(&mut self, c: XY, arm: XY) {
        for a in [arm, turn(arm, -90.)] {
            self.lines.push([sub(c, a), add(c, a)]);
        }
    }
}

impl Dimension {
    /// None for what is not a dimension, or one from before KiCad 6, which has another form.
    pub fn read(n: &Sexpr) -> Option<Self> {
        if n.key() != "dimension" {
            return None;
        }
        let kind = n.get("type")?.arg(0);
        let kind = Kind::ALL.into_iter().find(|k| k.word() == kind)?;
        let mut ends = n.get("pts")?.all("xy").filter_map(|p| Some([p.num(0)?, p.num(1)?]));
        let style = n.get("style")?;
        let of = |n: &Sexpr, key: &str| n.get(key).and_then(|v| v.num(0));
        let format = n.get("format");
        let number = |key: &str, none: u8| format.and_then(|f| of(f, key)).map_or(none, |v| v as u8);
        let word = |key: &str| format.and_then(|f| f.get(key)).map(|v| v.arg(0));
        let start = ends.next()?;
        let end = ends.next()?;
        let words = n.get("gr_text").and_then(Words::read);
        if kind != Kind::Center && words.is_none() {
            return None;
        }
        Some(Dimension {
            kind,
            start,
            end,
            height: of(n, "height").unwrap_or(0.),
            upright: of(n, "orientation") == Some(1.),
            leader: of(n, "leader_length").unwrap_or(0.),
            prefix: word("prefix").unwrap_or_else(|| if kind == Kind::Radial { "R ".into() } else { String::new() }),
            suffix: word("suffix").unwrap_or_default(),
            units: number("units", 0),
            unit_style: number("units_format", u8::from(kind.barred())),
            precision: number("precision", 4),
            instead: word("override_value").or_else(|| (kind == Kind::Leader).then(|| "Leader".into())),
            short: format.is_some_and(|f| f.flag("suppress_zeroes")),
            width: of(style, "thickness").unwrap_or(0.2),
            arrow: of(style, "arrow_length").unwrap_or(1.27),
            place: of(style, "text_position_mode").unwrap_or(0.) as u8,
            inward: style.get("arrow_direction").is_some_and(|d| d.arg(0) == "inward"),
            over: of(style, "extension_height").unwrap_or(0.),
            gap: of(style, "extension_offset").unwrap_or(0.),
            frame: of(style, "text_frame").unwrap_or(0.) as u8,
            turns: style.flag("keep_text_aligned"),
            words: words.unwrap_or(Words { text: String::new(), at: start, angle: 0., size: [1.; 2], pen: 0.15, mirror: false, justify: [0; 2] }),
        })
    }

    /// Put this into the dimension's node, in KiCad's order. Its layer, identity, lock and what
    /// else its text has stay as they are.
    pub fn write(&self, n: &mut Sexpr) {
        let n1 = |key: &str, v: f64| list(key, [num(v)]);
        let int = |key: &str, v: u8| list(key, [num(v.into())]);
        let yes = |key: &str| list(key, [atom("yes")]);
        let mut parts = vec![list("pts", [self.start, self.end].map(|p| list("xy", p.map(num))))];
        if self.kind.barred() {
            parts.push(n1("height", self.height));
        }
        match self.kind {
            Kind::Radial => parts.push(n1("leader_length", self.leader)),
            Kind::Orthogonal => parts.push(int("orientation", self.upright.into())),
            _ => {}
        }
        if self.kind != Kind::Center {
            let mut format = vec![
                list("prefix", [quote(&self.prefix)]),
                list("suffix", [quote(&self.suffix)]),
                int("units", self.units),
                int("units_format", self.unit_style),
                int("precision", self.precision),
            ];
            format.extend(self.instead.as_ref().map(|t| list("override_value", [quote(t)])));
            format.extend(self.short.then(|| yes("suppress_zeroes")));
            parts.push(list("format", format));
        }
        let mut style = vec![n1("thickness", self.width), n1("arrow_length", self.arrow), int("text_position_mode", self.place)];
        if self.kind.barred() {
            style.push(list("arrow_direction", [atom(if self.inward { "inward" } else { "outward" })]));
            style.push(n1("extension_height", self.over));
        }
        if self.kind == Kind::Leader {
            style.push(int("text_frame", self.frame));
        }
        style.push(n1("extension_offset", self.gap));
        style.extend(self.turns.then(|| yes("keep_text_aligned")));
        parts.push(list("style", style));
        for p in parts {
            // Before the text, which KiCad reads last.
            if n.get(p.key()).is_some() {
                n.set(p);
            } else {
                let at = n.items().iter().position(|c| c.key() == "gr_text").unwrap_or(n.items().len());
                n.items_mut().insert(at, p);
            }
        }
        let Some(t) = n.get_mut("gr_text") else { return };
        if let Some(font) = t.get_mut("effects").and_then(|e| e.get_mut("font")) {
            let size = [self.words.size[1], self.words.size[0]];
            if font.xy("size") != Some(size) {
                font.set(list("size", size.map(num)));
            }
        }
        if t.arg(0) != self.words.text {
            t.items_mut()[1] = quote(&self.words.text);
            t.items_mut().retain(|c| c.key() != "render_cache");
        }
        let [x, y] = self.words.at;
        let at = list("at", [num(x), num(y), num(self.words.angle)]);
        if t.xy("at") != Some([x, y]) || t.get("at").and_then(|a| a.num(2)).unwrap_or(0.) != self.words.angle {
            t.set(at);
            t.items_mut().retain(|c| c.key() != "render_cache");
        }
    }

    pub fn measure(&self) -> f64 {
        let [x, y] = sub(self.end, self.start);
        let v = match self.kind {
            Kind::Orthogonal if self.upright => y.abs(),
            Kind::Orthogonal => x.abs(),
            _ => x.hypot(y),
        };
        (v * 1e6).round() / 1e6
    }
    /// The text it should have. `Some` text stays what the person gave.
    pub fn saying(&self) -> String {
        let (per, unit, less) = match self.units {
            0 => (25.4, "in", 4),
            1 => (0.0254, "mils", 7),
            _ => (1., "mm", 5),
        };
        let value = self.instead.clone().unwrap_or_else(|| {
            let digits = if self.precision >= 6 { self.precision.saturating_sub(less) } else { self.precision };
            let v = format!("{:.*}", digits.into(), self.measure() / per);
            if self.short && digits > 0 { v.trim_end_matches('0').trim_end_matches('.').into() } else { v }
        });
        let unit = match self.unit_style {
            1 => format!(" {unit}"),
            2 => format!(" ({unit})"),
            _ => String::new(),
        };
        format!("{}{value}{unit}{}", self.prefix, self.suffix)
    }

    /// The bar's ends.
    pub fn bar(&self) -> (XY, XY) {
        if self.kind == Kind::Aligned {
            let [x, y] = sub(self.end, self.start);
            let by = sized([-y, x], self.height);
            return (add(self.start, by), add(self.end, by));
        }
        let [x, y] = self.start;
        if self.upright { ([x + self.height, y], [x + self.height, self.end[1]]) } else { ([x, y + self.height], [self.end[0], y + self.height]) }
    }
    /// Where a radius bends towards its text.
    pub fn knee(&self) -> XY {
        add(self.end, sized(sub(self.end, self.start), self.leader))
    }

    /// The text says what it measures and goes where its settings put it.
    pub fn settle(&mut self) {
        (self.start, self.end) = (exact(self.start), exact(self.end));
        if self.kind == Kind::Center {
            self.words.at = self.start;
            return;
        }
        self.words.text = self.saying();
        match self.kind {
            Kind::Radial if self.turns => self.words.angle = reading(sub(self.words.at, self.knee())).round() % 360.,
            Kind::Aligned | Kind::Orthogonal => {
                let (a, b) = self.bar();
                let to = sub(half(a, b), a);
                let away = self.words.pen + self.words.size[1];
                match self.place {
                    OUTSIDE if self.kind == Kind::Orthogonal => {
                        self.words.at = add(half(a, b), if self.upright { [-away, 0.] } else { [0., -away] });
                    }
                    // Above the bar, and left of an upright one.
                    OUTSIDE => {
                        let up = if to[0].abs() < 1e-9 { [-1., 0.] } else if to[0] < 0. { [-to[1], to[0]] } else { [to[1], -to[0]] };
                        self.words.at = add(half(a, b), sized(up, away));
                    }
                    INLINE => self.words.at = half(a, b),
                    _ => {}
                }
                if self.turns {
                    self.words.angle = match self.kind {
                        Kind::Aligned => reading(to),
                        _ if to[0].abs() > to[1].abs() => 0.,
                        _ => 90.,
                    };
                }
            }
            _ => {}
        }
        self.words.at = exact(self.words.at);
    }

    pub fn art(&self) -> Art {
        let mut out = Art::default();
        let (a, b, w) = (self.start, self.end, &self.words);
        let run = sub(b, a);
        match self.kind {
            Kind::Center => out.cross(a, run),
            Kind::Aligned | Kind::Orthogonal => {
                let (c, d) = self.bar();
                let aligned = self.kind == Kind::Aligned;
                if aligned {
                    // Without a height KiCad still draws the little ends, on the other side.
                    let side = if self.height > 0. { [-run[1], run[0]] } else { [run[1], -run[0]] };
                    for p in [a, b] {
                        let q = add(p, sized(side, self.gap));
                        out.lines.push([q, add(q, sized(side, self.height.abs() - self.gap + self.over))]);
                    }
                } else {
                    let away = sub(c, a);
                    let q = add(a, sized(away, self.gap));
                    out.lines.push([q, add(q, sized(away, long(away) - self.gap + self.over))]);
                    let back = sub(b, d);
                    let q = sub(d, sized(back, self.over));
                    out.lines.push([q, add(q, sized(back, long(back) - self.gap + self.over))]);
                }
                out.outside(&w.frame(if aligned { -w.pen } else { w.pen }).0, c, d);
                let way = heading(if aligned { run } else { sub(d, c) });
                if self.inward {
                    out.arrow(c, way + 180., self.arrow, self.arrow * 2.);
                    out.arrow(d, way, self.arrow, self.arrow * 2.);
                } else {
                    out.arrow(c, way, self.arrow, 0.);
                    out.arrow(d, way + 180., self.arrow, 0.);
                }
            }
            Kind::Radial => {
                out.cross(a, [0., self.arrow]);
                let ring = w.frame(w.pen).0;
                let knee = self.knee();
                out.outside(&ring, b, knee);
                out.outside(&ring, knee, w.at);
                out.arrow(b, heading(run), self.arrow, 0.);
            }
            Kind::Leader => {
                let (ring, c, wide) = w.frame(w.pen * 2.);
                let r = wide / 2. - w.pen / 2.;
                let from = add(a, sized(run, self.gap));
                let stop = |p, q| if self.frame == 2 { meets_ring(c, r, p, q) } else { meets(&ring, p, q) };
                let first = stop(a, b).unwrap_or(b);
                out.lines.push([from, first]);
                out.arrow(from, heading(run), self.arrow, 0.);
                if !w.text.is_empty() {
                    match self.frame {
                        1 => out.lines.extend((0..4).map(|i| [ring[i], ring[(i + 1) % 4]])),
                        2 => out.ring = Some((c, r)),
                        _ => {}
                    }
                }
                if long(sub(first, b)) < 1e-9 {
                    out.lines.extend(stop(b, w.at).map(|p| [b, p]));
                }
            }
        }
        out
    }

    pub fn shapes(&self) -> Vec<Shape> {
        let art = self.art();
        let mut out: Vec<Shape> = art.lines.iter().map(|[a, b]| Shape::Line(*a, *b, self.width)).collect();
        out.extend(art.ring.map(|(c, r)| Shape::Circle(c, r, self.width)));
        out
    }
    /// Whether `at` is on a line or the text, or within `reach` of it.
    pub fn touches(&self, at: XY, reach: f64) -> bool {
        let art = self.art();
        let near = |[a, b]: &[XY; 2]| {
            let (way, to) = (sub(*b, *a), sub(at, *a));
            let t = (way[0] * to[0] + way[1] * to[1]) / (way[0] * way[0] + way[1] * way[1]).max(1e-18);
            let t = t.clamp(0., 1.);
            long(sub(to, [way[0] * t, way[1] * t])) <= reach + self.width / 2.
        };
        let ring = art.ring.is_some_and(|(c, r)| (long(sub(at, c)) - r).abs() <= reach + self.width / 2.);
        let [x, y, r, b] = self.words.area();
        let c = half([x, y], [r, b]);
        let p = turn(sub(at, c), -self.words.angle);
        let text = self.kind != Kind::Center && !self.words.text.is_empty() && p[0].abs() <= (r - x) / 2. + reach && p[1].abs() <= (b - y) / 2. + reach;
        ring || text || art.lines.iter().any(near)
    }

    /// The points to take hold of: both ends, then the bar's ends or the knee, then the text.
    pub fn grips(&self) -> Vec<XY> {
        let (a, b, t) = (self.start, self.end, self.words.at);
        match self.kind {
            Kind::Center => vec![a, b],
            Kind::Leader => vec![a, b, t],
            Kind::Radial => vec![a, b, t, self.knee()],
            _ => {
                let (c, d) = self.bar();
                vec![a, b, t, c, d]
            }
        }
    }
    /// The bar goes through `to`. An orthogonal one measures the other way when that is outside
    /// the box around its points, on the other side.
    pub fn reach(&mut self, to: XY) {
        let (a, b) = (self.start, self.end);
        if self.kind == Kind::Aligned {
            let [x, y] = sized(sub(b, a), 1.);
            let from = sub(to, a);
            self.height = from[1] * x - from[0] * y;
        } else {
            let (low, high) = ([a[0].min(b[0]), a[1].min(b[1])], [a[0].max(b[0]), a[1].max(b[1])]);
            let within = |i: usize| to[i] > low[i] && to[i] < high[i];
            let inside = (0..2).all(|i| to[i] >= low[i] && to[i] <= high[i]);
            if !inside {
                let near = if long(sub(to, a)) < long(sub(to, b)) { sub(to, a) } else { sub(to, b) };
                self.upright = if low[0] == high[0] {
                    true
                } else if low[1] == high[1] || within(0) {
                    false
                } else {
                    within(1) || near[1].abs() < near[0].abs()
                };
            }
            self.height = if self.upright { to[0] - a[0] } else { to[1] - a[1] };
        }
        self.height = (self.height * 1e6).round() / 1e6;
    }
    /// With this point at `to`.
    pub fn moved(&self, point: usize, to: XY) -> Self {
        let mut new = self.clone();
        let (bar, knee) = (self.bar(), self.knee());
        match (self.kind, point) {
            (_, 0) => new.start = to,
            // KiCad keeps the arms of a centre mark at 45 degrees.
            (Kind::Center, _) => {
                let way = sub(to, self.start);
                let step = (heading(way) / 45.).round() * 45.;
                let (s, c) = step.to_radians().sin_cos();
                let len = way[0] * c + way[1] * s;
                new.end = add(self.start, [c * len, s * len]);
            }
            (_, 1) => {
                new.end = to;
                let by = match self.kind {
                    Kind::Leader => sub(to, self.end),
                    Kind::Radial => sub(new.knee(), knee),
                    _ => [0.; 2],
                };
                new.words.at = add(self.words.at, by);
            }
            (kind, 2) => {
                new.words.at = to;
                if kind.barred() {
                    new.place = MANUAL;
                }
            }
            (Kind::Radial, _) => {
                new.leader = (long(sub(to, self.end)) * 1e6).round() / 1e6;
                new.words.at = add(self.words.at, sub(new.knee(), knee));
            }
            _ => new.reach(to),
        }
        // Text that was put somewhere keeps its place along the bar and its distance from it.
        let now = new.bar();
        if new.kind.barred() && new.place == MANUAL && point != 2 && now != bar {
            let (was, is) = (sub(bar.1, bar.0), sub(now.1, now.0));
            let turned = |v| turn(v, heading(was) - heading(is));
            let t = self.words.at;
            let part = |v: XY| (v[0] * was[0] + v[1] * was[1]) / (was[0] * was[0] + was[1] * was[1]).max(1e-18);
            let along = part(sub(t, bar.0));
            new.words.at = if (0. ..=1.).contains(&along) {
                let foot = add(bar.0, [was[0] * along, was[1] * along]);
                add(add(now.0, [is[0] * along, is[1] * along]), turned(sub(t, foot)))
            } else if along < 0. {
                add(now.0, turned(sub(t, bar.0)))
            } else {
                add(now.1, turned(sub(t, bar.1)))
            };
        }
        new.settle();
        new
    }
}

/// The path of a field that is a setting of a dimension, by the name in `properties`.
pub const DIMENSION: &str = "dimension:";

/// Move a dimension's node by `f`, and turn it by `degrees` against the clock.
pub fn carry(n: &mut Sexpr, f: &dyn Fn(XY) -> XY, degrees: f64) {
    let Some(mut d) = Dimension::read(n) else { return };
    (d.start, d.end, d.words.at) = (f(d.start), f(d.end), f(d.words.at));
    if d.kind == Kind::Orthogonal {
        // It lies flat or upright, whichever is nearer.
        let by = degrees.rem_euclid(360.);
        let (quarter, half, back) = (by > 45. && by <= 135., by > 135. && by < 225., (225. ..315.).contains(&by));
        if half || quarter && d.upright || back && !d.upright {
            d.height = -d.height;
        }
        d.upright ^= quarter || back;
    }
    if degrees != 0. {
        d.words.angle = (d.words.angle + degrees).rem_euclid(360.);
    }
    d.settle();
    d.write(n);
}
/// Mirror it about `c`: from top to bottom, or else from left to right. KiCad's Mirror leaves dimensions
/// where they are. Here they stay with what they measure, and their text can still be read.
pub fn mirror(n: &mut Sexpr, c: XY, vertical: bool) {
    let Some(mut d) = Dimension::read(n) else { return };
    let axis = usize::from(vertical);
    let flip = |mut p: XY| {
        p[axis] = 2. * c[axis] - p[axis];
        p
    };
    (d.start, d.end, d.words.at) = (flip(d.start), flip(d.end), flip(d.words.at));
    if d.kind == Kind::Aligned || d.kind == Kind::Orthogonal && d.upright != vertical {
        d.height = -d.height;
    }
    d.words.angle = (-d.words.angle).rem_euclid(360.);
    d.settle();
    d.write(n);
}

/// What a new dimension starts with: the board's settings, or KiCad's own.
#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    pub units: u8,
    pub unit_style: u8,
    pub precision: u8,
    pub short: bool,
    pub place: u8,
    pub turns: bool,
    pub arrow: f64,
    pub gap: f64,
    /// Line width, text height and width and pen: silk, copper, edges, courtyard, fab, others.
    classes: [[f64; 4]; 6],
}
impl Default for Style {
    fn default() -> Self {
        Self::read(&serde_json::Value::Null)
    }
}
impl Style {
    /// From the project beside a board.
    pub fn of(board: &std::path::Path) -> Self {
        let project = std::fs::read(board.with_extension("kicad_pro")).ok();
        let project: serde_json::Value = project.and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Self::read(&project["board"]["design_settings"]["defaults"])
    }
    pub(crate) fn read(v: &serde_json::Value) -> Self {
        let d = &v["dimensions"];
        let int = |v: &serde_json::Value, none: u64, most: u64| v.as_u64().filter(|n| *n <= most).unwrap_or(none) as u8;
        let mm = |v: &serde_json::Value, none: f64| v.as_f64().filter(|n| *n >= 0.).map_or(none, |n| n / 1e6);
        let size = |key: String, none: f64| v[key].as_f64().filter(|n| *n > 0.).unwrap_or(none);
        let class = |line: &str, text: &str, none: [f64; 3]| {
            let [w, s, pen] = none;
            [size(format!("{line}_line_width"), w), size(format!("{text}_text_size_v"), s), size(format!("{text}_text_size_h"), s), size(format!("{text}_text_thickness"), pen)]
        };
        Style {
            units: int(&v["dimension_units"], 3, 3),
            precision: int(&v["dimension_precision"], 4, 9),
            unit_style: int(&d["units_format"], 0, 2),
            short: d["suppress_zeroes"].as_bool().unwrap_or(true),
            place: int(&d["text_position"], 0, 2),
            turns: d["keep_text_aligned"].as_bool().unwrap_or(true),
            arrow: mm(&d["arrow_length"], 1.27),
            gap: mm(&d["extension_offset"], 0.5),
            classes: [
                class("silk", "silk", [0.1, 1., 0.1]),
                class("copper", "copper", [0.2, 1.5, 0.3]),
                class("board_outline", "other", [0.05, 1., 0.15]),
                class("courtyard", "other", [0.05, 1., 0.15]),
                class("fab", "fab", [0.1, 1., 0.15]),
                class("other", "other", [0.1, 1., 0.15]),
            ],
        }
    }
    /// What the board gives new things on a layer: line width, text height and width and pen.
    pub fn sizes(&self, layer: &str) -> [f64; 4] {
        let class = match layer.rsplit_once('.').map_or(layer, |l| l.1) {
            "SilkS" | "Silkscreen" => 0,
            "Cu" => 1,
            "Cuts" => 2,
            "CrtYd" | "Courtyard" => 3,
            "Fab" => 4,
            _ => 5,
        };
        self.classes[class]
    }
    /// A dimension of no length yet.
    pub fn start(&self, kind: Kind, layer: &str, at: XY) -> Dimension {
        let [width, high, wide, pen] = self.sizes(layer);
        let measured = !matches!(kind, Kind::Leader | Kind::Center);
        let or = |own: u8, none: u8| if measured { own } else { none };
        Dimension {
            kind,
            start: at,
            end: at,
            height: 0.,
            upright: false,
            leader: self.arrow * 3.,
            prefix: if kind == Kind::Radial { "R ".into() } else { String::new() },
            suffix: String::new(),
            units: or(self.units, 0),
            unit_style: or(self.unit_style, 0),
            precision: or(self.precision, 4),
            instead: (kind == Kind::Leader).then(|| "Leader".into()),
            short: measured && self.short,
            width,
            arrow: self.arrow,
            place: or(self.place, OUTSIDE),
            inward: false,
            // KiCad works this out from its usual arrow, whatever the arrow is.
            over: (1.27 * TIP.to_radians().sin() * 1e6).trunc() / 1e6,
            gap: self.gap,
            frame: 0,
            turns: if measured { self.turns } else { kind == Kind::Center },
            words: Words { text: String::new(), at, angle: 0., size: [wide, high], pen, mirror: layer.starts_with("B."), justify: [0; 2] },
        }
    }
}

impl Dimension {
    /// While it is drawn: from the first point to the second, and with a bar through the third.
    pub fn drawn(mut self, to: XY, bar: Option<XY>) -> Self {
        if self.kind == Kind::Center {
            return self.moved(1, to);
        }
        self.end = to;
        let [x, y] = sub(to, self.start);
        self.upright = x.abs() < y.abs();
        if let Some(bar) = bar {
            self.reach(bar);
        }
        let aside = [if x < 0. { -10. } else { 10. } * self.arrow, 0.];
        match self.kind {
            Kind::Radial => self.words.at = add(self.knee(), aside),
            Kind::Leader => self.words.at = add(to, aside),
            _ => {}
        }
        self.settle();
        self
    }
    pub fn flat(&self) -> bool {
        long(sub(self.end, self.start)) < 1e-6
    }
    /// A new node for a board. `id` is its `uuid`, which its text shares.
    pub fn node(&self, layer: &str, id: Sexpr) -> Sexpr {
        let on = || list("layer", [quote(layer)]);
        let mut n = list("dimension", [list("type", [atom(self.kind.word())]), on(), id.clone()]);
        if self.kind != Kind::Center {
            let [wide, high] = self.words.size;
            let mut effects = list("effects", [list("font", [list("size", [num(high), num(wide)]), list("thickness", [num(self.words.pen)])])]);
            if self.words.mirror {
                effects.items_mut().push(list("justify", [atom("mirror")]));
            }
            let [x, y] = self.words.at;
            n.items_mut().push(list("gr_text", [quote(&self.words.text), list("at", [num(x), num(y), num(self.words.angle)]), on(), id, effects]));
        }
        self.write(&mut n);
        n
    }

    /// Its settings by the names a person sees, in the order they are shown.
    pub fn properties(&self) -> Vec<(&'static str, String)> {
        let yes = |v: bool| if v { "yes" } else { "no" }.to_owned();
        let mm = |v: f64| num(v).text();
        let pick = |all: &[&str], i: u8| all.get(usize::from(i)).copied().unwrap_or(all[0]).to_owned();
        let mut out = vec![];
        if self.kind == Kind::Leader {
            out.push(("Text", self.instead.clone().unwrap_or_default()));
            out.push(("Frame", pick(&FRAMES, self.frame)));
        } else if self.kind != Kind::Center {
            out.push(("Text instead", self.instead.clone().unwrap_or_default()));
            out.push(("Units", pick(&UNITS, self.units)));
            out.push(("Unit shown", pick(&UNIT_STYLES, self.unit_style)));
            out.push(("Precision", PRECISIONS.get(usize::from(self.precision)).copied().unwrap_or(PRECISIONS[4]).into()));
            out.push(("Drop end zeros", yes(self.short)));
        }
        if self.kind != Kind::Center {
            out.push(("Prefix", self.prefix.clone()));
            out.push(("Suffix", self.suffix.clone()));
            out.push(("Text height", mm(self.words.size[1])));
        }
        if self.kind.barred() {
            out.push(("Text place", pick(&PLACES, self.place)));
        }
        if self.kind.barred() || self.kind == Kind::Radial {
            out.push(("Text along line", yes(self.turns)));
        }
        out.push(("Line width", mm(self.width)));
        if self.kind != Kind::Center {
            out.push(("Arrow length", mm(self.arrow)));
        }
        if self.kind.barred() {
            out.push(("Arrows", if self.inward { "inward" } else { "outward" }.into()));
            out.push(("Extension offset", mm(self.gap)));
            out.push(("Extension overshoot", mm(self.over)));
        }
        if self.kind == Kind::Radial {
            out.push(("Leader length", mm(self.leader)));
        }
        out
    }
    /// What a setting can be, when it is one of a few.
    pub fn choices(key: &str) -> &'static [&'static str] {
        match key {
            "Frame" => &FRAMES,
            "Units" => &UNITS,
            "Unit shown" => &UNIT_STYLES,
            "Precision" => &PRECISIONS,
            "Text place" => &PLACES,
            "Arrows" => &["outward", "inward"],
            "Drop end zeros" | "Text along line" => &["yes", "no"],
            _ => &[],
        }
    }
    /// Change a setting. `false` when it has none of that name.
    pub fn set(&mut self, key: &str, value: &str) -> Result<bool, String> {
        if !self.properties().iter().any(|p| p.0 == key) {
            return Ok(false);
        }
        let value = if matches!(key, "Text" | "Text instead" | "Prefix" | "Suffix") { value } else { value.trim() };
        let all = Self::choices(key);
        let pick = || all.iter().position(|c| c.eq_ignore_ascii_case(value)).ok_or_else(|| format!("{key} is one of: {}", all.join(", ")));
        let mm = |least: f64| {
            let v = crate::engine::length(value)?;
            if v < least { Err(format!("{key} must be more than zero")) } else { Ok(v) }
        };
        match key {
            "Text" => self.instead = Some(value.into()),
            "Text instead" => self.instead = (!value.is_empty()).then(|| value.into()),
            "Prefix" => self.prefix = value.into(),
            "Suffix" => self.suffix = value.into(),
            "Frame" => self.frame = pick()? as u8,
            "Units" => self.units = pick()? as u8,
            "Unit shown" => self.unit_style = pick()? as u8,
            "Precision" => self.precision = pick()? as u8,
            "Text place" => self.place = pick()? as u8,
            "Arrows" => self.inward = pick()? == 1,
            "Drop end zeros" => self.short = pick()? == 0,
            "Text along line" => self.turns = pick()? == 0,
            "Text height" => self.words.size = [mm(0.001)?; 2],
            "Line width" => self.width = mm(1e-6)?,
            "Arrow length" => self.arrow = mm(1e-6)?,
            "Extension offset" => self.gap = mm(0.)?,
            "Extension overshoot" => self.over = mm(0.)?,
            "Leader length" => self.leader = mm(0.)?,
            _ => return Ok(false),
        }
        self.settle();
        Ok(true)
    }
}
const FRAMES: [&str; 3] = ["none", "rectangle", "circle"];
pub(crate) const UNITS: [&str; 4] = ["inches", "mils", "millimetres", "automatic"];
pub(crate) const UNIT_STYLES: [&str; 3] = ["no", "plain", "in brackets"];
pub(crate) const PLACES: [&str; 3] = ["outside", "inline", "by hand"];
/// The last four depend on the unit.
pub(crate) const PRECISIONS: [&str; 10] =
    ["0", "0.0", "0.00", "0.000", "0.0000", "0.00000", "0.00 in / 0 mil / 0.0 mm", "0.000 in / 0 mil / 0.00 mm", "0.0000 in / 0.0 mil / 0.000 mm", "0.00000 in / 0.00 mil / 0.0000 mm"];

#[cfg(test)]
#[path = "dimensions_tests.rs"]
mod tests;
