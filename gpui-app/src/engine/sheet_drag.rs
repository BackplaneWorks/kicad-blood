//! Moving things on a sheet with everything that is joined to them, by the rules of KiCad's
//! `SCH_MOVE_TOOL::getConnectedDragItems`: wires stretch, labels and entries ride along with their
//! wire, no-connects with their pin, and where two things touched a wire comes between them.
use super::board_edits::{Batch, shift};
use super::*;
use crate::editors::rotation::Twist;
use crate::editors::sexpr::Sexpr;
use std::collections::HashSet;

#[path = "sheet_paths.rs"]
mod sheet_paths;
use sheet_paths::{Around, Laid};

pub(super) fn same(a: XY, b: XY) -> bool {
    (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-5
}
fn on(p: XY, l: [XY; 2]) -> bool {
    within(p, l, 1e-5)
}
/// Whether a label is on this line. Beside a slanted one it is up to a step of the sheet off, which KiCad allows
/// as well; the rest is what single precision loses.
fn labels(p: XY, l: [XY; 2]) -> bool {
    within(p, l, 1.3e-4)
}
fn within(p: XY, [a, b]: [XY; 2], slack: f64) -> bool {
    let (v, w) = ([b[0] - a[0], b[1] - a[1]], [p[0] - a[0], p[1] - a[1]]);
    let long = v[0].hypot(v[1]);
    let along = v[0] * w[0] + v[1] * w[1];
    long > 0. && ((v[0] * w[1] - v[1] * w[0]) / long).abs() < slack && along > -slack * long && along < (long + slack) * long
}
fn between(p: XY, l: [XY; 2]) -> bool {
    on(p, l) && !l.iter().any(|q| same(p, *q))
}
pub(super) fn plus(p: XY, d: XY) -> XY {
    [p[0] + d[0], p[1] + d[1]]
}
/// Where what is dragged goes: turned or mirrored in the hand, and then away by `delta`.
#[derive(Clone, Copy, Debug, Default)]
pub struct Swing {
    pub twist: Option<Twist>,
    pub delta: XY,
}
impl From<XY> for Swing {
    fn from(delta: XY) -> Self {
        Self { twist: None, delta }
    }
}
impl Swing {
    pub(super) fn to(&self, p: XY) -> XY {
        let Some(t) = self.twist else { return plus(p, self.delta) };
        plus(t.point(p), self.delta).map(|v| (v * 1e6).round() / 1e6)
    }
    /// How far this point goes.
    pub(super) fn by(&self, p: XY) -> XY {
        if self.twist.is_none() {
            return self.delta;
        }
        let to = self.to(p);
        [to[0] - p[0], to[1] - p[1]]
    }
}
/// The point of `path` that is closest to `p`.
fn nearest(path: &[XY], p: XY) -> XY {
    let spot = |a: XY, b: XY| {
        let v = [b[0] - a[0], b[1] - a[1]];
        let long = v[0] * v[0] + v[1] * v[1];
        let t = if long > 0. { (((p[0] - a[0]) * v[0] + (p[1] - a[1]) * v[1]) / long).clamp(0., 1.) } else { 0. };
        [a[0] + v[0] * t, a[1] + v[1] * t]
    };
    let far = |q: &XY| (q[0] - p[0]).hypot(q[1] - p[1]);
    path.windows(2).map(|w| spot(w[0], w[1])).min_by(|a, b| far(a).total_cmp(&far(b))).unwrap_or(path[0])
}

/// What one thing on the sheet can be joined by.
#[derive(Clone, Debug)]
pub(super) enum Part {
    /// True for a sheet's, which can also have a bus on it.
    Pin(XY, bool),
    Line { ends: [XY; 2], bus: bool },
    Label(XY, bool),
    Dot(XY),
    Cross(XY),
    Entry([XY; 2]),
}

#[derive(Clone, Debug, PartialEq)]
struct Pull {
    id: u64,
    bus: bool,
    /// This end stays.
    far: XY,
    near: XY,
    /// The line around the corner, where nothing else is at the end that stays.
    corner: Option<u64>,
}
/// A new wire from something that stays.
#[derive(Clone, Debug, PartialEq)]
struct Stub {
    at: XY,
    bus: bool,
    /// The way it sets off, where the wire that moves tells.
    upright: Option<bool>,
    /// Lines there that stay. The new wire is left out where it would lie on one.
    still: Vec<[XY; 2]>,
}
/// What comes along with a selection that is dragged.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pulled {
    /// These move as a whole, the selection among them.
    pub ids: Vec<u64>,
    lines: Vec<Pull>,
    stubs: Vec<Stub>,
    /// Labels on lines that are pulled at one end, and which line.
    labels: Vec<(u64, XY, usize)>,
    /// What else there is, first what stays and then what moves.
    stay: Around,
    ride: Around,
    /// Pins of sheets, which go along the edges of theirs and not as they are pulled.
    pub pins: Option<Box<sheet_pin_slide::Sliders>>,
}

impl Pull {
    fn flat(&self) -> bool {
        (self.far[0] - self.near[0]).abs() >= (self.far[1] - self.near[1]).abs()
    }
    /// Where something on this line goes when the line comes to run along `path`, to a spot that is
    /// `free` where there is one.
    fn follow(&self, path: &[XY], p: XY, delta: XY, free: impl Fn(XY) -> bool) -> XY {
        if same(p, self.near) || path.len() < 2 {
            return plus(self.near, delta);
        }
        let spots = [p, plus(p, [delta[0], 0.]), plus(p, [0., delta[1]]), plus(p, delta)];
        let closest = nearest(path, p);
        let mut all: Vec<XY> = spots.into_iter().filter(|q| path.windows(2).any(|w| on(*q, [w[0], w[1]]))).chain([closest]).collect();
        let first = all[0];
        let mut along: Vec<XY> = path.windows(2).flat_map(|w| sheet_paths::steps(w[0], w[1])).collect();
        along.sort_by(|a, b| [a, b].map(|q| (q[0] - first[0]).hypot(q[1] - first[1])).into_iter().reduce(|a, b| a - b).unwrap_or(0.).total_cmp(&0.));
        all.extend(along);
        all.into_iter().find(|q| free(*q)).unwrap_or(first)
    }
}
impl Stub {
    fn legs(&self, path: &[XY]) -> Vec<[XY; 2]> {
        let new = |w: &[XY; 2]| !self.still.iter().any(|l| on(w[0], *l) && on(w[1], *l));
        path.windows(2).map(|w| [w[0], w[1]]).filter(new).collect()
    }
}
impl Pulled {
    /// Where a label on a stretched line goes. On a crossing it would join both lines.
    fn follow(&self, laid: &Laid, line: usize, at: XY, by: impl Into<Swing>) -> XY {
        let by = by.into();
        let others = laid.lines.iter().enumerate().filter(|(i, _)| *i != line).map(|(_, p)| p).chain(&laid.stubs);
        let mut lines: Vec<[XY; 2]> = others.flat_map(|p| p.windows(2)).map(|w| [w[0], w[1]]).collect();
        let stays = self.stay.lines.iter().filter(|(id, l)| !on(at, *l) && !laid.corners.iter().any(|c| c.0 == *id)).map(|l| l.1);
        lines.extend(stays.chain(self.ride.shifted(by).map(|l| l.1)).chain(laid.corners.iter().map(|c| c.2).filter(|l| !on(at, *l))));
        self.lines[line].follow(&laid.lines[line], at, by.by(self.lines[line].near), |q| !lines.iter().any(|l| on(q, *l)))
    }
    /// The wires that are stretched or new, and whether each is a bus.
    pub fn wires(&self, by: impl Into<Swing>) -> Vec<(bool, Vec<XY>)> {
        let by = by.into();
        if let Some(pins) = &self.pins {
            return pins.parts(by.delta).into_iter().flat_map(|(p, d)| p.wires(d)).collect();
        }
        let Laid { lines, stubs, corners } = self.lay(by);
        let stubs = self.stubs.iter().zip(&stubs).flat_map(|(s, path)| s.legs(path).into_iter().map(|l| (s.bus, l.to_vec())));
        self.lines.iter().map(|l| l.bus).zip(lines).chain(corners.into_iter().map(|c| (c.1, c.2.to_vec()))).chain(stubs).collect()
    }
}

impl Pulled {
    pub(super) fn of_pins(ids: &[u64], pins: sheet_pin_slide::Sliders) -> Self {
        Self { ids: ids.to_vec(), pins: Some(Box::new(pins)), ..Self::default() }
    }
    /// Everything that is changed when it is pulled, new wires aside.
    fn touched(&self) -> impl Iterator<Item = u64> + '_ {
        self.ids.iter().copied().chain(self.lines.iter().flat_map(|l| std::iter::once(l.id).chain(l.corner))).chain(self.labels.iter().map(|l| l.0))
    }
    pub(super) fn shares(&self, other: &Pulled) -> bool {
        self.touched().any(|id| other.touched().any(|o| o == id))
    }
}
/// Whether an end or a corner of one of these paths is on one of the others.
pub(super) fn meet(a: &[(bool, Vec<XY>)], b: &[(bool, Vec<XY>)]) -> bool {
    a.iter().flat_map(|p| &p.1).any(|p| b.iter().any(|(_, l)| l.windows(2).any(|w| on(*p, [w[0], w[1]]))))
}

/// `parts` are all things on the sheet, `moving` the selection.
pub(super) fn pulled(parts: &[(u64, Part)], selection: &[u64]) -> Pulled {
    let mut out = Pulled { ids: selection.to_vec(), ..Pulled::default() };
    let mut moving: HashSet<u64> = selection.iter().copied().collect();
    let mut ends: HashMap<u64, [bool; 2]> = HashMap::new();
    let points = |part: &Part| match part {
        Part::Pin(p, _) | Part::Label(p, _) | Part::Dot(p) | Part::Cross(p) => vec![*p],
        Part::Line { ends, .. } | Part::Entry(ends) => ends.to_vec(),
    };
    let mut todo: Vec<usize> = (0..parts.len()).filter(|&i| moving.contains(&parts[i].0)).collect();
    // Bent, a line would lose what is joined to it between its ends. It stays, and gets a new wire.
    let stays: HashSet<u64> = parts
        .iter()
        .filter(|(_, p)| {
            let Part::Line { ends, .. } = p else { return false };
            parts.iter().any(|(_, o)| match o {
                Part::Dot(q) => between(*q, *ends),
                Part::Entry(e) => e.iter().any(|q| between(*q, *ends)),
                _ => false,
            })
        })
        .map(|p| p.0)
        .collect();
    let mut at = 0;
    loop {
        while let Some(&i) = todo.get(at) {
            at += 1;
            let part = &parts[i].1;
            let mut ride = |k: usize, moving: &mut HashSet<u64>, out: &mut Pulled| {
                if moving.insert(parts[k].0) {
                    out.ids.push(parts[k].0);
                    todo.push(k);
                }
            };
            if let Part::Line { ends, bus } = part {
                for (k, (id, other)) in parts.iter().enumerate().filter(|(_, p)| !moving.contains(&p.0)).map(|(k, p)| (k, p)).collect::<Vec<_>>() {
                    let _ = id;
                    match other {
                        Part::Label(p, _) if labels(*p, *ends) => ride(k, &mut moving, &mut out),
                        // An entry joins a bus anywhere, and a wire by its end.
                        Part::Entry(e) if e.iter().any(|p| if *bus { on(*p, *ends) } else { ends.iter().any(|q| same(*p, *q)) }) => ride(k, &mut moving, &mut out),
                        _ => {}
                    }
                }
            }
            // What kind of line can be on it.
            let only = match part {
                Part::Line { bus, .. } => Some(*bus),
                Part::Pin(_, false) => Some(false),
                _ => None,
            };
            let mut joined = points(part);
            if let Part::Line { ends, .. } = part {
                joined.extend(parts.iter().filter_map(|(_, o)| if let Part::Dot(q) = o { between(*q, *ends).then_some(*q) } else { None }));
            }
            for p in joined {
                let here = |q: &XY| same(*q, p);
                let fixed = || parts.iter().enumerate().filter(|(_, o)| !moving.contains(&o.0));
                let held = fixed().any(|(_, o)| match &o.1 {
                    Part::Dot(q) => here(q),
                    Part::Line { ends, bus } => stays.contains(&o.0) && only.is_none_or(|b| b == *bus) && ends.iter().any(here),
                    _ => false,
                });
                let lines: Vec<(u64, [XY; 2], bool)> = fixed()
                    .filter_map(|(_, o)| match &o.1 {
                        Part::Line { ends, bus } if only.is_none_or(|b| b == *bus) => Some((o.0, *ends, *bus)),
                        _ => None,
                    })
                    .collect();
                let mut grabbed = false;
                if !held {
                    for (id, line, _) in &lines {
                        for (e, q) in line.iter().enumerate() {
                            if here(q) {
                                ends.entry(*id).or_default()[e] = true;
                                grabbed = true;
                            }
                        }
                    }
                }
                let passes = lines.iter().find(|l| on(p, l.1) && !l.1.iter().any(here));
                let crossed = passes.filter(|_| matches!(part, Part::Label(..) | Part::Entry(_) | Part::Dot(_)));
                let touches = fixed().any(|(_, o)| match &o.1 {
                    Part::Pin(q, _) => here(q),
                    Part::Label(q, _) => here(q) && !grabbed,
                    _ => false,
                });
                let crosses: Vec<usize> = fixed().filter(|(_, o)| matches!(&o.1, Part::Cross(q) if here(q))).map(|(k, _)| k).collect();
                for k in crosses {
                    ride(k, &mut moving, &mut out);
                }
                let own = out.stubs.iter().any(|s| same(s.at, p));
                if (held || crossed.is_some() || touches) && !own {
                    let bus = match part {
                        Part::Line { bus, .. } => *bus,
                        Part::Pin(_, sheet) if !sheet => false,
                        Part::Label(_, bus) => *bus || crossed.is_some_and(|l| l.2),
                        _ => lines.iter().any(|l| l.2 && on(p, l.1)) || parts.iter().any(|o| matches!(&o.1, Part::Label(q, true) if here(q))),
                    };
                    let upright = match part {
                        Part::Line { ends: [a, b], .. } => Some((a[0] - b[0]).abs() >= (a[1] - b[1]).abs()),
                        _ => crossed.map(|l| (l.1[0][0] - l.1[1][0]).abs() >= (l.1[0][1] - l.1[1][1]).abs()),
                    };
                    out.stubs.push(Stub { at: p, bus, upright, still: vec![] });
                }
            }
        }
        // Held at both ends, a line goes along whole, with all that is on it.
        let whole = parts.iter().position(|(id, p)| matches!(p, Part::Line { .. }) && !moving.contains(id) && ends.get(id) == Some(&[true; 2]));
        let Some(k) = whole else { break };
        moving.insert(parts[k].0);
        out.ids.push(parts[k].0);
        todo.push(k);
    }
    for stub in &mut out.stubs {
        stub.still = parts
            .iter()
            .filter(|(id, _)| !moving.contains(id) && !ends.contains_key(id))
            .filter_map(|(_, p)| match p {
                Part::Line { ends, bus } if *bus == stub.bus && on(stub.at, *ends) => Some(*ends),
                _ => None,
            })
            .collect();
    }
    for (id, part) in parts.iter().filter(|p| !moving.contains(&p.0)) {
        let (Part::Line { ends: line, bus }, Some(pulls)) = (part, ends.get(id)) else { continue };
        let near = usize::from(pulls[1]);
        for (label, other) in parts.iter().filter(|p| !moving.contains(&p.0)) {
            if let Part::Label(p, _) = other
                && on(*p, *line)
                && !same(*p, line[1 - near])
                && !out.labels.iter().any(|l| l.0 == *label)
            {
                out.labels.push((*label, *p, out.lines.len()));
            }
        }
        let far = line[1 - near];
        let mut there = parts.iter().filter(|(o, p)| match p {
            Part::Line { ends, .. } => o != id && on(far, *ends),
            _ => points(p).iter().any(|q| same(*q, far)),
        });
        let corner = there.next().filter(|_| there.next().is_none()).and_then(|(o, p)| match p {
            Part::Line { ends: l, bus: b } if b == bus && !moving.contains(o) && !ends.contains_key(o) && !between(far, *l) => {
                let square = (l[0][0] - l[1][0]) * (line[0][0] - line[1][0]) + (l[0][1] - l[1][1]) * (line[0][1] - line[1][1]);
                (square.abs() < 1e-6).then_some(*o)
            }
            _ => None,
        });
        out.lines.push(Pull { id: *id, bus: *bus, far, near: line[near], corner });
    }
    for (id, part) in parts.iter().filter(|p| !ends.contains_key(&p.0) || moving.contains(&p.0)) {
        let around = if moving.contains(id) { &mut out.ride } else { &mut out.stay };
        match part {
            Part::Line { ends, .. } => around.lines.push((*id, *ends)),
            _ if out.labels.iter().any(|l| l.0 == *id) => {}
            _ => around.points.extend(points(part)),
        }
    }
    out
}

/// New wires as one where they run on one another, without what `lines` already cover.
fn tidy(legs: Vec<(bool, [XY; 2])>, lines: &[(bool, [XY; 2])]) -> Vec<(bool, [XY; 2])> {
    // Upright or not, how far across, and from where to where.
    let run = |&(bus, [a, b]): &(bool, [XY; 2])| {
        let k = usize::from(same([a[0], 0.], [b[0], 0.]));
        same([a[1 - k], 0.], [b[1 - k], 0.]).then_some((bus, k, a[1 - k], [a[k].min(b[k]), a[k].max(b[k])]))
    };
    let near = |a: f64, b: f64| same([a, 0.], [b, 0.]);
    let mut out: Vec<(bool, usize, f64, [f64; 2])> = vec![];
    for mut leg in legs.iter().filter_map(run) {
        while let Some(i) = out.iter().position(|o| (o.0, o.1) == (leg.0, leg.1) && near(o.2, leg.2) && o.3[0] < leg.3[1] - 1e-4 && leg.3[0] < o.3[1] - 1e-4) {
            let o = out.swap_remove(i);
            leg.3 = [leg.3[0].min(o.3[0]), leg.3[1].max(o.3[1])];
        }
        out.push(leg);
    }
    for line in lines.iter().filter_map(run) {
        let cut = |leg: (bool, usize, f64, [f64; 2])| {
            if (leg.0, leg.1) != (line.0, line.1) || !near(leg.2, line.2) {
                return vec![leg];
            }
            let [a, b] = leg.3;
            let pieces = [[a, b.min(line.3[0])], [a.max(line.3[1]), b]];
            pieces.into_iter().filter(|p| p[1] - p[0] > 1e-4).map(|p| (leg.0, leg.1, leg.2, p)).collect()
        };
        out = out.into_iter().flat_map(cut).collect();
    }
    let at = |k: usize, c: f64, v: f64| if k == 1 { [c, v] } else { [v, c] };
    out.into_iter().map(|(bus, k, c, [a, b])| (bus, [at(k, c, a), at(k, c, b)])).collect()
}

/// Whether a label or a pin of this name stands for a bus.
pub(super) fn names_bus(name: &str) -> bool {
    sheet_nets::bus_group(name).is_some()
        || name.find('[').is_some_and(|i| name[i..].contains("..") && name[i..].contains(']'))
}

impl Doc {
    /// The labels on these wires and buses that are not locked: which, on which of them, where.
    pub(super) fn labels_on(&self, ids: &[u64]) -> R<Vec<(u64, usize, XY)>> {
        let lines = self.lines_of(ids)?;
        let mut out = vec![];
        for (t, &id) in self.items.iter().zip(&self.ids).filter(|(t, _)| t.kind == KB_ITEM_LABEL) {
            let at = [mm(t.at_x) as f64, mm(t.at_y) as f64];
            let here = lines.iter().position(|(n, l)| n.key() != "polyline" && labels(at, *l));
            let Some(line) = here.filter(|_| !ids.contains(&id)) else { continue };
            // The scene has it in single precision.
            let n = self.expression(*t)?;
            if !n.get("locked").is_some_and(|l| l.arg(0) != "no") {
                out.push((id, line, n.xy("at").unwrap_or(at)));
            }
        }
        Ok(out)
    }
    /// Everything that can be joined. The pieces `apart` go by their own number, the others by that of their owner.
    pub(super) fn parts(&self, apart: &[u64]) -> R<Vec<(u64, Part)>> {
        let mut out = vec![];
        for (i, (t, &id)) in self.items.iter().zip(&self.ids).enumerate() {
            let id = self.pieces.of.get(i).copied().filter(|p| *p != 0 && apart.contains(p)).unwrap_or(id);
            let at = [mm(t.at_x) as f64, mm(t.at_y) as f64];
            out.push((id, match t.kind {
                KB_ITEM_PIN | KB_ITEM_SHEET_PIN => Part::Pin(at, t.kind == KB_ITEM_SHEET_PIN),
                KB_ITEM_JUNCTION => Part::Dot(at),
                KB_ITEM_NO_CONNECT => Part::Cross(at),
                KB_ITEM_LABEL => Part::Label(at, names_bus(self.text_at(t.name_off, t.name_len)?)),
                KB_ITEM_WIRE | KB_ITEM_BUS if t.parent == KB_NONE => {
                    let n = self.expression(*t)?;
                    if n.key() == "bus_entry" {
                        let Some((a, z)) = n.xy("at").zip(n.xy("size")) else { continue };
                        Part::Entry([a, plus(a, z)])
                    } else {
                        let v: Vec<XY> = n.get("pts").into_iter().flat_map(|p| p.all("xy")).filter_map(|x| Some([x.num(0)?, x.num(1)?])).collect();
                        let [a, b] = v[..] else { continue };
                        Part::Line { ends: [a, b], bus: t.kind == KB_ITEM_BUS }
                    }
                }
                _ => continue,
            }));
        }
        Ok(out)
    }
    /// What comes along when these are dragged.
    pub(super) fn pulled(&self, ids: &[u64]) -> R<Pulled> {
        if self.kind != KB_DOC_SCHEMATIC {
            return Ok(Pulled { ids: ids.to_vec(), ..Pulled::default() });
        }
        if self.are_sheet_pins(ids) {
            return self.pulled_pins(ids);
        }
        Ok(pulled(&self.parts(&[])?, ids))
    }
    /// What is turned on the way is only shifted here. Its wires go to where it is once it is turned as well.
    pub(super) fn drag_on_sheet(&self, ids: &[u64], by: impl Into<Swing>) -> R<Batch> {
        let by = by.into();
        let delta = by.delta;
        if self.are_sheet_pins(ids) {
            return self.drag_pins(ids, delta);
        }
        let pulled = self.pulled(ids)?;
        let mut batch = self.dragged_on_sheet(&pulled, ids, by)?;
        self.drag_fields(ids, &pulled.ids, delta, &mut batch)?;
        Ok(batch)
    }
    /// What `pulled` makes of the sheet. Pins and fields among it are left to the caller.
    pub(super) fn dragged_on_sheet(&self, pulled: &Pulled, ids: &[u64], by: impl Into<Swing>) -> R<Batch> {
        let by = by.into();
        let delta = by.delta;
        let laid = pulled.lay(by);
        let mut batch = Batch::default();
        let item = |id: u64| -> R<Sexpr> { self.expression(self.get(id)?) };
        let (mut lines, mut legs, mut own, mut dots) = (vec![], vec![], vec![], std::collections::BTreeSet::new());
        for &id in pulled.ids.iter().filter(|id| !pieces::is_piece(**id)) {
            let mut n = item(id)?;
            if let (Some(p), "wire" | "bus") = (n.get("pts"), n.key()) {
                let v: Vec<XY> = p.all("xy").filter_map(|x| Some(by.to([x.num(0)?, x.num(1)?]))).collect();
                lines.extend(v.windows(2).map(|w| (n.key() == "bus", [w[0], w[1]])));
            }
            if let ("junction", Some(at)) = (n.key(), n.xy("at")) {
                own.push(joints::nm(by.to(at)));
            }
            shift(&mut n, delta);
            if ids.contains(&id) {
                batch.made.push(batch.put.len());
            }
            batch.put.push(n);
        }
        batch.swing = by.twist.map(|_| (by, (0..batch.put.len()).collect()));
        for (id, _, ends) in &laid.corners {
            if same(ends[0], ends[1]) {
                batch.gone.push(self.get(*id)?);
            } else {
                let mut n = item(*id)?;
                n.set(board_edits::points(ends)?);
                batch.put.push(n);
            }
        }
        for (line, path) in pulled.lines.iter().zip(&laid.lines) {
            if path.len() < 2 {
                batch.gone.push(self.get(line.id)?);
                continue;
            }
            let n = item(line.id)?;
            for (k, leg) in path.windows(2).enumerate() {
                let mut piece = n.clone();
                piece.set(board_edits::points(leg)?);
                if k > 0 {
                    piece.set(board_edits::fresh());
                }
                batch.put.push(piece);
            }
        }
        for (id, at, line) in &pulled.labels {
            let to = pulled.follow(&laid, *line, *at, by);
            if !same(to, *at) {
                let mut n = item(*id)?;
                shift(&mut n, [to[0] - at[0], to[1] - at[1]]);
                batch.put.push(n);
            }
        }
        for (stub, path) in pulled.stubs.iter().zip(&laid.stubs) {
            legs.extend(stub.legs(path).into_iter().map(|l| (stub.bus, l)));
            // Where part of the new wire is left out, a dot joins what is left.
            for &p in path {
                if stub.still.iter().any(|l| between(p, *l)) || lines.iter().any(|l| l.0 == stub.bus && between(p, l.1)) {
                    dots.insert(joints::nm(p));
                }
            }
        }
        for (t, _) in self.items.iter().zip(&self.ids).filter(|(t, id)| t.kind == KB_ITEM_JUNCTION && !pulled.ids.contains(id)) {
            dots.remove(&(t.at_x, t.at_y));
        }
        own.iter().for_each(|at| _ = dots.remove(at));
        batch.put.extend(dots.into_iter().map(joints::dot));
        for (bus, leg) in tidy(legs, &lines) {
            batch.put.extend(placement::wire(&leg, bus)?);
        }
        Ok(batch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn line(a: XY, b: XY) -> Part {
        Part::Line { ends: [a, b], bus: false }
    }
    fn moved(p: &Pulled) -> Vec<u64> {
        let mut v = p.ids.clone();
        v.sort_unstable();
        v
    }

    #[test]
    fn wires_stretch_and_what_is_on_them_stays_on_them() {
        // A part with two pins; a wire on one, a no-connect on the other.
        let parts = [
            (1, Part::Pin([0., 0.], false)),
            (1, Part::Pin([10., 0.], false)),
            (2, line([10., 0.], [30., 0.])),
            (3, Part::Cross([0., 0.])),
            (4, Part::Label([10., 0.], false)),
            (5, Part::Label([20., 0.], false)),
            (6, Part::Pin([30., 0.], false)),
        ];
        let p = pulled(&parts, &[1]);
        assert_eq!(moved(&p), [1, 3]);
        assert!(p.stubs.is_empty() && p.lines.len() == 1);
        let follow = |p: &Pulled, at: XY, delta: XY| p.follow(&p.lay(delta), 0, at, delta);
        assert_eq!(p.wires([0., 5.]), [(false, vec![[30., 0.], [11.27, 0.], [11.27, 5.], [10., 5.]])]);
        // The label at the pin goes with it, the other stays.
        assert_eq!(follow(&p, [10., 0.], [0., 5.]), [10., 5.]);
        assert_eq!(follow(&p, [20., 0.], [0., 5.]), [20., 0.]);
        // Pushed past that label, the wire is shorter and the label is at its end.
        assert_eq!(follow(&p, [20., 0.], [15., 0.]), [25., 0.]);
        // Not onto a line that is crossed: it would join the two.
        let mut crossed = p.clone();
        crossed.stay.lines.push((9, [[20., -5.], [20., 5.]]));
        crossed.stay.lines.push((9, [[20., 6.], [20., 9.]]));
        assert_eq!(follow(&crossed, [18., 0.], [0., 5.]), [18., 0.]);
        assert_ne!(follow(&crossed, [22., 0.], [-2., 0.])[0], 20.);
        // The whole wire takes its labels and is joined to both parts by new ones.
        let p = pulled(&parts, &[2]);
        assert_eq!(moved(&p), [2, 4, 5]);
        assert_eq!(p.wires([2., 5.]), [[[10., 0.], [10., 5.]], [[10., 5.], [12., 5.]], [[30., 0.], [32., 0.]], [[32., 0.], [32., 5.]]].map(|l| (false, l.to_vec())));
        // Both parts take the wire between them along.
        assert_eq!(moved(&pulled(&parts, &[1, 6])), [1, 2, 3, 4, 5, 6]);
    }
    #[test]
    fn a_dot_holds_its_wires() {
        let parts = [
            (1, Part::Pin([10., 0.], false)),
            (2, line([0., 0.], [10., 0.])),
            (3, line([10., 0.], [20., 0.])),
            (4, Part::Dot([10., 0.])),
        ];
        let p = pulled(&parts, &[1]);
        assert!(p.lines.is_empty() && moved(&p) == [1]);
        assert_eq!(p.wires([0., 5.]), [(false, vec![[10., 0.], [10., 5.]])]);
        assert!(p.wires([5., 0.]).is_empty(), "it would lie on the wire that is there");
        // With the dot, both wires follow.
        assert_eq!(pulled(&parts, &[1, 4]).lines.len(), 2);
    }
    #[test]
    fn things_that_touch_get_a_wire_between_them() {
        let parts = [(1, Part::Pin([0., 0.], false)), (2, Part::Pin([0., 0.], false)), (3, line([5., -5.], [5., 5.])), (4, Part::Label([5., 0.], false))];
        assert_eq!(pulled(&parts, &[1]).wires([3., 1.]), [[[0., 0.], [3., 0.]], [[3., 0.], [3., 1.]]].map(|l| (false, l.to_vec())));
        // A label pulled off the middle of an upright wire.
        assert_eq!(pulled(&parts, &[4]).wires([3., 1.]), [[[5., 0.], [8., 0.]], [[8., 0.], [8., 1.]]].map(|l| (false, l.to_vec())));
        // Along the wire it only slides.
        assert!(pulled(&parts, &[4]).wires([0., 4.]).is_empty());
    }
    #[test]
    fn a_bus_takes_its_entries_and_they_pull_their_wires() {
        let parts = [
            (1, Part::Line { ends: [[0., 0.], [0., 20.]], bus: true }),
            (2, Part::Entry([[0., 10.], [2.54, 12.54]])),
            (3, line([2.54, 12.54], [20., 12.54])),
            (4, Part::Label([0., 0.], true)),
        ];
        let p = pulled(&parts, &[1]);
        assert_eq!(moved(&p), [1, 2, 4]);
        assert_eq!(p.wires([1., 0.]), [(false, vec![[20., 12.54], [3.54, 12.54]])]);
        assert_eq!(
            ["D[0..7]", "{SCL SDA}", "USB{D+ D-}", "PCIe_{C1x1}{PCIe}", "I2C_{SYS}{I2C}", "~{RST}", "PCIe_{C1x1}.~{CLKREQ}", "${NET}", "A[1]"].map(names_bus),
            [true, true, true, true, true, false, false, false, false]
        );
    }

    #[test]
    fn new_wires_do_not_run_on_one_another() {
        let up = |a: f64, b: f64| (false, [[10., a], [10., b]]);
        assert_eq!(tidy(vec![up(0., 4.), up(6., 2.), (false, [[5., 2.], [10., 2.]]), up(12., 20.)], &[up(4., 14.)]), [up(0., 4.), (false, [[5., 2.], [10., 2.]]), up(14., 20.)]);
        // End to end they stay two, and a bus is no wire.
        assert_eq!(tidy(vec![up(0., 4.), up(4., 8.)], &[(true, [[10., 0.], [10., 9.]])]), [up(0., 4.), up(4., 8.)]);
    }

    /// Which pins, labels and no-connects hang together, each by its item and its place among that item's.
    fn nets(parts: &[(u64, Part)]) -> Vec<std::collections::BTreeSet<(u64, usize)>> {
        fn root(up: &mut [usize], mut i: usize) -> usize {
            while up[i] != i {
                up[i] = up[up[i]];
                i = up[i];
            }
            i
        }
        let mut up: Vec<usize> = (0..parts.len()).collect();
        let points = |part: &Part| match part {
            Part::Pin(p, _) | Part::Label(p, _) | Part::Dot(p) | Part::Cross(p) => vec![*p],
            Part::Line { ends, .. } | Part::Entry(ends) => ends.to_vec(),
        };
        for i in 0..parts.len() {
            for j in 0..parts.len() {
                let mid = matches!((&parts[i].1, &parts[j].1), (Part::Label(..) | Part::Dot(_) | Part::Entry(_), Part::Line { .. }));
                let line = if let Part::Line { ends, .. } = &parts[j].1 { Some(*ends) } else { None };
                let other = points(&parts[j].1);
                if i != j && points(&parts[i].1).iter().any(|p| other.iter().any(|q| same(*p, *q)) || mid && line.is_some_and(|l| on(*p, l))) {
                    let (a, b) = (root(&mut up, i), root(&mut up, j));
                    up[a] = b;
                }
            }
        }
        let (mut nth, mut out) = (HashMap::<u64, usize>::new(), HashMap::<usize, std::collections::BTreeSet<_>>::new());
        for i in 0..parts.len() {
            if matches!(parts[i].1, Part::Pin(..) | Part::Label(..) | Part::Cross(_)) {
                let k = nth.entry(parts[i].0).or_default();
                *k += 1;
                let at = root(&mut up, i);
                out.entry(at).or_default().insert((parts[i].0, *k));
            }
        }
        out.into_values().filter(|n| n.len() > 1).collect()
    }
    /// `KICAD_TEST_SHEETS` as below, sheets with sub-sheets on them.
    #[test]
    #[ignore = "needs the engine and real sheets"]
    fn pins_of_real_sheets_slide_with_every_connection() {
        let mut lost = vec![];
        for path in std::env::var("KICAD_TEST_SHEETS").unwrap().split(':') {
            let mut doc = open_doc(path.as_ref()).unwrap();
            let was = doc.render().unwrap();
            let pins: Vec<u64> = doc.items.iter().zip(&doc.pieces.of).filter(|(t, p)| t.kind == KB_ITEM_SHEET_PIN && **p != 0).map(|p| *p.1).collect();
            let parts = doc.parts(&pins).unwrap();
            let before = nets(&parts);
            let (mut done, mut refused, mut more, mut slowest, mut forced) = (0, 0, 0, 0, vec![]);
            for i in (0..pins.len()).step_by(pins.len() / 25 + 1) {
                for ids in [&pins[i..=i], &pins[i..(i + 3).min(pins.len())]] {
                    for delta in [[0., 2.54], [0., -3.81], [25.4, 12.7]] {
                        let clock = std::time::Instant::now();
                        let laid = doc.pulled(ids).unwrap();
                        laid.wires(delta);
                        slowest = slowest.max(clock.elapsed().as_millis());
                        let edit = Edit::Drag { ids: ids.to_vec(), delta };
                        match doc.apply("", &edit) {
                            Err(e) if e.ends_with("one after the other") => {
                                refused += 1;
                                if std::env::var_os("KICAD_TEST_SAY").is_some() {
                                    println!("note: {delta:?} {e} {:?}", laid.pins.as_ref().unwrap().pins.iter().zip(laid.pins.as_ref().unwrap().slid(delta)).map(|(p, to)| (p.at, p.side, to)).collect::<Vec<_>>());
                                }
                                continue
                            }
                            done => _ = done.unwrap(),
                        }
                        let after = nets(&doc.parts(&pins).unwrap());
                        if let Some(n) = before.iter().find(|n| !after.iter().any(|a| a.is_superset(n))) {
                            lost.push(format!("{path}: {ids:?} by {delta:?}: {n:?}"));
                        }
                        if after.iter().any(|a| !before.contains(a)) {
                            more += 1;
                            // A pin was put on something, or else a wire did it.
                            let (pins, now) = (laid.pins.as_ref().unwrap(), doc.parts(&pins).unwrap());
                            let own = pins.slid(delta).iter().zip(&pins.pins).any(|((to, _), pin)| parts.iter().any(|(id, p)| *id != pin.id && match p {
                                Part::Line { ends, .. } => on(*to, *ends),
                                Part::Entry(e) => e.iter().any(|q| same(*q, *to)),
                                Part::Pin(q, _) | Part::Label(q, _) | Part::Dot(q) | Part::Cross(q) => same(*q, *to),
                            }));
                            if !own {
                                forced.push(format!("{path}: {:?} by {delta:?}: {:?}\n{:?}", pins.pins, pins.slid(delta), now.iter().filter(|(id, _)| after.iter().any(|a| !before.contains(a) && a.iter().any(|m| m.0 == *id))).collect::<Vec<_>>()));
                            }
                        }
                        done += 1;
                        doc.undo("").unwrap();
                        assert!(doc.render().unwrap() == was, "undo gives the same bytes");
                    }
                }
            }
            println!("note: {} pins, {done} drags, {refused} refused, {more} also touched something else, {} by a wire, slowest {slowest} ms | {path}", pins.len(), forced.len());
            lost.extend(forced);
        }
        assert!(lost.is_empty(), "{} lost a connection:\n{}", lost.len(), lost[..lost.len().min(12)].join("\n"));
    }

    #[test]
    fn wires_go_to_where_the_pins_turn() {
        // A part with pins on the left and the right, each with a wire, and a no-connect on a third.
        let pin = |x: f64, y: f64| (1, Part::Pin([x, y], false));
        let parts = [pin(10., 0.), pin(20., 0.), pin(15., 10.), (2, line([0., 0.], [10., 0.])), (3, line([20., 0.], [30., 0.])), (4, Part::Cross([15., 10.]))];
        let p = pulled(&parts, &[1]);
        assert_eq!(p.ids, [1, 4]);
        let ends = |by: Swing| p.wires(by).iter().map(|(_, l)| (l[0], *l.last().unwrap())).collect::<Vec<_>>();
        let mut twist = Twist::new([15., 0.]);
        assert_eq!(ends(Swing { twist: Some(twist), delta: [0., 5.] }), ends([0., 5.].into()));
        // A quarter to the left: the left pin comes to be below, the right one above.
        twist.turn(90.);
        assert_eq!(ends(Swing { twist: Some(twist), delta: [1., 0.] }), [([0., 0.], [16., 5.]), ([30., 0.], [16., -5.])]);
        // Mirrored they change sides, also when the part stays where it is.
        let mut twist = Twist::new([15., 0.]);
        twist.flip(Default::default());
        assert_eq!(ends(Swing { twist: Some(twist), delta: [0., 0.] }), [([0., 0.], [20., 0.]), ([30., 0.], [10., 0.])]);
    }
    /// `KICAD_TEST_SHEETS` as below. Parts are turned, mirrored and both while they are dragged.
    #[test]
    #[ignore = "needs the engine and real sheets"]
    fn turning_on_the_way_keeps_every_connection() {
        let mut lost = vec![];
        for path in std::env::var("KICAD_TEST_SHEETS").unwrap().split(':') {
            let mut doc = open_doc(path.as_ref()).unwrap();
            let was = doc.render().unwrap();
            let parts = doc.parts(&[]).unwrap();
            let before = nets(&parts);
            let mut ids: Vec<(u64, XY)> = parts.iter().filter_map(|p| if let Part::Pin(at, false) = p.1 { Some((p.0, at)) } else { None }).collect();
            ids.dedup_by_key(|p| p.0);
            let most: usize = std::env::var("KICAD_TEST_DRAGS").ok().and_then(|n| n.parse().ok()).unwrap_or(40);
            let (mut done, mut more, mut forced) = (0, 0, vec![]);
            for (id, near) in ids.iter().step_by(ids.len() / most + 1) {
                let about = match doc.pivot(&[*id], true).unwrap() {
                    crate::engine::Pivot::At(p) => p,
                    _ => *near,
                };
                for (over, turn, delta) in [(false, 90., [0., 0.]), (false, -90., [5.08, 2.54]), (true, 0., [0., 0.]), (true, 90., [-2.54, 7.62]), (false, 180., [0., 5.08])] {
                    let p = doc.pulled(&[*id]).unwrap();
                    let all = p.ids.clone();
                    let center = plus(about, delta);
                    let mut edits = vec![Edit::DragTurned { ids: vec![*id], delta, about, over, turn }];
                    if over {
                        edits.push(Edit::Flip { ids: all.clone(), center, mirror: Default::default() });
                    }
                    if turn != 0. {
                        edits.push(Edit::Rotate { ids: all.clone(), center, degrees: turn });
                    }
                    for edit in &edits {
                        doc.apply("", edit).unwrap_or_else(|e| panic!("{path}: {edit:?}: {e}"));
                    }
                    let after = nets(&doc.parts(&[]).unwrap());
                    if let Some(n) = before.iter().find(|n| !after.iter().any(|a| a.is_superset(n))) {
                        lost.push(format!("{path}: {id} at {about:?} over {over} by {turn} and {delta:?}: {n:?}"));
                    }
                    if after.iter().any(|a| !before.contains(a)) {
                        more += 1;
                        // Where it was put down there was something else already, or else a wire did it.
                        let twist = Twist { over, turn, ..Twist::new(about) };
                        let by = Swing { twist: Some(twist), delta };
                        let lines: Vec<[XY; 2]> = p.ride.shifted(by).map(|l| l.1).collect();
                        let put: Vec<XY> = p.ride.points.iter().map(|q| by.to(*q)).chain(lines.iter().flatten().copied()).collect();
                        let own = put.iter().any(|q| p.stay.points.iter().any(|o| same(*o, *q)) || p.stay.lines.iter().any(|l| on(*q, l.1)) || p.lines.iter().any(|l| on(*q, [l.far, l.near])))
                            || lines.iter().any(|l| p.stay.points.iter().chain(p.stay.lines.iter().flat_map(|o| &o.1)).any(|q| on(*q, *l)));
                        if !own {
                            let news: Vec<_> = after.iter().filter(|a| !before.contains(a)).collect();
                            forced.push(format!("{path}: {id} at {about:?} over {over} by {turn} and {delta:?}, now {news:?}\n{:?}", p.wires(by)));
                        }
                    }
                    done += 1;
                    for _ in &edits {
                        // An edit that changes nothing leaves no step, as the first does without wires at the old place.
                        if doc.render().unwrap() != was {
                            doc.undo("").unwrap();
                        }
                    }
                    assert!(doc.render().unwrap() == was, "undo gives the same bytes");
                }
            }
            println!("note: {done} drags, {more} also touched something else, {} by a wire | {path}", forced.len());
            forced.iter().take(3).for_each(|f| println!("note: {f}"));
        }
        assert!(lost.is_empty(), "{} lost a connection:\n{}", lost.len(), lost[..lost.len().min(12)].join("\n"));
    }

    #[test]
    #[ignore = "requires KICAD_TEST_SHEETS, sheets separated by colons, and the real Blood library"]
    fn dragging_on_real_sheets_keeps_every_connection() {
        let most: usize = std::env::var("KICAD_TEST_DRAGS").ok().and_then(|n| n.parse().ok()).unwrap_or(40);
        let mut lost = vec![];
        for path in std::env::var("KICAD_TEST_SHEETS").unwrap().split(':') {
            let mut doc = open_doc(path.as_ref()).unwrap();
            let was = doc.render().unwrap();
            let parts = doc.parts(&[]).unwrap();
            let before = nets(&parts);
            let mut ids: Vec<u64> = parts.iter().map(|p| p.0).collect();
            ids.dedup();
            let (mut done, mut more, mut slowest, mut forced) = (0, 0, (0, 0), vec![]);
            for id in ids.iter().step_by(ids.len() / most + 1) {
                for delta in [[0., 2.54], [-5.08, 0.], [1.27, 3.81]] {
                    let clock = std::time::Instant::now();
                    let laid = doc.pulled(&[*id]).unwrap();
                    let found = clock.elapsed().as_millis();
                    laid.lay(delta);
                    slowest = slowest.max((clock.elapsed().as_millis() - found, found));
                    doc.apply("", &Edit::Drag { ids: vec![*id], delta }).unwrap();
                    let after = nets(&doc.parts(&[]).unwrap());
                    let kind = doc.get(*id).unwrap().kind;
                    if let Some(n) = before.iter().find(|n| !after.iter().any(|a| a.is_superset(n))) {
                        let near: Vec<XY> = parts.iter().filter(|p| p.0 == *id).flat_map(|p| match &p.1 {
                            Part::Line { ends, .. } | Part::Entry(ends) => ends.to_vec(),
                            Part::Pin(p, _) | Part::Label(p, _) | Part::Dot(p) | Part::Cross(p) => vec![*p, plus(*p, delta)],
                        }).collect();
                        let at = |parts: &[(u64, Part)]| parts.iter().filter(|(_, p)| match p {
                            Part::Line { ends, .. } | Part::Entry(ends) => near.iter().any(|q| on(*q, *ends) || on(plus(*q, delta), *ends)),
                            Part::Pin(p, _) | Part::Label(p, _) | Part::Dot(p) | Part::Cross(p) => near.iter().any(|q| same(*p, *q)) || near.len() == 2 && [[0., 0.], delta].iter().any(|d| on(*p, [plus(near[0], *d), plus(near[1], *d)])),
                        }).map(|p| format!("{} {:?}", p.0, p.1)).collect::<Vec<_>>().join("\n");
                        lost.push(format!("{path}: {kind} {id} by {delta:?}: {n:?}\nbefore\n{}\nafter\n{}\n", at(&parts), at(&doc.parts(&[]).unwrap())));
                    }
                    done += 1;
                    if after.iter().any(|a| !before.contains(a)) {
                        more += 1;
                        // Where it was put down there was something else already, or else a wire did it.
                        let p = doc.pulled(&[]).map(|_| pulled(&parts, &[*id])).unwrap();
                        let put: Vec<XY> = p.ride.points.iter().chain(p.ride.lines.iter().flat_map(|l| &l.1)).map(|q| plus(*q, delta)).collect();
                        let lines: Vec<[XY; 2]> = p.ride.shifted(delta).map(|l| l.1).collect();
                        let own = put.iter().any(|q| p.stay.points.iter().any(|o| same(*o, *q)) || p.stay.lines.iter().any(|l| on(*q, l.1)) || p.lines.iter().any(|l| on(*q, [l.far, l.near])))
                            || lines.iter().any(|l| p.stay.points.iter().chain(p.stay.lines.iter().flat_map(|o| &o.1)).any(|q| on(*q, *l)));
                        if !own {
                            let news: Vec<_> = after.iter().filter(|a| !before.contains(a)).collect();
                            forced.push(format!("{kind} {id} by {delta:?}, now {news:?}\n{:?}\n{:?}\n", p.wires(delta), doc.parts(&[]).unwrap().iter().filter(|(i, p)| matches!(p, Part::Label(..) | Part::Dot(_)) && news.iter().any(|n| n.iter().any(|m| m.0 == *i)) || matches!(p, Part::Dot(q) if q[0] < 50. && q[1] < 60.)).collect::<Vec<_>>()));
                        }
                    }
                    doc.undo("").unwrap();
                    assert!(doc.render().unwrap() == was, "undo gives the same bytes");
                }
            }
            lost.extend(forced.iter().map(|f| format!("{path}: {f}: a wire touches another net")));
            println!("note: {done} drags, {more} also touched something else, {} by a wire, slowest path {} ms after {} ms | {path}", forced.len(), slowest.0, slowest.1);
        }
        assert!(lost.is_empty(), "{} lost or made a connection:\n{}", lost.len(), lost[..lost.len().min(12)].join("\n"));
    }
}
