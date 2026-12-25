//! Drill maps and the symbols of drill charts. A map stores only where its marks go; which hole
//! has which mark follows from all the holes there are, as in KiCad's `drill_symbol_assigner.cpp`.
use super::drill_charts::Around;
use super::*;
use crate::editors::sexpr::{Sexpr, atom, list, num};
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// What the marks of a board are made with, `(drill_symbol_profile …)` in its setup.
pub(super) struct Profile {
    by: HashSet<String>,
    policy: String,
    size: f64,
    width: f64,
    freeze: bool,
    pub(super) known: BTreeMap<String, Mark>,
    /// What the assignments say of their holes.
    pub(super) words: BTreeMap<String, String>,
}
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Mark {
    Shape(usize),
    Letter(String),
    /// The hole's own diameter.
    Size,
}
/// The layers a hole goes through as they are written, and whether it is a backdrill.
pub(super) type Span = (String, String, bool);

/// One drilling. Lengths are in nanometres, as they are in KiCad's keys.
#[derive(Clone, Debug)]
pub(super) struct Hole {
    pub(super) at: XY,
    pub(super) angle: f64,
    pub(super) size: [i64; 2],
    pub(super) slot: bool,
    pub(super) plated: bool,
    /// Copper layers counted from the front; the back is 31.
    pub(super) ends: [usize; 2],
    /// 0 for the hole, 1 and 2 for its backdrills.
    pub(super) kind: u8,
    pub(super) function: u8,
    pub(super) protection: [bool; 8],
    pub(super) machining: [[i64; 4]; 2],
    pub(super) span: Span,
}
impl Hole {
    pub(super) fn diameter(&self) -> i64 {
        self.size[0].min(self.size[1])
    }
}

/// The holes of a board by what the document says of each, so that they are read once.
#[derive(Clone, Default)]
pub(super) struct Drills {
    known: HashMap<u64, Vec<Hole>>,
    /// The strokes of each map or chart, by its place among the items.
    marks: Vec<(u32, Vec<Shape>)>,
    /// The marks given out since the board was read. KiCad does not take them back either.
    given: BTreeMap<String, Mark>,
    /// The charts whose cells in the file no longer say what the holes are.
    stale: Vec<(u32, Sexpr)>,
    setup: Option<Sexpr>,
    /// Only a part of a board, so that its charts are shown as they are.
    pub(super) keep: bool,
}

pub(super) fn nm(v: f64) -> i64 {
    (v * 1e6).round() as i64
}
pub(super) fn ordinal(layer: &str) -> usize {
    match layer {
        "F.Cu" => 0,
        "B.Cu" => 31,
        _ => layer.strip_prefix("In").and_then(|n| n.strip_suffix(".Cu")).and_then(|n| n.parse().ok()).unwrap_or(0),
    }
}
fn yes(n: Option<&Sexpr>) -> bool {
    n.is_some_and(|n| n.arg(0) == "yes")
}

impl Profile {
    fn read(setup: Option<&Sexpr>) -> Self {
        let n = setup.and_then(|s| s.get("drill_symbol_profile"));
        let of = |key: &str, usual: f64| n.and_then(|n| n.get(key)?.num(0)).unwrap_or(usual);
        let by = match n.and_then(|n| n.get("group_by")) {
            Some(keys) => keys.items().iter().skip(1).map(Sexpr::text).collect(),
            None => ["size", "slot", "plating", "span", "operation", "post_machining"].map(String::from).into(),
        };
        let known = n.into_iter().flat_map(|n| n.all("assignment")).filter_map(|a| {
            let mark = a.get("mark")?;
            let mark = match mark.arg(0).as_str() {
                "letter" => Mark::Letter(mark.arg(1)),
                "size_text" => Mark::Size,
                _ => Mark::Shape(mark.num(1)? as usize),
            };
            Some((a.get("key")?.arg(0), mark))
        });
        let words = n.into_iter().flat_map(|n| n.all("assignment")).filter_map(|a| Some((a.get("key")?.arg(0), a.get("descr")?.arg(0))));
        Self {
            by,
            policy: n.and_then(|n| n.get("default_marks")).map_or("shapes_then_letters".into(), |p| p.arg(0)),
            size: of("size", 1.5),
            width: of("width", 0.15),
            freeze: n.and_then(|n| n.get("freeze_assignments")).is_none_or(|f| f.arg(0) == "yes"),
            known: known.collect(),
            words: words.collect(),
        }
    }
    /// The board's setup with every mark that was given out, so that a hole keeps its own.
    fn recorded(&self, setup: &Sexpr) -> Sexpr {
        let mut setup = setup.clone();
        let mut n = setup.get("drill_symbol_profile").cloned().unwrap_or_else(|| {
            let by = ["size", "slot", "plating", "span", "operation", "post_machining"].map(atom);
            list("drill_symbol_profile", [
                list("group_by", by), list("default_marks", [atom(&self.policy)]), list("size", [num(self.size)]),
                list("width", [num(self.width)]), list("freeze_assignments", [atom(if self.freeze { "yes" } else { "no" })]),
            ])
        });
        n.items_mut().retain(|i| i.key() != "assignment");
        n.items_mut().extend(self.known.iter().map(|(key, mark)| {
            let mark = match mark {
                Mark::Shape(i) => vec![atom("shape"), num(*i as f64)],
                Mark::Letter(l) => vec![atom("letter"), sexpr::quote(l)],
                Mark::Size => vec![atom("size_text")],
            };
            let mut all = vec![list("key", [sexpr::quote(key)]), list("mark", mark)];
            all.extend(self.words.get(key).map(|w| list("descr", [sexpr::quote(w)])));
            list("assignment", all)
        }));
        if setup.get("drill_symbol_profile").is_some() {
            setup.set(n);
        } else {
            let all = setup.items_mut();
            let at = all.iter().position(|i| i.key() == "pcbplotparams").unwrap_or(all.len());
            all.insert(at, n);
        }
        setup
    }
    /// `DRILL_SYMBOL_PROFILE::GroupKeyString`: holes with the same one have the same mark.
    pub(super) fn key(&self, h: &Hole) -> String {
        let mut key = "v1".to_owned();
        let mut add = |by: &str, text: String| if self.by.contains(by) { key += &text };
        add("size", format!("|d{}", h.diameter()));
        add("slot", if h.slot { format!("|s{}x{}", h.size[0], h.size[1]) } else { "|s-".into() });
        add("plating", format!("|p{}", u8::from(h.plated)));
        add("span", format!("|L{}-{}", h.ends[0], h.ends[1]));
        add("operation", format!("|k{}", h.kind));
        add("hole_function", format!("|a{}", h.function));
        add("protection", format!("|r{}", h.protection.map(|p| if p { "1" } else { "0" }).concat()));
        let side = |m: [i64; 4]| m.map(|v| v.to_string()).join(":");
        add("post_machining", format!("|m{}/{}", side(h.machining[0]), side(h.machining[1])));
        key
    }
    /// `AssignDrillSymbols`: what is recorded stays, the rest take the first marks still free,
    /// plated holes before others and small ones before large ones.
    pub(super) fn assign<'a>(&self, holes: impl Iterator<Item = &'a Hole>) -> BTreeMap<String, Mark> {
        let groups: BTreeSet<(bool, i64, String)> = holes.map(|h| (!h.plated, h.diameter(), self.key(h))).collect();
        let mut out: BTreeMap<String, Mark> = BTreeMap::new();
        if self.freeze {
            out.extend(groups.iter().filter_map(|g| Some((g.2.clone(), self.known.get(&g.2)?.clone()))));
        }
        let mut used: Vec<Mark> = out.values().cloned().collect();
        for (_, _, key) in groups {
            if out.contains_key(&key) {
                continue;
            }
            let shape = (0..CURATED.len()).map(Mark::Shape).find(|m| !used.contains(m));
            let letter = || {
                let name = |i: u8| if i < 26 { char::from(b'A' + i).to_string() } else { String::new() };
                let two = (0..26).flat_map(|a| (0..26).map(move |b| (a, b))).map(|(a, b)| name(a) + &name(b));
                (0..26).map(name).chain(two).map(Mark::Letter).find(|m| !used.contains(m)).unwrap_or(Mark::Letter("?".into()))
            };
            let mark = match self.policy.as_str() {
                "size_text" => Mark::Size,
                "letters" => letter(),
                "shapes" => shape.unwrap_or(Mark::Shape(0)),
                _ => shape.unwrap_or_else(letter),
            };
            used.push(mark.clone());
            out.insert(key, mark);
        }
        out
    }
}

/// The marks that stay easy to tell apart, as in `drill_markers.cpp`. The bits are a circle, a
/// square, a lozenge, -, |, \ and /.
const CURATED: [u8; 12] = [0o003, 0o100, 0o014, 0o040, 0o020, 0o103, 0o017, 0o023, 0o114, 0o140, 0o054, 0o143];

fn marker([x, y]: XY, r: f64, shape: usize, w: f64) -> Vec<Shape> {
    let bits = CURATED.get(shape).copied().unwrap_or(CURATED[0]);
    let line = |a: XY, b: XY| Shape::Line([x + a[0], y + a[1]], [x + b[0], y + b[1]], w);
    let ring = |p: [XY; 4]| (0..4).map(|i| line(p[i], p[(i + 1) % 4])).collect::<Vec<_>>();
    let mut out = vec![];
    for (bit, a, b) in [(1, [-r, -r], [r, r]), (2, [r, -r], [-r, r]), (4, [0., -r], [0., r]), (8, [-r, 0.], [r, 0.])] {
        if bits & bit != 0 {
            out.push(line(a, b));
        }
    }
    if bits & 0o20 != 0 {
        out.extend(ring([[0., r], [r, 0.], [0., -r], [-r, 0.]]));
    }
    if bits & 0o40 != 0 {
        let s = r / 1.4142;
        out.extend(ring([[s, s], [s, -s], [-s, -s], [-s, s]]));
    }
    if bits & 0o100 != 0 {
        out.push(Shape::Circle([x, y], r, w));
    }
    out
}

/// The holes of a pad or a via, as `drill_enumerator.cpp` finds them. Those that a pad has
/// drilled from the back are left out there too.
fn holes(n: &Sexpr, at: XY, setup: Option<&Sexpr>) -> Vec<Hole> {
    let through = ("F.Cu".to_owned(), "B.Cu".to_owned(), false);
    let blank = Hole {
        at, angle: 0., size: [0; 2], slot: false, plated: true, ends: [0, 31], kind: 0, function: 1,
        protection: [false; 8], machining: [[0; 4]; 2], span: through.clone(),
    };
    let Some(drill) = n.get("drill") else { return vec![] };
    if n.key() == "pad" {
        let oval = drill.arg(0) == "oval";
        let first = usize::from(oval);
        let Some(x) = drill.num(first).map(nm).filter(|x| *x > 0) else { return vec![] };
        let y = drill.num(first + 1).filter(|_| oval).map_or(x, nm);
        let plated = n.arg(1) != "np_thru_hole";
        let function = match n.get("property").map(|p| p.arg(0)).as_deref() {
            _ if !plated => 7,
            Some("pad_prop_castellated") => 5,
            Some("pad_prop_pressfit") => 6,
            _ => 4,
        };
        let angle = n.get("at").and_then(|a| a.num(2)).unwrap_or(0.);
        return vec![Hole { angle, size: [x, y], slot: oval && x != y, plated, function, ..blank }];
    }
    let mut out = vec![];
    let ends = n.get("layers").map(|l| [l.arg(0), l.arg(1)]).unwrap_or(["F.Cu".into(), "B.Cu".into()]);
    if let Some(d) = drill.num(0).map(nm).filter(|d| *d > 0) {
        let usual = |what: &str, key: &str| -> bool {
            let own = n.get(what);
            if key.is_empty() {
                return own.and_then(|o| told(&o.arg(0))).unwrap_or_else(|| yes(setup.and_then(|s| s.get(what))));
            }
            side(own, key).or_else(|| match setup?.get(what) {
                None => (what == "tenting").then_some(true),
                all => side(all, key),
            }) == Some(true)
        };
        let mut protection = [usual("filling", ""), usual("capping", ""), false, false, false, false, false, false];
        for (i, what) in ["covering", "plugging", "tenting"].into_iter().enumerate() {
            protection[2 + 2 * i] = ends[0] == "F.Cu" && usual(what, "front");
            protection[3 + 2 * i] = ends[1] == "B.Cu" && usual(what, "back");
        }
        let machined = |key: &str| {
            let Some(m) = n.get(key) else { return [0; 4] };
            let of = |k: &str| m.get(k).and_then(|v| v.num(0));
            let mode = if m.arg(0) == "countersink" { 3 } else { 2 };
            [mode, of("size").map_or(0, nm), of("depth").map_or(0, nm), of("angle").map_or(0, |a| (a * 10.).round() as i64)]
        };
        let straight = ends[0] == "F.Cu" && ends[1] == "B.Cu";
        out.push(Hole {
            size: [d; 2],
            ends: [ordinal(&ends[0]), ordinal(&ends[1])],
            function: if straight { 1 } else { 2 },
            protection,
            machining: [machined("front_post_machining"), machined("back_post_machining")],
            span: (ends[0].clone(), ends[1].clone(), false),
            ..blank.clone()
        });
    }
    for (kind, key) in [(1, "backdrill"), (2, "tertiary_drill")] {
        let Some(back) = n.get(key) else { continue };
        let (Some(d), Some(l)) = (back.get("size").and_then(|s| s.num(0)).map(nm).filter(|d| *d > 0), back.get("layers")) else { continue };
        let mut ends = [ordinal(&l.arg(0)), ordinal(&l.arg(1))];
        ends.sort_unstable();
        out.push(Hole { size: [d; 2], plated: false, kind, function: 3, ends, span: (l.arg(0), l.arg(1), true), ..blank.clone() });
    }
    out
}

/// A via that says `none` is as the board has it.
fn told(v: &str) -> Option<bool> {
    match v {
        "yes" => Some(true),
        "no" => Some(false),
        _ => None,
    }
}
/// What `(tenting (front yes) (back no))` says of one side, or as it was, `(tenting front)`.
fn side(n: Option<&Sexpr>, key: &str) -> Option<bool> {
    let n = n?;
    let plain = n.items().iter().skip(1).any(|i| i.key().is_empty() && i.text() == key);
    n.get(key).and_then(|v| told(&v.arg(0))).or(plain.then_some(true))
}
/// The holes of a via or of all pads of a footprint.
fn holes_of(n: &Sexpr, setup: Option<&Sexpr>) -> Vec<Hole> {
    if n.key() == "via" {
        return holes(n, n.xy("at").unwrap_or_default(), setup);
    }
    // KiCad 11 has `(transform (translate 1 2) (rotate 90) (scale 1 1))` in place of `(at 1 2 90)`.
    let new = n.get("transform");
    let at = new.and_then(|t| t.xy("translate")).or_else(|| n.xy("at")).unwrap_or_default();
    let turn = new.map_or_else(|| n.get("at")?.num(2), |t| t.get("rotate")?.num(0)).unwrap_or(0.);
    let [wide, high] = new.and_then(|t| t.xy("scale")).unwrap_or([1.; 2]);
    let (s, c) = turn.to_radians().sin_cos();
    let place = |p: &Sexpr| p.xy("at").map_or(at, |[x, y]| [at[0] + x * wide * c + y * high * s, at[1] - x * wide * s + y * high * c]);
    n.all("pad").flat_map(|p| holes(p, place(p), setup)).collect()
}

/// The strokes of one map, without the copy of the outline.
fn map_marks(map: &Sexpr, holes: &[&Hole], marks: &BTreeMap<String, Mark>, profile: &Profile) -> Vec<Shape> {
    let by = map.xy("offset").unwrap_or_default();
    let size = map.get("size").and_then(|s| s.num(0)).unwrap_or(profile.size);
    let only = map.get("span").filter(|s| s.arg(0) != "all").map(|s| {
        let rest: Vec<String> = s.items().iter().skip(3).map(Sexpr::text).collect();
        ((s.arg(0), s.arg(1), rest.iter().any(|t| t == "backdrill")), rest.iter().any(|t| t == "npth"))
    });
    let (w, r) = (profile.width, size / 2.);
    let mut out = vec![];
    for h in holes {
        if only.as_ref().is_some_and(|(span, npth)| *npth || *span != h.span) {
            continue;
        }
        let Some(mark) = marks.get(&profile.key(h)) else { continue };
        let at = [h.at[0] + by[0], h.at[1] + by[1]];
        match mark {
            Mark::Shape(i) => out.extend(marker(at, r, *i, w)),
            Mark::Letter(text) => out.push(Shape::Text(at, text.clone(), size, 0.)),
            Mark::Size => out.push(Shape::Text(at, format!("{:.2}", h.diameter() as f64 / 1e6), size, 0.)),
        }
        if yes(map.get("guide_cross")) {
            out.push(Shape::Line([at[0] - size, at[1]], [at[0] + size, at[1]], w));
            out.push(Shape::Line([at[0], at[1] - size], [at[0], at[1] + size], w));
        }
        if h.slot && map.get("outline_slots").is_none_or(|s| s.arg(0) == "yes") {
            // The way the mill goes, with the round ends beyond it.
            let [x, y] = h.size.map(|v| v as f64 / 1e6);
            let (thick, run, turn) = if x > y { (y, (x - y) / 2., h.angle) } else { (x, (y - x) / 2., h.angle + 90.) };
            let (s, c) = turn.to_radians().sin_cos();
            let put = |u: f64, v: f64| [at[0] + u * c + v * s, at[1] - u * s + v * c];
            let half = thick / 2.;
            out.push(Shape::Line(put(-run, -half), put(run, -half), w));
            out.push(Shape::Line(put(-run, half), put(run, half), w));
            out.push(Shape::Arc(put(run, 0.), half, turn - 90., 180., w));
            out.push(Shape::Arc(put(-run, 0.), half, turn + 90., 180., w));
        }
    }
    out
}
/// The shapes in the symbol column of a chart, which its cells do not have as text.
fn chart_marks(chart: &Sexpr, profile: &Profile) -> Vec<Shape> {
    let Some(rows) = chart.get("row_shapes") else { return vec![] };
    let column = rows.get("column").and_then(|c| c.num(0)).unwrap_or(-1.);
    let across = chart.get("column_count").and_then(|c| c.num(0)).unwrap_or(0.);
    let cells: Vec<&Sexpr> = chart.get("cells").into_iter().flat_map(|c| c.all("table_cell")).collect();
    let shapes = rows.all("shape").filter_map(|s| Some((s.num(0)?, s.num(1)? as usize)));
    let drawn = shapes.filter(|_| column >= 0. && column < across).filter_map(|(row, shape)| {
        let cell = cells.get((row * across + column) as usize)?;
        let (a, b) = (cell.xy("start")?, cell.xy("end")?);
        let r = (profile.size / 2.).min((b[0] - a[0]).abs().min((b[1] - a[1]).abs()) / 3.);
        (r > 0.).then(|| marker([(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.], r, shape, profile.width))
    });
    drawn.flatten().collect()
}
fn touches(shape: &Shape, at: XY, t: f64) -> bool {
    match shape {
        Shape::Line(a, b, w) => {
            let d = [b[0] - a[0], b[1] - a[1]];
            let far = d[0] * d[0] + d[1] * d[1];
            let k = if far > 0. { (((at[0] - a[0]) * d[0] + (at[1] - a[1]) * d[1]) / far).clamp(0., 1.) } else { 0. };
            (at[0] - a[0] - k * d[0]).hypot(at[1] - a[1] - k * d[1]) <= w / 2. + t
        }
        Shape::Circle(c, r, w) => ((at[0] - c[0]).hypot(at[1] - c[1]) - r).abs() <= w / 2. + t,
        Shape::Text(c, _, h, _) => (at[0] - c[0]).abs().max((at[1] - c[1]).abs()) <= h / 2. + t,
        _ => false,
    }
}

impl Drills {
    /// Whether the board has no maps and charts.
    pub(super) fn is_empty(&self) -> bool {
        self.marks.is_empty() && self.stale.is_empty() && self.setup.is_none()
    }
}
impl Doc {
    /// The text of an item that is a chart or a map, which the engine takes for something else.
    pub(super) fn charted(&self, t: &Raw) -> R<Option<String>> {
        if t.parent != KB_NONE || !matches!(t.kind, KB_ITEM_GRAPHIC | KB_ITEM_TEXT) || t.prim_count != 0 && t.kind != KB_ITEM_TEXT {
            return Ok(None);
        }
        let source = self.source(*t)?;
        Ok(["(drill_map", "(drill_chart", "(stackup_table"].iter().any(|k| source.starts_with(k)).then_some(source))
    }
    /// What the maps and charts on a board show. `edges` are the shapes of the board's outline,
    /// which every map repeats.
    pub(super) fn read_drills(&mut self, edges: &[Shape]) -> R<Vec<(Item, u32)>> {
        let was = std::mem::take(&mut self.drills);
        if self.kind != KB_DOC_BOARD {
            return Ok(vec![]);
        }
        // A map draws nothing in the engine, and a chart is one of few texts.
        let mut found = vec![];
        for (i, t) in self.items.iter().enumerate() {
            if let Some(source) = self.charted(t)? {
                found.push((i as u32, sexpr::parse(&source).map_err(|e| format!("Item parse: {e:?}"))?));
            }
        }
        if found.is_empty() {
            return Ok(vec![]);
        }
        let setup = self.section("setup").ok();
        let mut profile = Profile::read(setup.as_ref());
        for (key, mark) in was.given {
            profile.known.entry(key).or_insert(mark);
        }
        let mut next = Drills::default();
        let order = self.board_holes(setup.as_ref(), &was.known, &mut next.known)?;
        let all: Vec<&Hole> = order.iter().flat_map(|k| &next.known[k]).collect();
        let mut out = vec![];
        let mut kept = vec![];
        let color = |t: &Raw| self.layers.iter().find(|l| l.id == t.layer).map_or(0x9ca3afff, |l| l.color);
        // Charts first, as they give out the marks that the maps show.
        if found.iter().any(|f| !is_map(&f.1)) {
            let around = Around::read(self);
            for (i, n) in found.iter_mut().filter(|f| !is_map(&f.1)) {
                let t = &self.items[*i as usize];
                // One that cannot be made anew is shown as it was saved.
                if !was.keep
                    && let Ok(new) = drill_charts::rebuilt(n, &all, &mut profile, &around)
                    && new != *n
                {
                    let mut table = new.clone();
                    table.items_mut()[0] = atom("table");
                    let layers = self.section("layers")?;
                    let text = list("kicad_pcb", [list("version", [atom("20260623")]), layers, table]).to_file();
                    if let Some(scene) = Doc::drawn_from(text.as_bytes())?.scene.take() {
                        out.extend(scene.items().iter().map(|item| (Item { id: self.ids[*i as usize], ..item.clone() }, *i)));
                    }
                    *n = new.clone();
                    next.stale.push((*i, new));
                }
                let shapes = chart_marks(n, &profile);
                out.extend(shapes.iter().map(|s| (Item { id: self.ids[*i as usize], layer: t.layer, color: color(t), shape: s.clone() }, *i)));
                kept.push((*i, shapes));
            }
        }
        let marks = profile.assign(all.iter().copied());
        for (i, n) in found.iter().filter(|f| is_map(&f.1)) {
            let t = &self.items[*i as usize];
            let mut shapes = map_marks(n, &all, &marks, &profile);
            let by = n.xy("offset").unwrap_or_default();
            shapes.extend(edges.iter().map(|e| thin(crate::editors::tools::shifted(e, by), profile.width)));
            out.extend(shapes.iter().map(|s| (Item { id: self.ids[*i as usize], layer: t.layer, color: color(t), shape: s.clone() }, *i)));
            kept.push((*i, shapes));
        }
        next.setup = setup.map(|s| (profile.recorded(&s), s)).filter(|(new, old)| found.iter().any(|f| f.1.key() == "drill_chart") && new != old).map(|s| s.0);
        next.given = profile.known;
        next.marks = kept;
        self.drills = next;
        Ok(out)
    }
    /// The holes of every via and footprint, filed under what the document says of it. A pad
    /// need not have an id of its own, so it is read with its footprint.
    fn board_holes(&self, setup: Option<&Sexpr>, was: &HashMap<u64, Vec<Hole>>, known: &mut HashMap<u64, Vec<Hole>>) -> R<Vec<u64>> {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut order = vec![];
        let drilled = |t: &&Raw| t.parent == KB_NONE && matches!(t.kind, KB_ITEM_FOOTPRINT | KB_ITEM_VIA);
        let mut ids = HashSet::new();
        if self.items.iter().filter(drilled).any(|t| (t.uuid_hi, t.uuid_lo) == (0, 0) || !ids.insert((t.uuid_hi, t.uuid_lo))) {
            // Boards from other programs may have no ids or the same twice, so that only the whole
            // text has it all.
            let raw = read(1 << 16, |p, n, r| unsafe { api().kb_doc_serialize(self.h, p, n, r) })?;
            let board = sexpr::parse(&decode_snapshot(raw)?).map_err(|e| format!("Board parse: {e:?}"))?;
            known.insert(0, board.items().iter().filter(|n| matches!(n.key(), "via" | "footprint" | "module")).flat_map(|n| holes_of(n, setup)).collect());
            return Ok(vec![0]);
        }
        for t in self.items.iter().filter(|t| drilled(t)) {
            let source = self.source(*t)?;
            if !source.contains("(drill") {
                continue;
            }
            let mut h = DefaultHasher::new();
            source.hash(&mut h);
            let key = h.finish();
            if !known.contains_key(&key) {
                let of = match was.get(&key) {
                    Some(of) => of.clone(),
                    None => {
                        holes_of(&sexpr::parse(&source).map_err(|e| format!("Item parse: {e:?}"))?, setup)
                    }
                };
                known.insert(key, of);
            }
            order.push(key);
        }
        Ok(order)
    }
    /// Whether the cells of an item are drawn anew instead of as they are in the file.
    pub(super) fn redrawn(&self, item: u32) -> bool {
        self.drills.stale.iter().any(|s| s.0 == item)
    }
    /// Write what the charts say now, as KiCad does when it saves.
    pub(super) fn write_charts(&mut self, actor: &str) -> R<()> {
        if self.drills.stale.is_empty() && self.drills.setup.is_none() {
            return Ok(());
        }
        let mut put: Vec<Sexpr> = self.drills.stale.iter().map(|s| s.1.clone()).collect();
        let mut keys = put.iter().map(|n| uuid_words(&n.get("uuid")?.arg(0))).collect::<Option<Vec<_>>>().ok_or("The chart has no UUID")?;
        if let Some(setup) = self.drills.setup.clone() {
            keys.push(sections::section_id("setup")?);
            put.push(setup);
        }
        self.commit_keyed(actor, "Refresh drill charts", Batch { put, ..Batch::default() }, keys, sections::as_filed).map(|_| ())
    }
    pub(super) fn drills_at(&self, at: XY, t: f64) -> impl Iterator<Item = u32> + '_ {
        self.drills.marks.iter().filter(move |(_, shapes)| shapes.iter().any(|s| touches(s, at, t))).map(|m| m.0)
    }
}
/// The same shape as a line of width `w`.
fn thin(shape: Shape, w: f64) -> Shape {
    match shape {
        Shape::Line(a, b, _) => Shape::Line(a, b, w),
        Shape::Circle(c, r, _) => Shape::Circle(c, r, w),
        Shape::Arc(c, r, a, d, _) => Shape::Arc(c, r, a, d, w),
        Shape::Polygon(v, _) => Shape::Polygon(v, w),
        other => other,
    }
}

pub(super) fn is_map(n: &Sexpr) -> bool {
    n.key() == "drill_map"
}
pub(super) fn properties(n: &Sexpr) -> Vec<(String, String)> {
    if !is_map(n) {
        return vec![];
    }
    let [x, y] = n.xy("offset").unwrap_or_default();
    let of = |key: &str| if yes(n.get(key)) { "yes" } else { "no" }.to_owned();
    vec![
        ("Offset X".into(), num(x).text()),
        ("Offset Y".into(), num(y).text()),
        ("Symbol size".into(), n.get("size").map(|s| s.arg(0)).unwrap_or_default()),
        ("Outline slots".into(), of("outline_slots")),
        ("Guide cross".into(), of("guide_cross")),
    ]
}
pub(super) fn set(n: &mut Sexpr, key: &str, value: &str) -> R<bool> {
    if !is_map(n) {
        return Ok(false);
    }
    let [x, y] = n.xy("offset").unwrap_or_default();
    let mut offset = |p: XY| -> R<()> {
        units(p[0])?;
        units(p[1])?;
        n.set(list("offset", p.map(num)));
        Ok(())
    };
    match key {
        "Offset X" => offset([board_edits::length(value)?, y])?,
        "Offset Y" => offset([x, board_edits::length(value)?])?,
        "Symbol size" => {
            let v = board_edits::length(value)?;
            if !(0.01..=100.).contains(&v) {
                return Err("The size is between 0.01 and 100 mm".into());
            }
            n.set(list("size", [num(v)]));
        }
        "Outline slots" | "Guide cross" => {
            let on = match value.trim().to_lowercase().as_str() {
                "yes" | "true" | "1" | "on" => "yes",
                "no" | "false" | "0" | "off" => "no",
                _ => return Err(format!("{value} is neither yes nor no")),
            };
            n.set(list(if key == "Guide cross" { "guide_cross" } else { "outline_slots" }, [atom(on)]));
        }
        _ => return Ok(false),
    }
    Ok(true)
}
/// The marks move off their holes; nothing else of a map has a place.
pub(super) fn shift(n: &mut Sexpr, by: XY) {
    let [x, y] = n.xy("offset").unwrap_or_default();
    n.set(list("offset", [num(x + by[0]), num(y + by[1])]));
}
/// The layer for a new map or chart: the one in hand if it is for notes and not `taken`, or the
/// first of that kind. Marks on the layers that are made would spoil them.
fn paper(layers: &Sexpr, layer: &str, taken: &[String]) -> R<String> {
    let has: Vec<String> = layers.items().iter().skip(1).map(|l| l.arg(0)).collect();
    let user = (1..=45).map(|i| format!("User.{i}"));
    let papers = ["Dwgs.User", "Cmts.User", "Eco1.User", "Eco2.User", "F.Fab", "B.Fab"].map(String::from).into_iter().chain(user);
    let mut free = papers.filter(|p| has.contains(p) && !taken.contains(p)).peekable();
    let first = free.peek().cloned();
    free.find(|p| p == layer).or(first).ok_or("The board has no free layer for notes. Turn one on in Board Setup".into())
}
impl Doc {
    /// A clipboard with a new drill map, chart or stackup table, and the layer it is for.
    pub(super) fn new_drawing(&self, kind: &str, layer: &str) -> R<(String, String)> {
        let layers = self.section("layers")?;
        let mut taken = vec![];
        if kind == "drill_map" {
            // Two on one layer would cover each other.
            for (i, _) in &self.drills.marks {
                let n = self.expression(self.items[*i as usize])?;
                taken.extend(n.get("layer").filter(|_| is_map(&n)).map(|l| l.arg(0)));
            }
            let layer = paper(&layers, layer, &taken)?;
            return Ok((clip(&layers, new_map(&layer)), layer));
        }
        let layer = paper(&layers, layer, &[])?;
        let around = Around::read(self);
        let mut known = HashMap::new();
        let order = self.board_holes(around.setup.as_ref(), &self.drills.known, &mut known)?;
        let found: Vec<&Hole> = order.iter().flat_map(|k| &known[k]).collect();
        let mut profile = Profile::read(around.setup.as_ref());
        profile.known.extend(self.drills.given.clone());
        let table = drill_charts::rebuilt(&drill_charts::blank(kind, &layer), &found, &mut profile, &around)?;
        Ok((clip(&layers, table), layer))
    }
}
/// A map with KiCad's own settings.
fn new_map(layer: &str) -> Sexpr {
    let on = |key: &str, v: &str| list(key, [atom(v)]);
    list("drill_map", [
        board_edits::fresh(),
        list("layer", [sexpr::quote(layer)]),
        list("offset", [num(0.), num(0.)]),
        list("size", [num(1.5)]),
        on("span", "all"),
        on("outline_slots", "yes"),
        on("guide_cross", "no"),
    ])
}
fn clip(layers: &Sexpr, n: Sexpr) -> String {
    list("kicad_pcb", [list("version", [atom("20260623")]), layers.clone(), n]).to_file()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn read(n: &str) -> Vec<Hole> {
        holes(&sexpr::parse(n).unwrap(), [1., 2.], None)
    }
    #[test]
    fn holes_have_the_keys_that_kicad_files_them_under() {
        let p = Profile::read(None);
        let key = |n: &str| read(n).iter().map(|h| p.key(h)).collect::<Vec<_>>();
        // From `api_kitchen_sink.kicad_pcb`, written by KiCad.
        assert_eq!(key("(via (at 1 2) (size 0.6) (drill 0.3) (layers \"F.Cu\" \"B.Cu\"))"), ["v1|d300000|s-|p1|L0-31|k0|m0:0:0:0/0:0:0:0"]);
        assert_eq!(key("(pad \"1\" thru_hole circle (at 0 0) (size 2 2) (drill 1.143) (layers \"*.Cu\"))"), ["v1|d1143000|s-|p1|L0-31|k0|m0:0:0:0/0:0:0:0"]);
        assert_eq!(key("(pad \"\" np_thru_hole oval (at 0 0 90) (size 2 1) (drill oval 2 1) (layers \"*.Cu\"))"), ["v1|d1000000|s2000000x1000000|p0|L0-31|k0|m0:0:0:0/0:0:0:0"]);
        let back = key("(via (at 1 2) (size 0.6) (drill 0.3) (backdrill (size 0.5) (layers \"B.Cu\" \"In2.Cu\")) (layers \"F.Cu\" \"B.Cu\"))");
        assert_eq!(back[1], "v1|d500000|s-|p0|L2-31|k1|m0:0:0:0/0:0:0:0");
        let via = "(via (at 1 2) (drill 0.3) (layers \"F.Cu\" \"B.Cu\") (tenting (front none) (back no)))";
        let of = |setup: &str| holes(&sexpr::parse(via).unwrap(), [0.; 2], Some(&sexpr::parse(setup).unwrap()))[0].protection;
        assert_eq!((of("(setup)")[6..].to_vec(), of("(setup (tenting back))")[6..].to_vec()), (vec![true, false], vec![false, false]));
        let new = "(footprint \"A\" (transform (translate 10 5) (rotate 90) (scale 1 1)) (pad \"1\" thru_hole circle (at 2 1 90) (drill 1)))";
        let [x, y] = holes_of(&sexpr::parse(new).unwrap(), None)[0].at;
        assert!((x - 11.).abs() < 1e-9 && (y - 3.).abs() < 1e-9);
        assert!(key("(pad \"1\" smd rect (at 0 0) (size 2 2) (layers \"F.Cu\"))").is_empty());
    }
    #[test]
    fn marks_go_from_small_to_large_and_recorded_ones_stay() {
        let via = |d: f64| read(&format!("(via (at 1 2) (size 3) (drill {d}) (layers \"F.Cu\" \"B.Cu\"))")).remove(0);
        let all = [via(1.), via(0.3), via(0.5)];
        let p = Profile::read(None);
        let of = |p: &Profile, all: &[Hole]| { let m = p.assign(all.iter()); all.iter().map(|h| m[&p.key(h)].clone()).collect::<Vec<_>>() };
        assert_eq!(of(&p, &all), [Mark::Shape(2), Mark::Shape(0), Mark::Shape(1)]);
        let setup = format!("(setup (drill_symbol_profile (group_by size) (default_marks shapes) (size 2) (width 0.1) (freeze_assignments yes) (assignment (key \"v1|d{}\") (mark shape 0))))", 500_000);
        let kept = Profile::read(Some(&sexpr::parse(&setup).unwrap()));
        assert_eq!(of(&kept, &all), [Mark::Shape(2), Mark::Shape(1), Mark::Shape(0)]);
        // After the shapes come letters.
        let many: Vec<Hole> = (1..=14).map(|d| via(f64::from(d) / 10.)).collect();
        assert_eq!(of(&p, &many)[11..], [Mark::Shape(11), Mark::Letter("A".into()), Mark::Letter("B".into())]);
    }
    #[test]
    fn a_map_moves_its_marks_only() {
        let layers = sexpr::parse("(layers (0 \"F.Cu\" signal) (17 \"Dwgs.User\" user) (35 \"F.Fab\" user))").unwrap();
        assert_eq!(paper(&layers, "F.Cu", &[]).unwrap(), "Dwgs.User");
        assert_eq!(paper(&layers, "F.Fab", &[]).unwrap(), "F.Fab");
        assert_eq!(paper(&layers, "F.Cu", &["Dwgs.User".into()]).unwrap(), "F.Fab");
        let mut n = new_map("Dwgs.User");
        shift(&mut n, [50., 0.]);
        assert!(set(&mut n, "Guide cross", "yes").unwrap() && set(&mut n, "Symbol size", "0").is_err());
        let p = Profile::read(None);
        let slot = read("(pad \"\" thru_hole oval (at 0 0 90) (size 3 2) (drill oval 2 1) (layers \"*.Cu\"))");
        let marks = p.assign(slot.iter());
        let drawn = map_marks(&n, &slot.iter().collect::<Vec<_>>(), &marks, &p);
        // X, cross, slot of two lines and two arcs.
        assert_eq!(drawn.len(), 2 + 2 + 4);
        assert_eq!(drawn[0], Shape::Line([50.25, 1.25], [51.75, 2.75], 0.15));
        let Shape::Arc(c, r, ..) = drawn[6] else { panic!() };
        assert!((c[0] - 51.).abs() < 1e-9 && (c[1] - 1.5).abs() < 1e-9 && r == 0.5);
        n.set(sexpr::parse("(span \"F.Cu\" \"In1.Cu\")").unwrap());
        assert!(map_marks(&n, &slot.iter().collect::<Vec<_>>(), &marks, &p).is_empty());
    }
}
