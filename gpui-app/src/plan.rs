//! The routing plan of a board: corridors, planes and notes that are agreed before any copper is
//! drawn. It lives beside the board as `<board>.kicad_plan`, in KiCad's own format.
//! Only the person approves. Nothing here is reachable from the editor's sockets.
use crate::canvas::{Rect, XY};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    time::SystemTime,
};

mod change;
pub use change::{Change, For, matching};

/// The newest format this knows. A plan in a newer one is refused.
const FORMAT: u64 = 1;
const HISTORY: usize = 500;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Proposed,
    Approved,
    Rejected,
    Routing,
    Routed,
    Verified,
    Failed,
}
impl Status {
    const ALL: [(Self, &str); 7] = [
        (Self::Proposed, "proposed"),
        (Self::Approved, "approved"),
        (Self::Rejected, "rejected"),
        (Self::Routing, "routing"),
        (Self::Routed, "routed"),
        (Self::Verified, "verified"),
        (Self::Failed, "failed"),
    ];
    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|s| s.0 == self).map_or("", |s| s.1)
    }
    pub fn done(self) -> bool {
        matches!(self, Self::Routed | Self::Verified)
    }
    /// The person's word still counts: no copper has been drawn by it.
    fn open(self) -> bool {
        matches!(self, Self::Proposed | Self::Approved | Self::Rejected)
    }
    fn of(v: &Value) -> Result<Self, String> {
        let name = text(v, "status");
        if name.is_empty() {
            return Ok(Self::Proposed);
        }
        Self::ALL.iter().find(|s| s.1 == name).map(|s| s.0).ok_or_else(|| format!("unknown status {name}"))
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layer {
    pub name: String,
    pub power: bool,
    pub status: Status,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Group {
    pub id: String,
    pub name: String,
    /// RRGGBB
    pub color: Option<u32>,
    pub nets: Vec<String>,
    /// What the bus may differ and how long it may get, in mm. 0 for no limit.
    pub max_skew: f64,
    pub max_length: f64,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Corridor {
    pub id: String,
    pub group: String,
    pub layer: String,
    pub order: i64,
    pub path: Vec<XY>,
    pub width: f64,
    pub vias: Vec<XY>,
    pub escapes: Vec<XY>,
    /// The parts at its beginning and at its end.
    pub from: Vec<String>,
    pub to: Vec<String>,
    pub status: Status,
    pub locked: bool,
    pub edited: bool,
    pub routed: i64,
    pub total: i64,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plane {
    pub id: String,
    pub net: String,
    pub layer: String,
    pub color: Option<u32>,
    /// The outline, then its holes.
    pub outline: Vec<Vec<XY>>,
    pub priority: i64,
    pub status: Status,
    pub locked: bool,
    pub edited: bool,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Split {
    pub id: String,
    pub layer: String,
    pub path: Vec<XY>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Note {
    pub id: String,
    pub at: XY,
    /// `*` for every layer.
    pub layer: String,
    pub text: String,
    /// The item it is about, if it is about one.
    pub target: String,
}
/// Something about the plan that will not work.
#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub layer: String,
    pub items: Vec<String>,
    pub text: String,
    pub at: Option<XY>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    /// As it is in the file, with all this does not know about.
    raw: Value,
    pub layers: Vec<Layer>,
    pub groups: Vec<Group>,
    pub corridors: Vec<Corridor>,
    pub planes: Vec<Plane>,
    pub splits: Vec<Split>,
    pub notes: Vec<Note>,
}

fn text(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().to_owned()
}
fn need(v: &Value, key: &str) -> Result<String, String> {
    v[key].as_str().map(str::to_owned).ok_or_else(|| format!("an item has no {key}"))
}
fn point(v: &Value) -> Result<XY, String> {
    match v.as_array().map(Vec::as_slice) {
        Some([x, y]) => x.as_f64().zip(y.as_f64()).map(|(x, y)| [x, y]),
        _ => None,
    }
    .ok_or_else(|| format!("{v} is not a point"))
}
fn points(v: &Value) -> Result<Vec<XY>, String> {
    v.as_array().map_or(Ok(vec![]), |a| a.iter().map(point).collect())
}
fn color(v: &Value) -> Option<u32> {
    let hex = v["color"].as_str()?.strip_prefix('#')?;
    (hex.len() == 6).then(|| u32::from_str_radix(hex, 16).ok())?
}
fn list<T>(v: &Value, key: &str, read: impl Fn(&Value) -> Result<T, String>) -> Result<Vec<T>, String> {
    match &v[key] {
        Value::Null => Ok(vec![]),
        Value::Array(a) => a.iter().map(read).collect(),
        _ => Err(format!("{key} is not a list")),
    }
}

fn names(v: &Value, key: &str) -> Result<Vec<String>, String> {
    list(v, key, |n| n.as_str().map(str::to_owned).ok_or_else(|| format!("{n} in {key} is not a name")))
}

impl Plan {
    pub fn parse(source: &str) -> Result<Self, String> {
        let raw: Value = serde_json::from_str(source).map_err(|e| e.to_string())?;
        if !raw.is_object() {
            return Err("this is not a plan".into());
        }
        // Without a format it is one of the older drafts, which lay their items out differently.
        match raw["format"].as_u64() {
            Some(f) if f <= FORMAT => {}
            Some(f) => return Err(format!("it has format {f}, newer than this editor knows")),
            None => return Err("it is not in KiCad's plan format".into()),
        }
        let flag = |v: &Value, key: &str| v[key].as_bool().unwrap_or(false);
        let whole = |v: &Value| v.as_i64().unwrap_or(0);
        Ok(Self {
            layers: list(&raw, "layers", |l| {
                Ok(Layer { name: need(l, "layer")?, power: l["role"] == "power", status: Status::of(l)? })
            })?,
            groups: list(&raw, "groups", |g| {
                let id = need(g, "id")?;
                let name = g["name"].as_str().unwrap_or(&id).to_owned();
                let nets = names(g, "nets")?;
                let limit = |key: &str| g[key].as_f64().unwrap_or(0.);
                Ok(Group { id, name, color: color(g), nets, max_skew: limit("max_skew"), max_length: limit("max_length") })
            })?,
            corridors: list(&raw, "corridors", |c| {
                Ok(Corridor {
                    id: need(c, "id")?,
                    group: text(c, "group"),
                    layer: need(c, "layer")?,
                    order: whole(&c["order"]),
                    path: points(&c["path"])?,
                    width: c["width"].as_f64().unwrap_or(1.),
                    vias: points(&c["vias"])?,
                    escapes: list(c, "escapes", |e| point(&e["at"]))?,
                    from: names(c, "from")?,
                    to: names(c, "to")?,
                    status: Status::of(c)?,
                    locked: flag(c, "locked"),
                    edited: flag(c, "edited"),
                    routed: whole(&c["progress"]["routed"]),
                    total: whole(&c["progress"]["total"]),
                })
            })?,
            planes: list(&raw, "planes", |p| {
                Ok(Plane {
                    id: need(p, "id")?,
                    net: text(p, "net"),
                    layer: need(p, "layer")?,
                    color: color(p),
                    outline: list(p, "outline", points)?,
                    priority: whole(&p["priority"]),
                    status: Status::of(p)?,
                    locked: flag(p, "locked"),
                    edited: flag(p, "edited"),
                })
            })?,
            splits: list(&raw, "splits", |s| Ok(Split { id: need(s, "id")?, layer: need(s, "layer")?, path: points(&s["path"])? }))?,
            notes: list(&raw, "notes", |n| {
                let layer = n["layer"].as_str().unwrap_or("*").to_owned();
                Ok(Note { id: need(n, "id")?, at: point(&n["at"])?, layer, text: text(n, "text"), target: text(n, "target") })
            })?,
            raw,
        })
    }
    /// For a board that has none yet.
    pub fn empty(board: &str) -> Self {
        let mut raw = json!({ "board": board, "format": FORMAT, "revision": 0 });
        for key in ["layers", "groups", "corridors", "planes", "splits", "notes", "constraints", "history"] {
            raw[key] = json!([]);
        }
        Self { raw, ..Self::default() }
    }
    pub fn revision(&self) -> u64 {
        self.raw["revision"].as_u64().unwrap_or(0)
    }
    pub fn is_empty(&self) -> bool {
        self.corridors.is_empty() && self.planes.is_empty() && self.splits.is_empty() && self.notes.is_empty()
    }
    pub fn group(&self, id: &str) -> Option<&Group> {
        self.groups.iter().find(|g| g.id == id)
    }
    /// The layer an item is on, if it has one.
    pub fn layer_of(&self, id: &str) -> Option<&str> {
        let corridors = self.corridors.iter().map(|c| (&c.id, &c.layer));
        let planes = self.planes.iter().map(|p| (&p.id, &p.layer));
        let splits = self.splits.iter().map(|s| (&s.id, &s.layer));
        let notes = self.notes.iter().filter(|n| !matches!(n.layer.as_str(), "" | "*")).map(|n| (&n.id, &n.layer));
        corridors.chain(planes).chain(splits).chain(notes).find(|i| i.0 == id).map(|i| i.1.as_str())
    }
    pub fn has(&self, id: &str) -> bool {
        self.layer_of(id).is_some() || self.notes.iter().any(|n| n.id == id)
    }
    /// The corners a picked item is reshaped by.
    pub fn corners(&self, id: &str) -> &[XY] {
        let corridor = self.corridors.iter().find(|c| c.id == id).map(|c| &c.path[..]);
        corridor.or_else(|| self.planes.iter().find(|p| p.id == id)?.outline.first().map(|o| &o[..])).unwrap_or_default()
    }
    /// The corner of `id` within `reach` of a place.
    pub fn corner(&self, id: &str, at: XY, reach: f64) -> Option<usize> {
        let far = |p: &XY| (p[0] - at[0]).hypot(p[1] - at[1]);
        let near = self.corners(id).iter().enumerate().min_by(|a, b| far(a.1).total_cmp(&far(b.1)))?;
        (far(near.1) <= reach).then_some(near.0)
    }
    /// Which corner a new one at `at` would come before, and how far the line is from there.
    pub fn between(&self, id: &str, at: XY) -> Option<(usize, f64)> {
        let c = self.corners(id);
        let closed = self.planes.iter().any(|p| p.id == id);
        let last = (closed && c.len() > 2).then(|| (c.len(), distance(at, c[c.len() - 1], c[0])));
        c.windows(2).enumerate().map(|(i, s)| (i + 1, distance(at, s[0], s[1]))).chain(last).min_by(|a, b| a.1.total_cmp(&b.1))
    }
    /// How long the shortest and the longest net of each group is likely to get: along its corridor,
    /// and straight to the nearest pad at both ends.
    pub fn lengths(&self, pads: &HashMap<(String, String), Vec<XY>>) -> HashMap<String, (f64, f64)> {
        let far = |a: XY, b: XY| (a[0] - b[0]).hypot(a[1] - b[1]);
        let mut out = HashMap::new();
        for c in self.corridors.iter().filter(|c| c.path.len() > 1) {
            let Some(group) = self.group(&c.group) else { continue };
            let along: f64 = c.path.windows(2).map(|s| far(s[0], s[1])).sum();
            let nearest = |parts: &[String], net: &String, end: XY| {
                let all = parts.iter().filter_map(|p| pads.get(&(p.clone(), net.clone()))).flatten();
                all.map(|p| far(*p, end)).min_by(f64::total_cmp).unwrap_or(0.)
            };
            for net in &group.nets {
                let long = along + nearest(&c.from, net, c.path[0]) + nearest(&c.to, net, c.path[c.path.len() - 1]);
                let (low, high) = out.entry(group.id.clone()).or_insert((long, long));
                (*low, *high) = (low.min(long), high.max(long));
            }
        }
        out
    }
    /// All parts that corridors go from or to.
    pub fn parts(&self) -> BTreeSet<String> {
        self.corridors.iter().flat_map(|c| c.from.iter().chain(&c.to)).cloned().collect()
    }
    /// RRGGBB, always the same one for a group or net without its own.
    pub fn corridor_color(&self, c: &Corridor) -> u32 {
        self.group(&c.group).and_then(|g| g.color).unwrap_or_else(|| pick(if c.group.is_empty() { &c.id } else { &c.group }))
    }
    pub fn bounds(&self, id: &str) -> Option<Rect> {
        let corridor = self.corridors.iter().find(|c| c.id == id).map(|c| (c.path.iter(), c.width * 0.5));
        let plane = || self.planes.iter().find(|p| p.id == id).and_then(|p| p.outline.first()).map(|o| (o.iter(), 0.));
        if let Some(n) = self.notes.iter().find(|n| n.id == id) {
            let [x, y] = n.at;
            return Some([x, y, x, y]);
        }
        let split = || self.splits.iter().find(|s| s.id == id).map(|s| (s.path.iter(), 0.));
        let (path, around) = corridor.or_else(plane).or_else(split)?;
        let area = path.fold(None, |a: Option<Rect>, &[x, y]| {
            let [l, t, r, b] = a.unwrap_or([x, y, x, y]);
            Some([l.min(x), t.min(y), r.max(x), b.max(y)])
        });
        area.map(|[l, t, r, b]| [l - around, t - around, r + around, b + around])
    }
    /// The topmost item of `layer` within `reach` mm: corridors, the last to route first, then planes.
    pub fn hit(&self, at: XY, layer: &str, reach: f64) -> Option<&str> {
        let mut corridors: Vec<_> = self.corridors.iter().filter(|c| c.layer == layer).collect();
        corridors.sort_by_key(|c| -c.order);
        let near = |c: &&&Corridor| c.path.windows(2).any(|s| distance(at, s[0], s[1]) <= c.width * 0.5 + reach);
        if let Some(c) = corridors.iter().find(near) {
            return Some(&c.id);
        }
        let mut planes: Vec<_> = self.planes.iter().filter(|p| p.layer == layer).collect();
        planes.sort_by_key(|p| -p.priority);
        planes.iter().find(|p| p.outline.iter().filter(|ring| inside(at, ring)).count() % 2 == 1).map(|p| p.id.as_str())
    }

    /// What will not work: corridors that cross each other or a split plane, nets that do not fit
    /// or are not on the board. `pitch` is the room one net needs.
    pub fn problems(&self, nets: &HashSet<String>, pitch: f64) -> Vec<Problem> {
        let mut out = vec![];
        let live: Vec<&Corridor> = self.corridors.iter().filter(|c| c.status != Status::Rejected).collect();
        for (i, a) in live.iter().enumerate() {
            for b in live[i + 1..].iter().filter(|b| b.layer == a.layer) {
                if let Some(at) = meet(&a.path, &b.path) {
                    let text = format!("{} crosses {} on {}", self.name(a), self.name(b), a.layer);
                    out.push(Problem { layer: a.layer.clone(), items: vec![a.id.clone(), b.id.clone()], text, at: Some(at) });
                }
            }
        }
        for c in &live {
            let count = self.group(&c.group).map_or(0, |g| g.nets.len());
            let room = count as f64 * pitch;
            if room > c.width * 1.02 && c.path.len() >= 2 {
                let text = format!("{}: {count} nets need about {room:.1} mm, the corridor is {:.1} mm", self.name(c), c.width);
                out.push(Problem { layer: c.layer.clone(), items: vec![c.id.clone()], text, at: Some(c.path[c.path.len() / 2]) });
            }
        }
        for s in &self.splits {
            for c in &live {
                if let Some(at) = meet(&c.path, &s.path) {
                    let text = format!("{} crosses the plane split {} on {}", self.name(c), s.id, s.layer);
                    out.push(Problem { layer: c.layer.clone(), items: vec![c.id.clone(), s.id.clone()], text, at: Some(at) });
                }
            }
        }
        for g in &self.groups {
            let missing: Vec<&str> = g.nets.iter().filter(|n| !nets.contains(*n)).map(String::as_str).collect();
            if let Some(first) = missing.first().map(|n| crate::engine::net_shown(n)) {
                let more = if missing.len() > 1 { ", ..." } else { "" };
                let text = format!("{}: {} of its nets not on the board ({first}{more})", g.name, missing.len());
                out.push(Problem { layer: String::new(), items: vec![g.id.clone()], text, at: None });
            }
        }
        out
    }
    /// Whether an item is as it is in `other`.
    fn same(&self, other: &Self, id: &str) -> bool {
        fn of<'a, T: PartialEq>(list: &'a [T], id: &str, name: fn(&T) -> &str) -> Option<&'a T> {
            list.iter().find(|i| name(i) == id)
        }
        self.has(id)
            && of(&self.corridors, id, |c| &c.id) == of(&other.corridors, id, |c| &c.id)
            && of(&self.planes, id, |p| &p.id) == of(&other.planes, id, |p| &p.id)
            && of(&self.notes, id, |n| &n.id) == of(&other.notes, id, |n| &n.id)
    }
    pub fn name<'a>(&'a self, c: &'a Corridor) -> &'a str {
        self.group(&c.group).map_or(&c.id, |g| &g.name)
    }
}

/// Which problems are an item's own, by its ID and its group's.
pub fn problems_of<'a, 'b>(problems: &'a [Problem], ids: &'b [&'b str]) -> impl Iterator<Item = &'a Problem> + use<'a, 'b> {
    problems.iter().filter(move |p| p.items.iter().any(|i| ids.contains(&i.as_str())))
}

pub fn pick(key: &str) -> u32 {
    const PALETTE: [u32; 10] = [0xe8a33d, 0xd9534f, 0x3b7ddd, 0x2bb3a3, 0x9aa3a3, 0x9b6bd3, 0x6dbf4b, 0xe36fa7, 0xc0583a, 0x5a8fd0];
    PALETTE[key.bytes().fold(7usize, |h, b| h.wrapping_mul(31).wrapping_add(b.into())) % PALETTE.len()]
}

fn distance([x, y]: XY, [a, b]: XY, [c, d]: XY) -> f64 {
    let (u, v) = (c - a, d - b);
    let long = u * u + v * v;
    let t = if long > 0. { (((x - a) * u + (y - b) * v) / long).clamp(0., 1.) } else { 0. };
    (x - a - t * u).hypot(y - b - t * v)
}
fn inside([x, y]: XY, ring: &[XY]) -> bool {
    let mut within = false;
    let mut last = ring.len().wrapping_sub(1);
    for i in 0..ring.len() {
        let ([a, b], [c, d]) = (ring[i], ring[last]);
        if (b > y) != (d > y) && x < (c - a) * (y - b) / (d - b) + a {
            within = !within;
        }
        last = i;
    }
    within
}
/// Where two lines first meet.
fn meet(a: &[XY], b: &[XY]) -> Option<XY> {
    let turn = |[x, y]: XY, [z, w]: XY| x * w - y * z;
    a.windows(2).flat_map(|s| b.windows(2).map(move |t| (s, t))).find_map(|(s, t)| {
        let r = [s[1][0] - s[0][0], s[1][1] - s[0][1]];
        let q = [t[1][0] - t[0][0], t[1][1] - t[0][1]];
        let gap = [t[0][0] - s[0][0], t[0][1] - s[0][1]];
        let d = turn(r, q);
        if d.abs() < 1e-12 {
            return None;
        }
        let (u, v) = (turn(gap, q) / d, turn(gap, r) / d);
        ((0. ..=1.).contains(&u) && (0. ..=1.).contains(&v)).then(|| [s[0][0] + u * r[0], s[0][1] + u * r[1]])
    })
}

/// What the person starts with the plan and the board, or ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Run {
    Route,
    Check,
    Stop,
}
/// What the board's own connections and rules say about the nets of a group.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Found {
    pub ok: bool,
    /// Nets with a connection missing.
    pub open: i64,
    pub errors: i64,
    /// The shortest and the longest net, in mm.
    pub low: f64,
    pub high: f64,
}
/// What of a plan is compared with the board: its groups, and the ID, net, layer and outline of the planes that were poured.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Subject {
    groups: Vec<Group>,
    planes: Vec<(String, String, String, Vec<Vec<XY>>)>,
}
/// A plan compared with the board, as both were then.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Checked {
    pub board: PathBuf,
    pub revision: u64,
    pub about: Subject,
    pub found: HashMap<String, Found>,
    /// Why a plane that was poured could not be confirmed.
    pub planes: HashMap<String, &'static str>,
}
impl Plan {
    pub fn subject(&self) -> Subject {
        let planes = self.planes.iter().filter(|p| p.status.done());
        Subject { groups: self.groups.clone(), planes: planes.map(|p| (p.id.clone(), p.net.clone(), p.layer.clone(), p.outline.clone())).collect() }
    }

    /// Of these the ones to route, or all that is approved when none is picked. The first are
    /// those that were routed before or failed, and need a new start.
    pub fn to_route(&self, picked: &BTreeSet<String>) -> Result<(BTreeSet<String>, Vec<String>), String> {
        self.to_route_on(picked, |plane| plane.status.done())
    }

    /// The plan file outlives Undo on the board. A person may pick a completed
    /// plane to pour again only when its zone is absent from the live document.
    pub(crate) fn to_route_on(&self, picked: &BTreeSet<String>, present: impl Fn(&Plane) -> bool) -> Result<(BTreeSet<String>, Vec<String>), String> {
        let mut anew = BTreeSet::new();
        let mut ids = vec![];
        let mut existing = false;
        let corridors = self.corridors.iter().map(|c| (&c.id, c.status, None));
        let planes = self.planes.iter().map(|p| (&p.id, p.status, Some(p)));
        for (id, status, plane) in corridors.chain(planes) {
            if !picked.is_empty() && !picked.contains(id) { continue }
            let retry = !picked.is_empty() && (status == Status::Failed || status.done());
            if !retry && !matches!(status, Status::Approved | Status::Routing) { continue }
            if plane.is_some_and(&present) {
                existing = true;
                continue;
            }
            if retry { anew.insert(id.clone()); }
            ids.push(id.clone());
        }
        if ids.is_empty() {
            if existing { return Err("The plane already has a zone on the board".into()) }
            return Err(if picked.is_empty() { "Nothing in the plan is approved yet. Approve what is to be routed" } else { "Approve what you picked first. Only that is routed" }.into());
        }
        Ok((anew, ids))
    }
}

/// What the person decides about a plan.
#[derive(Clone, Debug, PartialEq)]
pub enum Decision {
    Approve(BTreeSet<String>),
    Reject(BTreeSet<String>),
    /// Agents may no longer change these, or again.
    Lock(BTreeSet<String>),
    ApproveLayer(String),
    RejectLayer(String),
    /// These were routed or failed, and are to be routed once more.
    Again(BTreeSet<String>),
    /// Nothing that is not routed yet stays approved, and the agent plans anew.
    Replan,
    Shape(Change),
}

impl Plan {
    /// The plan after the person decided. Nothing else in the file changes.
    pub fn decide(&self, decision: &Decision) -> Result<Self, String> {
        let mut raw = self.raw.clone();
        let (op, items): (&str, Vec<String>) = match decision {
            Decision::Approve(ids) => {
                each(&mut raw, ids, |v, s| if s.open() { v["status"] = json!("approved") });
                ids.iter().for_each(|id| forget(&mut raw, "rejected", id));
                ("approve", ids.iter().cloned().collect())
            }
            Decision::Reject(ids) => {
                each(&mut raw, ids, |v, _| v["status"] = json!("rejected"));
                for id in ids {
                    constrain(&mut raw, "rejected", id, &format!("the person rejected {id}: propose something else"));
                }
                ("reject", ids.iter().cloned().collect())
            }
            Decision::Lock(ids) => {
                let mut kept = vec![];
                each(&mut raw, ids, |v, _| {
                    let on = !v["locked"].as_bool().unwrap_or(false);
                    v["locked"] = json!(on);
                    kept.push((text(v, "id"), on));
                });
                for (id, on) in kept {
                    if on {
                        constrain(&mut raw, "keep", &id, &format!("the person locked {id}: do not change it"));
                    } else {
                        forget(&mut raw, "keep", &id);
                    }
                }
                ("lock", ids.iter().cloned().collect())
            }
            Decision::ApproveLayer(layer) | Decision::RejectLayer(layer) => {
                let yes = matches!(decision, Decision::ApproveLayer(_));
                let word = if yes { "approved" } else { "rejected" };
                match array(&mut raw, "layers").iter_mut().find(|l| l["layer"] == layer.as_str()) {
                    Some(l) => l["status"] = json!(word),
                    None => array(&mut raw, "layers").push(json!({ "layer": layer, "note": "", "role": "signal", "status": word })),
                }
                let on = |p: &str| p == layer;
                let ids = self.corridors.iter().filter(|c| on(&c.layer)).map(|c| c.id.clone());
                let ids: BTreeSet<String> = ids.chain(self.planes.iter().filter(|p| on(&p.layer)).map(|p| p.id.clone())).collect();
                each(&mut raw, &ids, |v, s| if s.open() { v["status"] = json!(word) });
                if yes {
                    ids.iter().chain([layer]).for_each(|id| forget(&mut raw, "rejected", id));
                } else {
                    constrain(&mut raw, "rejected", layer, &format!("the person rejected the plan for {layer}: re-plan it"));
                }
                (if yes { "approve_layer" } else { "reject_layer" }, vec![layer.clone()])
            }
            Decision::Again(ids) => {
                each(&mut raw, ids, |v, _| v["status"] = json!("approved"));
                ("approve", ids.iter().cloned().collect())
            }
            Decision::Replan => {
                for key in ["corridors", "planes", "layers"] {
                    for v in array(&mut raw, key) {
                        if v["status"] == "approved" || v["status"] == "routing" {
                            v["status"] = json!("proposed");
                        }
                    }
                }
                constrain(&mut raw, "replan", "", "the person asked for a new plan: keep every person edit, lock and note");
                ("replan", vec![])
            }
            Decision::Shape(change) => change.apply(self, &mut raw)?,
        };
        signed(&mut raw, self.revision() + 1, op, &items);
        // Through the reader again, so that what is shown is what the file says.
        Self::parse(&raw.to_string())
    }
    /// As it was in `before`, as a new revision: what has happened stays in the history.
    fn back_to(&self, before: &Self, op: &str) -> Result<Self, String> {
        let mut raw = before.raw.clone();
        raw["history"] = self.raw["history"].clone();
        signed(&mut raw, self.revision() + 1, op, &[]);
        Self::parse(&raw.to_string())
    }
    fn write(&self) -> Result<String, String> {
        // In KiCad's order, so that its next save changes nothing but what it means to.
        let mut raw = self.raw.clone();
        raw.sort_all_objects();
        serde_json::to_string_pretty(&raw).map(|s| s + "\n").map_err(|e| e.to_string())
    }
}
/// Every change the person makes is a revision of its own, and in the history.
fn signed(raw: &mut Value, revision: u64, op: &str, items: &[String]) {
    raw["revision"] = json!(revision);
    let history = array(raw, "history");
    history.push(json!({ "actor": "person", "at": now(), "items": items, "op": op, "revision": revision }));
    let over = history.len().saturating_sub(HISTORY);
    history.drain(..over);
}
fn array<'a>(raw: &'a mut Value, key: &str) -> &'a mut Vec<Value> {
    if !raw[key].is_array() {
        raw[key] = json!([]);
    }
    raw[key].as_array_mut().expect("just made one")
}
/// Corridors and planes are what can be decided on.
fn each(raw: &mut Value, ids: &BTreeSet<String>, mut change: impl FnMut(&mut Value, Status)) {
    for key in ["corridors", "planes"] {
        for v in array(raw, key).iter_mut().filter(|v| v["id"].as_str().is_some_and(|id| ids.contains(id))) {
            let status = Status::of(v).unwrap_or_default();
            change(v, status);
        }
    }
}
fn forget(raw: &mut Value, kind: &str, target: &str) {
    array(raw, "constraints").retain(|k| !(k["kind"] == kind && k["target"] == target && k["author"] == "person"));
}
/// The first ID with this letter that nothing in the plan has.
fn free(raw: &Value, letter: &str) -> String {
    let taken = |id: &str| {
        ["groups", "corridors", "planes", "splits", "notes", "constraints"]
            .iter()
            .any(|key| raw[key].as_array().is_some_and(|a| a.iter().any(|v| v["id"] == id)))
    };
    (1..).map(|n| format!("{letter}-{n}")).find(|id| !taken(id)).expect("some number is free")
}
/// What the agent's next plan has to respect. The newest of a kind replaces the one before.
fn constrain(raw: &mut Value, kind: &str, target: &str, why: &str) {
    forget(raw, kind, target);
    let id = free(raw, "k");
    array(raw, "constraints").push(json!({ "author": "person", "id": id, "kind": kind, "ref": "", "target": target, "text": why }));
}

fn now() -> String {
    stamp(SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs()))
}
/// Seconds since 1970 as `2026-11-11T21:04:00Z`.
fn stamp(secs: u64) -> String {
    let (days, rest) = (secs / 86400 + 719468, secs % 86400);
    let (era, day) = (days / 146097, days % 146097);
    let year = (day - day / 1460 + day / 36524 - day / 146096) / 365;
    let of_year = day - (365 * year + year / 4 - year / 100);
    let m = (5 * of_year + 2) / 153;
    let (d, month) = (of_year - (153 * m + 2) / 5 + 1, if m < 10 { m + 3 } else { m - 9 });
    let year = era * 400 + year + u64::from(month <= 2);
    format!("{year:04}-{month:02}-{d:02}T{:02}:{:02}:{:02}Z", rest / 3600, rest / 60 % 60, rest % 60)
}

/// The plan file of an open board, read again whenever it changes on disk.
#[derive(Debug, Default)]
pub struct PlanFile {
    path: PathBuf,
    seen: Option<(SystemTime, u64)>,
    looked: bool,
    pub plan: Option<Plan>,
    /// Why there is a file but no plan. Such a file is never written.
    pub error: Option<String>,
    /// The plans before the person's last changes, and those taken back. They end where somebody
    /// else has changed the plan.
    undo: Vec<Plan>,
    redo: Vec<Plan>,
}
impl PlanFile {
    pub fn beside(board: &Path) -> Self {
        Self { path: board.with_extension("kicad_plan"), ..Self::default() }
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    fn on_disk(&self) -> Option<(SystemTime, u64)> {
        let meta = std::fs::metadata(&self.path).ok()?;
        Some((meta.modified().ok()?, meta.len()))
    }
    /// Reads the file if it is not the one last read. True when the plan or the error changed.
    pub fn refresh(&mut self) -> bool {
        let now = self.on_disk();
        if self.looked && now == self.seen {
            return false;
        }
        (self.looked, self.seen) = (true, now);
        let before = (self.plan.take(), self.error.take());
        match read(&self.path) {
            Ok(plan) => self.plan = plan,
            Err(e) => self.error = Some(e),
        }
        let changed = before != (self.plan.clone(), self.error.clone());
        if changed {
            self.undo.clear();
            self.redo.clear();
        }
        changed
    }
    /// Writes the person's decision about the plan they see. If the file has changed since, nothing
    /// is approved: they have not looked at it. Moving or drawing goes on as long as what it is
    /// about is still the same.
    pub fn decide(&mut self, decision: &Decision) -> Result<(), String> {
        let shown = self.plan.clone();
        if shown.is_none() && !matches!(decision, Decision::Shape(_)) {
            return Err("This board has no routing plan".into());
        }
        if read(&self.path)? != shown {
            self.looked = false;
            self.refresh();
            let still = match (decision, &self.plan, &shown) {
                (Decision::Shape(change), Some(now), Some(shown)) => change.alone().is_some_and(|ids| ids.iter().all(|id| now.same(shown, id))),
                _ => false,
            };
            if !still {
                return Err("The plan has just changed. Look at it again, then decide".into());
            }
        }
        let before = self.plan.clone().unwrap_or_else(|| self.blank());
        self.write(before.decide(decision)?)?;
        self.undo.push(before);
        self.redo.clear();
        Ok(())
    }
    pub fn blank(&self) -> Plan {
        Plan::empty(&self.path.with_extension("kicad_pcb").file_name().unwrap_or_default().to_string_lossy())
    }
    /// Whether a change can be taken back, and one made again.
    pub fn steps(&self) -> (bool, bool) {
        (!self.undo.is_empty(), !self.redo.is_empty())
    }
    /// Takes back the person's last change of the plan, or makes it again.
    pub fn step(&mut self, again: bool) -> Result<(), String> {
        let shown = self.plan.clone().ok_or("This board has no routing plan")?;
        if read(&self.path)?.as_ref() != Some(&shown) {
            self.looked = false;
            self.refresh();
            return Err("Somebody else has just changed the plan, so your changes before that stay".into());
        }
        let from = if again { &self.redo } else { &self.undo };
        let to = from.last().ok_or(if again { "Nothing to redo in the plan" } else { "Nothing to undo in the plan" })?;
        self.write(shown.back_to(to, if again { "redo" } else { "undo" })?)?;
        let (from, to) = if again { (&mut self.redo, &mut self.undo) } else { (&mut self.undo, &mut self.redo) };
        from.pop();
        to.push(shown);
        Ok(())
    }
    fn write(&mut self, next: Plan) -> Result<(), String> {
        crate::engine::persist(&self.path, next.write()?.as_bytes())
            .map_err(|e| format!("Cannot save {}: {e}", self.path.display()))?;
        self.seen = self.on_disk();
        self.plan = Some(next);
        Ok(())
    }
}
fn read(path: &Path) -> Result<Option<Plan>, String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    match std::fs::read_to_string(path) {
        Ok(source) => Plan::parse(&source).map(Some).map_err(|e| format!("Cannot read the routing plan {name}: {e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("Cannot read the routing plan {name}: {e}")),
    }
}

/// A corridor or plane while it is being drawn.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    pub plane: bool,
    /// Its corners, the last one under the mouse.
    pub path: Vec<XY>,
}
/// What of the board the plan is shown with.
#[derive(Clone, Debug, Default)]
pub struct Board {
    pub outline: Vec<crate::canvas::Shape>,
    pub bounds: Option<Rect>,
    /// The copper layers, from the front.
    pub stack: Vec<String>,
    /// The pads of the parts in the plan, by reference and net.
    pub pads: HashMap<(String, String), Vec<XY>>,
}
/// A plan as it is on the canvas.
#[derive(Clone, Debug, Default)]
pub struct View {
    pub plan: Plan,
    pub board: std::sync::Arc<Board>,
    /// The likely length of each group's shortest and longest net.
    pub lengths: HashMap<String, (f64, f64)>,
    pub problems: Vec<Problem>,
    /// The layer whose items are shown.
    pub layer: String,
    pub selected: BTreeSet<String>,
    /// The corner of a picked item that Delete would remove.
    pub corner: Option<(String, usize)>,
    pub draft: Option<Draft>,
    /// The board steps back behind the plan, into this colour (RRGGBB).
    pub alone: bool,
    pub backdrop: u32,
    /// Whether a change can be taken back, and one made again.
    pub steps: (bool, bool),
}
impl View {
    /// Groups done and all of them, on each layer.
    pub fn progress(&self) -> HashMap<&str, (usize, usize)> {
        let mut out: HashMap<&str, (usize, usize)> = HashMap::new();
        for c in &self.plan.corridors {
            let row = out.entry(&c.layer).or_default();
            row.0 += usize::from(c.status.done());
            row.1 += 1;
        }
        out
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// As KiCad writes it, and something this editor does not know.
    pub(crate) const SAMPLE: &str = r##"{
      "format": 1, "revision": 17, "board": "keep.kicad_pcb", "later": {"x": [1, 2.50]},
      "layers": [{"layer": "F.Cu", "role": "signal", "status": "proposed", "note": ""}, {"layer": "In4.Cu", "role": "power", "status": "approved", "note": "hm"}],
      "groups": [{"id": "g-1", "name": "DDR", "color": "#e8a33d", "nets": ["/DQ0", "/DQ1"], "diff_pairs": [["/P", "/N"]], "netclass": "", "max_skew": 0.5, "max_length": 0, "status": "proposed", "locked": false}],
      "corridors": [
        {"id": "c-1", "group": "g-1", "layer": "F.Cu", "order": 1, "path": [[0, 0], [10, 0], [10, 10]], "width": 2.4, "from": ["U2"], "to": ["U7"], "vias": [[10, 10]], "escapes": [{"at": [0, 0], "ref": "U2"}], "status": "proposed", "locked": false, "author": "agent:t1", "notes": []},
        {"id": "c-2", "group": "", "layer": "F.Cu", "order": 2, "path": [[5, -5], [5, 5]], "width": 0.5, "from": [], "to": [], "vias": [], "escapes": [], "status": "routed", "locked": true, "author": "agent:t1", "notes": [], "progress": {"routed": 3, "total": 4, "failed": 0}}],
      "planes": [{"id": "p-1", "net": "+1V8", "layer": "In4.Cu", "color": "", "outline": [[[0, 0], [20, 0], [20, 20], [0, 20]]], "priority": 2, "reference": "In3.Cu", "status": "approved", "locked": true, "edited": false, "author": "agent:t1"}],
      "splits": [{"id": "s-1", "layer": "In4.Cu", "path": [[8, -5], [8, 5]], "gap": 0.3}],
      "notes": [{"id": "n-1", "at": [1, 1], "layer": "*", "text": "keep away from U2", "author": "person", "target": "c-1"}],
      "constraints": [], "history": []}"##;

    pub(crate) fn ids(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn only_what_is_approved_is_routed() {
        let plan = Plan::parse(SAMPLE).unwrap();
        let ids = |ids: &[&str]| ids.iter().map(|s| s.to_string()).collect::<BTreeSet<_>>();
        // c-1 is proposed, c-2 routed and the plane approved.
        assert_eq!(plan.to_route(&ids(&[])).unwrap(), (ids(&[]), vec!["p-1".to_string()]));
        assert!(plan.to_route(&ids(&["c-1"])).unwrap_err().starts_with("Approve what you picked"));
        let (anew, now) = plan.to_route(&ids(&["c-1", "c-2"])).unwrap();
        assert_eq!((&anew, now), (&ids(&["c-2"]), vec!["c-2".to_string()]));
        let plan = plan.decide(&Decision::Again(anew)).unwrap();
        assert_eq!((plan.corridors[0].status, plan.corridors[1].status), (Status::Proposed, Status::Approved));
    }

    #[test]
    fn only_a_picked_missing_plane_is_poured_again() {
        let picked = ids(&["p-1"]);
        for status in ["routed", "verified"] {
            let plan = Plan::parse(&SAMPLE.replace(r#""approved""#, &format!(r#""{status}""#))).unwrap();
            assert!(plan.to_route_on(&ids(&[]), |_| false).is_err());
            assert!(plan.to_route_on(&picked, |_| true).unwrap_err().contains("already"));
            let (again, route) = plan.to_route_on(&picked, |_| false).unwrap();
            assert_eq!(again, picked);
            assert_eq!(route, ["p-1"]);
            let approved = plan.decide(&Decision::Again(again)).unwrap();
            assert_eq!(approved.planes[0].status, Status::Approved);
            assert!(approved.to_route_on(&picked, |_| true).is_err());
            assert_eq!(plan.to_route_on(&ids(&["c-2", "p-1"]), |_| true).unwrap().1, ["c-2"]);
        }
    }

    #[test]
    fn a_decision_changes_only_what_was_decided() {
        let plan = Plan::parse(SAMPLE).unwrap();
        let next = plan.decide(&Decision::Approve(ids(&["c-1", "c-2"]))).unwrap();
        assert_eq!(next.corridors.iter().map(|c| c.status).collect::<Vec<_>>(), [Status::Approved, Status::Routed]);
        let (mut a, mut b) = (plan.raw.clone(), next.raw.clone());
        assert_eq!((b["revision"].as_u64(), &b["history"][0]["actor"], &b["history"][0]["op"]), (Some(18), &json!("person"), &json!("approve")));
        for v in [&mut a, &mut b] {
            v["corridors"][0]["status"] = Value::Null;
            v["revision"] = Value::Null;
            v["history"] = Value::Null;
        }
        assert_eq!(a, b);
    }

    #[test]
    fn a_layer_is_judged_with_its_items_but_not_its_copper() {
        let plan = Plan::parse(SAMPLE).unwrap().decide(&Decision::RejectLayer("F.Cu".into())).unwrap();
        assert_eq!(plan.layers[0].status, Status::Rejected);
        assert_eq!(plan.corridors.iter().map(|c| c.status).collect::<Vec<_>>(), [Status::Rejected, Status::Routed]);
        assert_eq!(plan.raw["constraints"][0]["target"], "F.Cu");
        let plan = plan.decide(&Decision::ApproveLayer("F.Cu".into())).unwrap();
        assert_eq!((plan.corridors[0].status, plan.raw["constraints"].as_array().unwrap().len()), (Status::Approved, 0));
        let plan = plan.decide(&Decision::Replan).unwrap();
        assert_eq!((plan.corridors[0].status, plan.planes[0].status, plan.corridors[1].status), (Status::Proposed, Status::Proposed, Status::Routed));
    }

    #[test]
    fn a_lock_goes_on_and_off_with_its_constraint() {
        let on = Plan::parse(SAMPLE).unwrap().decide(&Decision::Lock(ids(&["c-1"]))).unwrap();
        assert!(on.corridors[0].locked && on.raw["constraints"][0]["kind"] == "keep");
        let off = on.decide(&Decision::Lock(ids(&["c-1"]))).unwrap();
        assert!(!off.corridors[0].locked && off.raw["constraints"].as_array().unwrap().is_empty());
    }

    #[test]
    fn problems_name_crossings_room_splits_and_missing_nets() {
        let plan = Plan::parse(SAMPLE).unwrap();
        let nets = HashSet::from(["/DQ0".to_string()]);
        let found: Vec<String> = plan.problems(&nets, 0.4).into_iter().map(|p| p.text).collect();
        assert_eq!(found, ["DDR crosses c-2 on F.Cu", "DDR crosses the plane split s-1 on In4.Cu", "DDR: 1 of its nets not on the board (/DQ1)"]);
        let tight = plan.problems(&nets, 1.5);
        assert!(tight.iter().any(|p| p.text == "DDR: 2 nets need about 3.0 mm, the corridor is 2.4 mm"));
        assert_eq!(plan.problems(&nets, 0.4)[0].at, Some([5., 0.]));
    }

    #[test]
    fn a_click_finds_the_last_corridor_to_route_then_a_plane() {
        let plan = Plan::parse(SAMPLE).unwrap();
        assert_eq!(plan.hit([5., 0.], "F.Cu", 0.1), Some("c-2"));
        assert_eq!(plan.hit([2., 1.], "F.Cu", 0.1), Some("c-1"));
        assert_eq!(plan.hit([2., 5.], "F.Cu", 0.1), None);
        assert_eq!(plan.hit([2., 5.], "In4.Cu", 0.1), Some("p-1"));
    }

    #[test]
    fn a_plan_that_changed_or_cannot_be_read_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let board = dir.path().join("keep.kicad_pcb");
        let mut file = PlanFile::beside(&board);
        assert!(!file.refresh() && file.plan.is_none() && file.error.is_none());
        std::fs::write(file.path(), SAMPLE).unwrap();
        assert!(file.refresh() && !file.refresh());
        let approve = Decision::Approve(ids(&["c-1"]));
        file.decide(&approve).unwrap();
        let mine = std::fs::read_to_string(file.path()).unwrap();
        assert!(mine.ends_with("}\n") && !file.refresh());
        assert_eq!(Plan::parse(&mine).unwrap(), *file.plan.as_ref().unwrap());

        let theirs = mine.replace("2.4", "9.5");
        std::fs::write(file.path(), &theirs).unwrap();
        assert!(file.decide(&approve).is_err());
        assert_eq!((std::fs::read_to_string(file.path()).unwrap(), file.plan.as_ref().unwrap().corridors[0].width), (theirs, 9.5));

        for bad in ["{", r#"{"version":1,"items":[]}"#, r#"{"format":2}"#, r#"{"format":1,"corridors":[{"id":"c"}]}"#] {
            std::fs::write(file.path(), bad).unwrap();
            file.looked = false;
            assert!(file.refresh() && file.error.is_some() && file.decide(&approve).is_err(), "{bad}");
            assert_eq!(std::fs::read_to_string(file.path()).unwrap(), bad);
        }
    }

    #[test]
    fn a_bus_is_as_long_as_its_corridor_and_the_way_to_the_pads() {
        let plan = Plan::parse(SAMPLE).unwrap();
        let pad = |part: &str, net: &str, at: &[XY]| ((part.to_string(), net.to_string()), at.to_vec());
        // From U2 at [0, 0] to U7 at [10, 10], 20 mm along the corridor.
        let pads = HashMap::from([pad("U2", "/DQ0", &[[-9., 0.], [-1., 0.]]), pad("U7", "/DQ0", &[[10., 13.]]), pad("U7", "/DQ1", &[[10., 10.5]]), pad("U9", "/DQ1", &[[0., 0.]])]);
        assert_eq!(plan.lengths(&pads), HashMap::from([("g-1".into(), (20.5, 24.))]));
        assert_eq!((plan.groups[0].max_skew, plan.groups[0].max_length), (0.5, 0.));
    }

    #[test]
    fn changes_are_undone_until_somebody_else_writes() {
        let dir = tempfile::tempdir().unwrap();
        let mut file = PlanFile::beside(&dir.path().join("keep.kicad_pcb"));
        file.refresh();
        assert!(file.decide(&Decision::Replan).is_err());
        // The first thing drawn makes the plan.
        let plane = Change::Plane { layer: "F.Cu".into(), outline: vec![[0., 0.], [9., 0.], [9., 9.]], net: "GND".into() };
        file.decide(&Decision::Shape(plane)).unwrap();
        assert_eq!(file.plan.as_ref().unwrap().raw["board"], "keep.kicad_pcb");
        let written = std::fs::read_to_string(file.path()).unwrap();
        let keys: Vec<&str> = written.lines().filter(|l| l.starts_with("  \"")).collect();
        assert!(keys.len() == 11 && keys.is_sorted(), "{keys:?}");
        let drag = |x: f64| Decision::Shape(Change::Move { ids: ids(&["p-1"]), by: [x, 0.] });
        let x = |f: &PlanFile| f.plan.as_ref().unwrap().planes.first().map(|p| p.outline[0][0][0]);
        file.decide(&drag(1.)).unwrap();
        file.step(false).unwrap();
        assert_eq!(x(&file), Some(0.));
        file.step(false).unwrap();
        assert!(x(&file).is_none() && file.step(false).is_err());
        file.step(true).unwrap();
        file.step(true).unwrap();
        assert!(x(&file) == Some(1.) && file.step(true).is_err());
        let plan = file.plan.as_ref().unwrap();
        let history: Vec<_> = plan.raw["history"].as_array().unwrap().iter().map(|h| h["op"].as_str().unwrap()).collect();
        assert_eq!((history, plan.revision()), (vec!["add", "move", "undo", "undo", "redo", "redo"], 6));

        // An agent changes something else: the drag still holds. What it drags has changed: it does not.
        let write = |f: &PlanFile, from: &str, to: &str| {
            let s = std::fs::read_to_string(f.path()).unwrap();
            assert!(s.contains(from));
            std::fs::write(f.path(), s.replace(from, to)).unwrap();
        };
        write(&file, "\"groups\": []", "\"groups\": [{\"id\": \"g-9\"}]");
        file.decide(&drag(1.)).unwrap();
        assert!(x(&file) == Some(2.) && file.plan.as_ref().unwrap().groups.len() == 1);
        write(&file, "\"GND\"", "\"+3V3\"");
        assert!(file.step(false).is_err() && file.decide(&drag(1.)).is_ok());
        write(&file, "\"+3V3\"", "\"GND\"");
        assert!(file.decide(&drag(1.)).unwrap_err().contains("just changed"));
        assert!(x(&file) == Some(3.) && file.steps() == (false, false));
    }

    #[test]
    fn times_are_in_utc() {
        assert_eq!(stamp(0), "1970-01-01T00:00:00Z");
        assert_eq!(stamp(1_709_210_096), "2024-02-29T12:34:56Z");
        assert_eq!(stamp(1_798_761_599), "2026-12-31T23:59:59Z");
    }
}
