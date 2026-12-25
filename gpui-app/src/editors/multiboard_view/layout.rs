//! Where the boards, their connectors and the connections between them are drawn. Plain numbers, no screen.
//! The shape is that of KiCad's multi-board window: connectors in rows under a title, connections in right angles.
use super::mb::{MbConnection, MbModule, MbSchematic};

pub type XY = [f64; 2];

/// Millimetres on the sheet.
pub const TITLE: f64 = 12.5;
pub const ROW: f64 = 11.5;
const FIRST: f64 = 22.;
const STEP: f64 = 15.;
/// Boards closer than this from left to right stand in one column.
const COLUMN: f64 = 20.;
/// Room kept right of a column for the connections inside it.
const BESIDE: f64 = 48.;

pub fn height(m: &MbModule) -> f64 {
    m.size[1].max(24. + STEP * m.entries.len() as f64)
}

/// The middle of a connector's row.
pub fn row(m: &MbModule, entry: usize) -> f64 {
    m.at[1] + FIRST + STEP * entry as f64
}

pub fn port(m: &MbModule, entry: usize, right: bool) -> XY {
    [if right { m.at[0] + m.size[0] } else { m.at[0] }, row(m, entry)]
}

/// What a connection joins, by place: board and connector on either side, and whether it leaves to the right.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ends {
    pub from: (usize, usize, bool),
    pub to: (usize, usize, bool),
    pub column: bool,
}

pub fn ends(s: &MbSchematic, c: &MbConnection) -> Option<Ends> {
    let (a, b) = (s.module_index(&c.from_module)?, s.module_index(&c.to_module)?);
    let (i, j) = (s.modules[a].entry_index(&c.from_entry)?, s.modules[b].entry_index(&c.to_entry)?);
    let (x, y) = (s.modules[a].at[0], s.modules[b].at[0]);
    let column = (x - y).abs() < COLUMN;
    let right = column || x <= y;
    Some(Ends { from: (a, i, right), to: (b, j, column || !right), column })
}

/// The look: zoom in pixels per millimetre, and where the sheet's origin is in the window's area.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Eye {
    pub zoom: f64,
    pub pan: XY,
}
impl Default for Eye {
    fn default() -> Self {
        Self { zoom: 3.8, pan: [24., 24.] }
    }
}
impl Eye {
    pub fn to(&self, [x, y]: XY) -> XY {
        [self.pan[0] + x * self.zoom, self.pan[1] + y * self.zoom]
    }
    pub fn from(&self, [x, y]: XY) -> XY {
        [(x - self.pan[0]) / self.zoom, (y - self.pan[1]) / self.zoom]
    }
    /// What is under `at` stays there.
    pub fn zoom_at(&mut self, at: XY, by: f64) {
        let held = self.from(at);
        self.zoom = (self.zoom * by).clamp(0.1, 10.);
        self.pan = [at[0] - held[0] * self.zoom, at[1] - held[1] * self.zoom];
    }
    pub fn fit(s: &MbSchematic, [w, h]: XY) -> Self {
        let Some([x, y, r, b]) = bounds(s) else { return Self::default() };
        let (wide, high) = ((r - x).max(40.), (b - y).max(40.));
        let zoom = ((w - 110.).max(200.) / wide).min((h - 120.).max(200.) / high).clamp(0.1, 5.5);
        Self { zoom, pan: [(w - wide * zoom) / 2. - x * zoom, (h - high * zoom) / 2. - y * zoom] }
    }
}

pub fn bounds(s: &MbSchematic) -> Option<[f64; 4]> {
    let mut out: Option<[f64; 4]> = None;
    for m in &s.modules {
        let own = [m.at[0], m.at[1], m.at[0] + m.size[0], m.at[1] + height(m)];
        out = Some(out.map_or(own, |o| [o[0].min(own[0]), o[1].min(own[1]), o[2].max(own[2]), o[3].max(own[3])]));
    }
    let mut out = out?;
    for e in s.connections.iter().filter_map(|c| ends(s, c)).filter(|e| e.column) {
        for m in [&s.modules[e.from.0], &s.modules[e.to.0]] {
            out[2] = out[2].max(m.at[0] + m.size[0] + BESIDE);
        }
    }
    Some(out)
}

/// The corners of a connection in the window's area. Those between the same columns keep apart.
pub fn route(s: &MbSchematic, index: usize, eye: &Eye) -> Option<[XY; 4]> {
    let e = ends(s, &s.connections[index])?;
    let a = eye.to(port(&s.modules[e.from.0], e.from.1, e.from.2));
    let b = eye.to(port(&s.modules[e.to.0], e.to.1, e.to.2));
    let same = |c: &MbConnection| ends(s, c).is_some_and(|o| o.column == e.column);
    let before = s.connections[..index].iter().filter(|c| same(c)).count() as f64;
    let middle = if e.column { a[0].max(b[0]) + 36. + 12. * before } else { (a[0] + b[0]) / 2. + (before - 1.) * 12. };
    Some([a, [middle, a[1]], [middle, b[1]], b])
}

/// Left, top, right and bottom of a name's box.
pub type Label = [f64; 4];

/// Where the name of a connection goes: beside its line, clear of the names in `taken`. None without room for it,
/// or when its place is out of sight.
pub fn label(s: &MbSchematic, index: usize, eye: &Eye, letters: usize, [wide, high]: XY, taken: &[Label]) -> Option<Label> {
    const HIGH: f64 = 20.;
    let [a, m, n, b] = route(s, index, eye)?;
    let c = &s.connections[index];
    let column = ends(s, c)?.column;
    let room = if column { wide - m[0] - 16. } else { (a[0] - b[0]).abs() - 14. };
    if room < 45. {
        return None;
    }
    // Letters of this size are about 7 pixels wide; longer names are cut.
    let w = (letters as f64 * 7. + 16.).min(room);
    let (x, y) = if column {
        (m[0] + w / 2. + 8., (a[1] + b[1]) / 2.)
    } else if (a[1] - b[1]).abs() < 26. {
        ((a[0] + b[0]) / 2., a[1].min(b[1]) - HIGH / 2. - 8.)
    } else if c.kind == "cable" {
        ((a[0] + b[0]) / 2., a[1] - HIGH / 2. - 6.)
    } else {
        (n[0], b[1] + HIGH / 2. + 8.)
    };
    if x < 0. || y < 0. || x > wide || y > high {
        return None;
    }
    let keep = |v: f64, half: f64, end: f64| v.clamp(half + 6., (end - half - 6.).max(half + 6.)) - half;
    let (x, y) = (keep(x, w / 2., wide), keep(y, HIGH / 2., high));
    let free = |y: f64| taken.iter().all(|t| x >= t[2] || x + w <= t[0] || y >= t[3] || y + HIGH <= t[1]);
    // The nearest free place above or below; where there is none, names lie over each other.
    let steps = (0..12).flat_map(|n| [y + n as f64 * 11., y - n as f64 * 11.]);
    let y = steps.into_iter().find(|y| *y >= 0. && y + HIGH <= high && free(*y)).unwrap_or(y);
    Some([x, y, x + w, y + HIGH])
}

pub fn far(p: XY, a: XY, b: XY) -> f64 {
    let d = [b[0] - a[0], b[1] - a[1]];
    let long = d[0] * d[0] + d[1] * d[1];
    let t = if long == 0. { 0. } else { (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / long).clamp(0., 1.) };
    (p[0] - a[0] - t * d[0]).hypot(p[1] - a[1] - t * d[1])
}

/// What lies under a point of the area.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Under {
    /// The dot at a connector's edge, from where a connection is drawn.
    Port(usize, usize),
    Entry(usize, usize),
    Module(usize),
    Link(usize),
}

pub fn under(s: &MbSchematic, eye: &Eye, p: XY) -> Option<Under> {
    let at = eye.from(p);
    for (i, m) in s.modules.iter().enumerate().rev() {
        for k in 0..m.entries.len() {
            let near = |right| {
                let [x, y] = eye.to(port(m, k, right));
                (x - p[0]).hypot(y - p[1]) <= 8.
            };
            if near(false) || near(true) {
                return Some(Under::Port(i, k));
            }
        }
    }
    // Connections are drawn over the boards, but never cross one that stands clear.
    let link = (0..s.connections.len()).rev().find(|i| route(s, *i, eye).is_some_and(|r| r.windows(2).any(|w| far(p, w[0], w[1]) <= 6.)));
    if let Some(i) = link {
        return Some(Under::Link(i));
    }
    let (i, m) = s.modules.iter().enumerate().rev().find(|(_, m)| {
        at[0] >= m.at[0] && at[0] <= m.at[0] + m.size[0] && at[1] >= m.at[1] && at[1] <= m.at[1] + height(m)
    })?;
    let entry = (0..m.entries.len()).find(|k| (at[1] - row(m, *k)).abs() <= ROW / 2.);
    Some(entry.map_or(Under::Module(i), |k| Under::Entry(i, k)))
}
