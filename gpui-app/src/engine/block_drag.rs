//! Footprints, vias and tracks dragged as one block with the tracks that are joined to them, as
//! KiCad's `PNS::BLOCK_DRAGGER` and `PNS::COMPONENT_DRAGGER` do it: what has both its ends on the
//! block goes along as it is, what has one is bent anew at 45 degrees. A block pushes nothing.
use super::*;
use serde_json::json;
use std::cell::RefCell;

/// How much around the block is looked at, in mm. More than any clearance.
const NEAR: f64 = 2.;
/// As much short of a clearance as KiCad's router lets pass.
const SLACK: f64 = 5e-4;

/// What becomes of a run of tracks that the block has hold of.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Goes {
    /// Its last point follows, the first one stays.
    End,
    /// Both ends stay and the middle follows.
    Side,
    /// All of it, though the tracks it is made of go on beyond.
    Whole,
}
/// A straight bit of copper with round ends: pads, vias and tracks are taken apart into these.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Stroke {
    ends: [XY; 2],
    width: f64,
    layers: u64,
    /// The edge of a hole without copper.
    hole: bool,
}
impl Stroke {
    fn by(&self, d: XY) -> Self {
        Self { ends: self.ends.map(|p| [p[0] + d[0], p[1] + d[1]]), ..*self }
    }
    fn area(&self, more: f64) -> [f64; 4] {
        let ([a, b], r) = (self.ends, self.width / 2. + more);
        [a[0].min(b[0]) - r, a[1].min(b[1]) - r, a[0].max(b[0]) + r, a[1].max(b[1]) + r]
    }
    fn gap(&self, o: &Self) -> f64 {
        between(self.ends, o.ends) - (self.width + o.width) / 2.
    }
}
fn meet(a: [f64; 4], b: [f64; 4]) -> bool {
    a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3]
}

type Prims = (Vec<kicad_scene_Prim>, Vec<kicad_scene_Pt>);
/// The board as it is drawn, read once, and what was taken apart of it so far.
#[derive(Clone)]
struct Drawn {
    revision: u64,
    all: std::rc::Rc<Prims>,
    near: RefCell<HashMap<u32, std::rc::Rc<Vec<Stroke>>>>,
    /// Where each item with a UUID is, those inside of footprints too.
    named: std::rc::Rc<HashMap<(u64, u64), u32>>,
    /// The same shapes with the bores of plated holes.
    bored: RefCell<HashMap<u32, std::rc::Rc<Vec<Stroke>>>>,
    /// How far pairs that are too close were apart from the start: copper and holes, each with each.
    apart: RefCell<HashMap<(String, String), [Option<f64>; 4]>>,
}
impl PartialEq for Drawn {
    fn eq(&self, o: &Self) -> bool {
        self.revision == o.revision
    }
}
impl std::fmt::Debug for Drawn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Drawn({})", self.revision)
    }
}
/// The least room that a board gives copper beside its edge and beside a bare hole, in mm.
struct Least {
    copper: f64,
    edge: f64,
    hole: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Block {
    at: XY,
    /// All that goes along as it is, selected or not.
    moved: Vec<u64>,
    goes: Vec<Goes>,
    /// The pads and vias among that, and the tracks, each by its net.
    solid: Vec<(String, Vec<Stroke>)>,
    lines: Vec<(String, Vec<Stroke>)>,
    /// What the scene draws, for the copper of others that comes near.
    drawn: Drawn,
    /// What each net keeps away from others, once it was asked for.
    gaps: RefCell<HashMap<String, f64>>,
    /// Selected curved tracks that both ends hold where they are.
    stays: usize,
    /// How the engine is asked about all that moves as it is, where it can be.
    rigid: Option<Rigid>,
}
/// Pads, vias and tracks that move as they are, those that go for it, and what was too close to
/// what before anything moved.
#[derive(Clone, Debug, PartialEq)]
struct Rigid {
    moved: Vec<String>,
    going: Vec<String>,
    before: HashSet<(String, String)>,
    /// The portion that something was in the way of last time, which is asked about first.
    stuck: std::cell::Cell<usize>,
    /// The project's settings and custom rules, as they were when it was picked up.
    rules: [String; 2],
}
/// How many of them are asked about at a time: one that has no room ends the search.
const PORTION: usize = 128;
impl Block {
    pub(super) fn lay(&self, k: usize, run: &Run, to: XY, follow: impl Fn(&Run, XY) -> Vec<XY>) -> Vec<XY> {
        let by = [to[0] - self.at[0], to[1] - self.at[1]];
        let on = |p: XY| nm([p[0] + by[0], p[1] + by[1]]);
        match self.goes[k] {
            Goes::End => follow(run, on(run.points[run.points.len() - 1])),
            Goes::Whole => run.points.iter().map(|p| on(*p)).collect(),
            Goes::Side => {
                let [a, b] = [run.points[0], run.points[1]];
                drag_shapes::segment(&run.points, 0, on([(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.]), 0.)
            }
        }
    }
}
impl Held {
    /// All that a block takes along as it is, besides the tracks that are bent.
    pub fn block(&self) -> Option<&[u64]> {
        if let Grip::Block(b) = &self.grip { Some(&b.moved) } else { None }
    }
    #[cfg(test)]
    pub fn block_of(moved: Vec<u64>) -> Self {
        let drawn = Drawn { revision: 0, all: Default::default(), near: RefCell::default(), named: Default::default(), bored: RefCell::default(), apart: RefCell::default() };
        let block = Block { at: [0.; 2], moved, goes: vec![], solid: vec![], lines: vec![], drawn, gaps: RefCell::default(), stays: 0, rigid: None };
        Held { net: String::new(), runs: vec![], grip: Grip::Block(block), own: vec![], gaps: HashMap::new(), free: false, stack: false }
    }
    pub fn stays(&self) -> usize {
        if let Grip::Block(b) = &self.grip { b.stays } else { 0 }
    }
}

/// A track or a piece of one between two places where something is joined.
struct Link {
    id: u64,
    ends: [XY; 2],
    mid: Option<XY>,
    width: f64,
}
/// The tracks of a net on one layer that are not selected.
struct Web {
    links: Vec<Link>,
    on: HashMap<At, Vec<usize>>,
    stops: HashSet<At>,
}
impl Web {
    fn new(copper: &NetCopper, layer: &str, selected: &HashSet<u64>) -> Self {
        let (pieces, mut stops) = copper.pieces(layer);
        let mut links: Vec<Link> = pieces.into_iter().map(|p| Link { id: p.id, ends: p.ends, mid: None, width: p.width }).collect();
        let mut bent = HashSet::new();
        for t in copper.tracks.iter().filter(|t| t.layer == layer && t.mid.is_some()) {
            bent.extend(t.ends.map(key));
            links.push(Link { id: t.id, ends: t.ends, mid: t.mid, width: t.width });
        }
        links.retain(|l| !selected.contains(&l.id));
        // A curve ends a run of straight tracks, but the line goes on through it.
        stops.retain(|p| !bent.contains(p) || copper.lands.iter().any(|l| l.holds(*p)));
        let mut on: HashMap<At, Vec<usize>> = HashMap::new();
        for (i, l) in links.iter().enumerate() {
            l.ends.iter().for_each(|e| on.entry(key(*e)).or_default().push(i));
        }
        Self { links, on, stops }
    }
    /// The line that sets off from `at` with link `first`, and where it ends.
    fn line(&self, at: XY, first: usize, stops: &dyn Fn(XY) -> bool, fixed: &dyn Fn(u64) -> bool) -> (Vec<usize>, Vec<XY>) {
        let (mut all, mut points) = (vec![first], vec![at]);
        loop {
            let last = &self.links[all[all.len() - 1]];
            let from = key(points[points.len() - 1]);
            let end = if key(last.ends[0]) == from { last.ends[1] } else { last.ends[0] };
            points.push(end);
            let here = &self.on[&key(end)];
            if self.stops.contains(&key(end)) || stops(end) || here.len() != 2 {
                break;
            }
            let next = if here[0] == all[all.len() - 1] { here[1] } else { here[0] };
            if all.contains(&next) || (self.links[next].width - last.width).abs() > 1e-6 || fixed(self.links[next].id) {
                break;
            }
            all.push(next);
        }
        (all, points)
    }
}

/// A filled outline as strokes: its edge, and lines across it for what lies wholly inside.
fn filled(points: &[XY], layers: u64) -> Vec<Stroke> {
    let thin = 1e-6;
    let edges: Vec<[XY; 2]> = (0..points.len()).map(|i| [points[i], points[(i + 1) % points.len()]]).collect();
    let (low, high) = points.iter().fold((f64::MAX, f64::MIN), |(l, h), p| (l.min(p[1]), h.max(p[1])));
    let mut out: Vec<Stroke> = edges.iter().map(|e| Stroke { ends: *e, width: thin, layers, hole: false }).collect();
    for i in 1..=5 {
        let y = low + (high - low) * f64::from(i) / 6.;
        let mut across: Vec<f64> = edges.iter().filter(|[a, b]| (a[1] > y) != (b[1] > y)).map(|[a, b]| a[0] + (y - a[1]) / (b[1] - a[1]) * (b[0] - a[0])).collect();
        across.sort_by(f64::total_cmp);
        out.extend(across.chunks_exact(2).map(|x| Stroke { ends: [[x[0], y], [x[1], y]], width: thin, layers, hole: false }));
    }
    out
}

impl Doc {
    fn locked(&self, id: u64) -> R<bool> {
        Ok(self.expression(self.get(id)?)?.get("locked").is_some_and(|l| l.arg(0) != "no"))
    }
    /// Tracks, vias and pads of these nets, looked for once.
    fn copper_of_all(&self, nets: &std::collections::BTreeSet<String>) -> R<HashMap<String, NetCopper>> {
        let mut found: HashMap<&str, Vec<(u64, Raw)>> = nets.iter().map(|n| (n.as_str(), vec![])).collect();
        for (t, &id) in self.items.iter().zip(&self.ids) {
            if matches!(t.kind, KB_ITEM_TRACK | KB_ITEM_VIA | KB_ITEM_PAD)
                && let Some(all) = found.get_mut(self.text_at(t.net_off, t.net_len)?)
            {
                all.push((id, *t));
            }
        }
        let far = if found.values().flatten().filter(|t| t.1.kind == KB_ITEM_PAD).count() > 100 { self.pads_on_last()? } else { None };
        found.into_iter().map(|(net, all)| Ok((net.to_owned(), self.copper_among(net, all, &far)?))).collect()
    }
    /// Pads and vias of `net` that are right here: whether one of the block is, and whether another.
    fn landed(&self, net: &str, layer: &str, p: XY, moved: &HashSet<u64>) -> R<[bool; 2]> {
        let on: Vec<i32> = self.layers.iter().filter(|l| l.copper && l.name == layer).map(|l| l.id).collect();
        let (x, y) = key(p);
        let hits = read(16, |out, n, want| unsafe { api().kb_hit_test(self.h, x, y, 1, on.as_ptr(), on.len(), out, n, want) })?;
        let mut out = [false; 2];
        for i in hits {
            let (t, id) = (self.items[i as usize], self.ids[i as usize]);
            if matches!(t.kind, KB_ITEM_PAD | KB_ITEM_VIA) && self.text_at(t.net_off, t.net_len)? == net {
                out[usize::from(!moved.contains(&id))] = true;
            }
        }
        Ok(out)
    }

    /// Take hold of footprints, or of vias, tracks and footprints together. `None` for anything else.
    pub(in super::super) fn hold_block(&mut self, ids: &[u64], at: XY) -> R<Option<Held>> {
        // Texts of footprints go along without holding anything.
        let ids = &self.split_pieces(ids)?.1[..];
        if self.kind != KB_DOC_BOARD || ids.is_empty() {
            return Ok(None);
        }
        let (mut rigid, mut picked) = (HashSet::new(), vec![]);
        for &id in ids {
            match self.get(id)?.kind {
                KB_ITEM_FOOTPRINT | KB_ITEM_VIA => _ = rigid.insert(id),
                KB_ITEM_TRACK => picked.push(id),
                _ => return Ok(None),
            }
        }
        let stiff = self.whole_tunings(&picked)?;
        let selected: HashSet<u64> = picked.iter().copied().collect();
        // The pads and vias that move, by their net.
        let mut lands: HashMap<String, Vec<Land>> = HashMap::new();
        let mut nets = std::collections::BTreeSet::new();
        for (t, id) in self.items.iter().zip(&self.ids) {
            let net = || self.text_at(t.net_off, t.net_len);
            if rigid.contains(id) && matches!(t.kind, KB_ITEM_PAD | KB_ITEM_VIA) && t.net_len > 0 {
                nets.insert(net()?.to_owned());
                lands.entry(net()?.to_owned()).or_default().push(Land { at: xy(t.at_x, t.at_y), area: [t.x0, t.y0, t.x1, t.y1], layers: vec![] });
            } else if selected.contains(id) {
                nets.insert(net()?.to_owned());
            }
        }
        let copper = self.copper_of_all(&nets)?;
        let (mut runs, mut goes, mut along, mut stays) = (vec![], vec![], vec![], 0);
        for (net, copper) in &copper {
            let none = vec![];
            let lands = lands.get(net).unwrap_or(&none);
            let nearby = Nearby::new(lands);
            let near = |p: XY| { let (x, y) = key(p); nearby.about([x, y, x, y]).into_iter().filter(|l| lands[*l].holds((x, y))).map(|l| away(lands[l].at, p)).fold(f64::MAX, f64::min) };
            let own: Vec<&Strip> = copper.tracks.iter().filter(|t| selected.contains(&t.id)).collect();
            let layers: std::collections::BTreeSet<&str> = copper.tracks.iter().filter(|t| selected.contains(&t.id) || t.ends.iter().any(|e| near(*e) < f64::MAX)).map(|t| t.layer.as_str()).collect();
            // Where a pad or via of the block touches only the middle of a track, nothing ends there: it stays.
            for layer in layers {
                let web = Web::new(copper, layer, &selected);
                // Where selected tracks end that are free to move there.
                let mut carried: HashMap<At, XY> = HashMap::new();
                for t in own.iter().filter(|t| t.layer == layer) {
                    let mut free = [false; 2];
                    for (k, p) in t.ends.into_iter().enumerate() {
                        let fixed = web.on.get(&key(p)).into_iter().flatten().map(|l| self.locked(web.links[*l].id)).collect::<R<Vec<_>>>()?.contains(&true);
                        free[k] = stiff.contains(&t.id) || !fixed && !self.landed(net, layer, p, &rigid)?[1];
                        if free[k] {
                            carried.insert(key(p), p);
                        }
                    }
                    let run = |points: Vec<XY>| Run { net: net.clone(), layer: layer.into(), width: t.width, points, from: vec![t.id], rest: vec![], curve: None, holds: false };
                    match (free, t.mid) {
                        ([true, true], _) => {
                            along.push(t.id);
                            // What ends on its middle comes along too.
                            let on = |p: &XY| t.mid.is_none() && inside(*p, t.ends[0], t.ends[1]);
                            carried.extend(web.links.iter().flat_map(|l| l.ends).filter(on).map(|p| (key(p), p)));
                        }
                        ([false, false], None) => {
                            runs.push(run(t.ends.to_vec()));
                            goes.push(Goes::Side);
                        }
                        ([false, false], Some(_)) => stays += 1,
                        ([a, _], None) => {
                            runs.push(run(if a { vec![t.ends[1], t.ends[0]] } else { t.ends.to_vec() }));
                            goes.push(Goes::End);
                        }
                        ([a, _], Some(m)) => {
                            // A curve cannot follow with one end: it stays, and a straight track leads on.
                            let line = if a { [t.ends[1], m, t.ends[0]] } else { [t.ends[0], m, t.ends[1]] };
                            runs.push(Run { points: vec![line[2]; 2], from: vec![], curve: Some((t.id, onward(line))), ..run(vec![]) });
                            goes.push(Goes::End);
                        }
                    }
                }
                // Lines set off where tracks end on what moves, those in the middle of a pad first.
                let mut starts: Vec<(f64, XY, usize)> = vec![];
                for (i, l) in web.links.iter().enumerate() {
                    for e in l.ends {
                        let far = near(e);
                        if carried.contains_key(&key(e)) || far < f64::MAX && self.landed(net, layer, e, &rigid)?[0] {
                            starts.push((far, e, i));
                        }
                    }
                }
                starts.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut seen: HashSet<usize> = HashSet::new();
                for (_, at, first) in starts {
                    if seen.contains(&first) || self.locked(web.links[first].id)? {
                        continue;
                    }
                    // Another pad on the same end holds it there.
                    if !carried.contains_key(&key(at)) && self.landed(net, layer, at, &rigid)?[1] {
                        continue;
                    }
                    let (all, points) = web.line(at, first, &|p| carried.contains_key(&key(p)), &|id| self.locked(id).unwrap_or(true));
                    seen.extend(&all);
                    let end = points[points.len() - 1];
                    let [ours, theirs] = self.landed(net, layer, end, &rigid)?;
                    let ends = carried.contains_key(&key(end)) || ours && !theirs;
                    let whole = |id: u64| web.links.iter().enumerate().all(|(i, l)| l.id != id || all.contains(&i));
                    let mut from: Vec<u64> = vec![];
                    let mut line = vec![points[0]];
                    for (n, i) in all.iter().enumerate() {
                        let l = &web.links[*i];
                        if ends && (l.mid.is_some() || whole(l.id)) {
                            along.push(l.id);
                            continue;
                        }
                        if !ends && l.mid.is_some() {
                            break;
                        }
                        if ends {
                            runs.push(web.run(net, layer, vec![points[n], points[n + 1]], &[l.id], &[*i]));
                            goes.push(Goes::Whole);
                            continue;
                        }
                        from.push(l.id);
                        line.push(points[n + 1]);
                    }
                    if ends {
                        continue;
                    }
                    let l = &web.links[first];
                    if let Some(m) = l.mid {
                        let far = if key(l.ends[0]) == key(at) { l.ends[1] } else { l.ends[0] };
                        runs.push(Run { curve: Some((l.id, onward([far, m, at]))), ..web.run(net, layer, vec![at; 2], &[], &[]) });
                        runs.last_mut().expect("just put there").width = l.width;
                    } else {
                        line.reverse();
                        from.sort_unstable();
                        from.dedup();
                        runs.push(web.run(net, layer, line, &from, &all));
                    }
                    goes.push(Goes::End);
                }
            }
        }
        along.sort_unstable();
        along.dedup();
        let moved: Vec<u64> = ids.iter().copied().filter(|id| rigid.contains(id)).chain(along).collect();
        let all: HashSet<u64> = moved.iter().copied().collect();
        // Nothing of it is in its own way: pads and footprints, tracks and vias.
        let mut own = vec![];
        for (t, _) in self.items.iter().zip(&self.ids).filter(|(t, id)| all.contains(id) && (t.uuid_hi, t.uuid_lo) != (0, 0)) {
            own.push(uuid_text(t.uuid_hi, t.uuid_lo));
        }
        for id in runs.iter().flat_map(|r: &Run| &r.from) {
            own.push(self.uuid(*id)?);
        }
        let drawn = self.drawn()?;
        let solid = self.taken_apart(&drawn, &all, &[KB_ITEM_PAD, KB_ITEM_VIA])?;
        let lines = self.taken_apart(&drawn, &all, &[KB_ITEM_TRACK])?;
        let net = nets.first().cloned().unwrap_or_default();
        let board = self.folder.join(format!("{}.kicad_pcb", self.project));
        self.load_rules(&board, &net)?;
        let (project, dru) = self.rules.texts();
        let rules = [project.to_owned(), dru.to_owned()];
        // The engine gets a board ready for questions once for each state of it, 0.4 s on a big one.
        // Better now than in the middle of the drag. What it answers does not matter yet.
        if let Some(run) = runs.iter().find(|r| r.points.windows(2).any(|w| key(w[0]) != key(w[1]))) {
            let w = run.points.windows(2).find(|w| key(w[0]) != key(w[1])).expect("just found");
            let leg = json!({ "a": super::super::routing::at_nm(w[0])?, "b": super::super::routing::at_nm(w[1])?, "trace": { "net": 1, "width": units(run.width)?, "layers": self.mask(&run.layer)? } });
            let _ = self.ask_route("route.board_hits", &run.net, &[leg], 0.);
        }
        let named = |i: usize| Some(&self.items[i]).filter(|t| (t.uuid_hi, t.uuid_lo) != (0, 0)).map(|t| uuid_text(t.uuid_hi, t.uuid_lo));
        let rigid: Option<Vec<String>> = (0..self.items.len()).filter(|i| all.contains(&self.ids[*i]) && matches!(self.items[*i].kind, KB_ITEM_PAD | KB_ITEM_VIA | KB_ITEM_TRACK)).map(named).collect();
        let going = runs.iter().flat_map(|r| &r.from).map(|id| self.uuid(*id)).collect::<R<Vec<_>>>()?;
        let mut rigid = rigid.map(|moved| Rigid { moved, going, before: HashSet::new(), stuck: Default::default(), rules: rules.clone() });
        rigid = match rigid {
            // An older engine does not know the question, and one that cannot read the project does not answer it.
            Some(r) => self.rigid_hits(&r, &r.moved, [0.; 2]).ok().flatten().map(|before| Rigid { before, ..r }),
            None => None,
        };
        let block = Block { at, moved, goes, solid, lines, drawn, gaps: RefCell::default(), stays, rigid };
        Ok(Some(Held { net, runs, grip: Grip::Block(block), own, gaps: HashMap::new(), free: false, stack: false }))
    }
    fn drawn(&self) -> R<Drawn> {
        let prims = read(1 << 16, |p, n, want| unsafe { api().kb_scene_prims(self.h, p, n, want) })?;
        let points = read(1 << 16, |p, n, want| unsafe { api().kb_scene_points(self.h, p, n, want) })?;
        let named = self.items.iter().enumerate().filter(|(_, t)| (t.uuid_hi, t.uuid_lo) != (0, 0)).map(|(i, t)| ((t.uuid_hi, t.uuid_lo), i as u32)).collect();
        Ok(Drawn { revision: self.rev, all: std::rc::Rc::new((prims, points)), near: RefCell::default(), named: std::rc::Rc::new(named), bored: RefCell::default(), apart: RefCell::default() })
    }
    /// The copper of these items, taken apart, by its net.
    fn taken_apart(&self, drawn: &Drawn, ids: &HashSet<u64>, kinds: &[u32]) -> R<Vec<(String, Vec<Stroke>)>> {
        let mut out: BTreeMap<&str, Vec<Stroke>> = BTreeMap::new();
        for (t, _) in self.items.iter().zip(&self.ids).filter(|(t, id)| ids.contains(id) && kinds.contains(&t.kind)) {
            out.entry(self.text_at(t.net_off, t.net_len)?).or_default().extend(self.apart_of(&drawn.all, t)?);
        }
        Ok(out.into_iter().map(|(n, s)| (n.to_owned(), s)).collect())
    }
    fn apart_of(&self, all: &Prims, t: &Raw) -> R<Vec<Stroke>> {
        self.shapes_of(all, t, false)
    }
    /// With `bores` the holes of plated pads and vias as well.
    fn shapes_of(&self, (prims, points): &Prims, t: &Raw, bores: bool) -> R<Vec<Stroke>> {
        let bit = |id: i32| self.layers.iter().any(|l| l.copper && l.id == id && (0..64).contains(&id)).then(|| 1u64 << id);
        let every = || self.layers.iter().filter_map(|l| bit(l.id)).sum();
        let own = slice(prims, t.first_prim, t.prim_count)?;
        let edge = t.kind == KB_ITEM_GRAPHIC;
        let plated = own.iter().any(|p| bit(p.layer).is_some());
        let mut out: Vec<Stroke> = vec![];
        for p in own {
            let (layers, hole) = match bit(p.layer) {
                Some(l) if p.flags & KB_FLAG_HOLE == 0 => (l, false),
                // A bare hole keeps copper away on every layer, and so does the edge of the board.
                None if (!plated || bores) && (p.layer == KB_LAYER_HOLE as i32 || edge) => (every(), !edge),
                _ => continue,
            };
            let (a, b, width) = (xy(p.x0, p.y0), xy(p.x1, p.y1), mm(p.width));
            let one = |ends: [XY; 2], width: f64| Stroke { ends, width, layers, hole };
            let along = |line: &[XY]| line.windows(2).map(|w| one([w[0], w[1]], width)).collect::<Vec<_>>();
            let made = match p.kind {
                KB_PRIM_LINE => vec![one([a, b], width)],
                KB_PRIM_CIRCLE if edge => {
                    let round: Vec<XY> = (0..=64).map(|i| (f64::from(i) * std::f64::consts::TAU / 64.).sin_cos()).map(|(s, c)| [a[0] + b[0] * c, a[1] + b[0] * s]).collect();
                    along(&round)
                }
                KB_PRIM_CIRCLE => vec![one([a, a], 2. * b[0])],
                KB_PRIM_ARC => along(&super::super::arc_drag::curve([a, b, xy(p.x2, p.y2)])),
                KB_PRIM_POLYGON | KB_PRIM_POLYLINE => {
                    let mut line: Vec<XY> = slice(points, p.first, p.count)?.iter().map(|q| xy(q.x, q.y)).collect();
                    if p.kind == KB_PRIM_POLYLINE {
                        along(&line)
                    } else if edge {
                        line.extend(line.first().copied());
                        along(&line)
                    } else {
                        filled(&line, layers).into_iter().map(|s| Stroke { hole, ..s }).collect()
                    }
                }
                _ => continue,
            };
            // The same shape on several layers is looked at once.
            for s in made {
                match out.iter_mut().find(|o| (o.ends, o.width, o.hole) == (s.ends, s.width, s.hole)) {
                    Some(o) => o.layers |= s.layers,
                    None => out.push(s),
                }
            }
        }
        out.retain(|s| s.width > 0. || edge);
        Ok(out)
    }

    /// What of the board is about this area and may be in the way, and the boxes around it.
    fn about(&self, own: &HashSet<u64>, area: [f64; 4]) -> R<Vec<(u32, [f64; 4])>> {
        let (x, y) = key([(area[0] + area[2]) / 2., (area[1] + area[3]) / 2.]);
        let reach = ((area[2] - area[0]).hypot(area[3] - area[1]) / 2. * 1e6) as i64;
        let edge = self.layers.iter().find(|l| l.name == "Edge.Cuts").map(|l| l.id);
        let on: Vec<i32> = self.layers.iter().filter(|l| l.copper).map(|l| l.id).chain(edge).chain([KB_LAYER_HOLE as i32]).collect();
        let hits = read(1 << 12, |p, n, want| unsafe { api().kb_hit_test(self.h, x, y, reach, on.as_ptr(), on.len(), p, n, want) })?;
        let mut out = vec![];
        for i in hits {
            let (t, id) = (self.items[i as usize], self.ids[i as usize]);
            // Pours make room by themselves; an area without a net may be one that keeps tracks out.
            let counts = match t.kind {
                KB_ITEM_FOOTPRINT | KB_ITEM_GROUP | KB_ITEM_DIMENSION => false,
                KB_ITEM_ZONE => t.net_len == 0,
                _ => true,
            };
            if counts && !own.contains(&id) {
                out.push((i, [t.x0, t.y0, t.x1, t.y1].map(|v| mm(v))));
            }
        }
        Ok(out)
    }
    fn least(&self) -> Least {
        let project: Value = serde_json::from_str(self.rules.texts().0).unwrap_or_default();
        let of = |k: &str, usual: f64| project.pointer(&format!("/board/design_settings/rules/{k}")).and_then(Value::as_f64).unwrap_or(usual);
        Least { copper: of("min_clearance", 0.), edge: of("min_copper_edge_clearance", 0.5), hole: of("min_hole_clearance", 0.25) }
    }
    /// What comes too close to what when all of it is moved by this much, by their UUIDs. None where
    /// the engine cannot say: an older one, a project that it does not read, or pads without a UUID.
    fn rigid_hits(&mut self, rigid: &Rigid, some: &[String], by: XY) -> R<Option<HashSet<(String, String)>>> {
        let [project, rules] = &rigid.rules;
        if project.is_empty() || some.is_empty() {
            return Ok(None);
        }
        // The rest of what moves is not in the way of these.
        let going: Vec<&String> = rigid.going.iter().chain(rigid.moved.iter().filter(|_| some.len() < rigid.moved.len())).collect();
        let ask = json!({
            "uuids": some, "going": going, "dx": units(by[0])?, "dy": units(by[1])?, "project": project, "rules": rules,
            "copper": 0, "edge": 0, "hole": 0, "cached_pours": false, "slack": 500,
        });
        let text = self.zone_read("route.moved_hits", &ask)?;
        let found: Value = serde_json::from_str(&text).map_err(|e| format!("Invalid Blood reply: {e}"))?;
        let name = |h: &Value, k: &str| h[k].as_str().map(str::to_owned);
        Ok(found.as_array().and_then(|a| a.iter().map(|h| name(h, "item").zip(name(h, "uuid"))).collect()))
    }
    /// What of the block comes closer to something that it was too close to from the start, whatever
    /// rule it is that they break. One that cannot be measured, as a keepout, counts as closer.
    fn closer(&self, block: &Block, by: XY, pairs: &HashSet<(String, String)>) -> R<Option<String>> {
        for pair in pairs {
            let (ours, theirs) = pair;
            let of = |uuid: &str| -> R<std::rc::Rc<Vec<Stroke>>> {
                let Some(i) = uuid_words(uuid).and_then(|k| block.drawn.named.get(&k)) else { return Ok(Default::default()) };
                if let Some(known) = block.drawn.bored.borrow().get(i) {
                    return Ok(known.clone());
                }
                let t = self.items[*i as usize];
                let made = std::rc::Rc::new(if t.kind == KB_ITEM_ZONE { vec![] } else { self.shapes_of(&block.drawn.all, &t, true)? });
                block.drawn.bored.borrow_mut().insert(*i, made.clone());
                Ok(made)
            };
            let (ours, theirs) = (of(ours)?, of(theirs)?);
            // Copper and holes each for themselves: which of them it is about is not said.
            let least = |by: XY, holes: [bool; 2]| {
                let mut gap: Option<f64> = None;
                for a in ours.iter().filter(|a| a.hole == holes[0]).map(|a| a.by(by)) {
                    for b in theirs.iter().filter(|b| b.hole == holes[1] && a.layers & b.layers != 0) {
                        let one = a.gap(b);
                        gap = Some(gap.map_or(one, |g| g.min(one)));
                    }
                }
                gap
            };
            let each = |by: XY| [[false, false], [false, true], [true, false], [true, true]].map(|h| least(by, h));
            let was = *block.drawn.apart.borrow_mut().entry(pair.clone()).or_insert_with(|| each([0.; 2]));
            let now = each(by);
            if was.iter().all(Option::is_none) || was.iter().zip(now).any(|(was, now)| was.zip(now).is_some_and(|(was, now)| now < was - 2e-6)) {
                return Ok(Some(pair.0.clone()));
            }
        }
        Ok(None)
    }
    /// Whether pads and vias that move keep away from what stays, by the net classes and the board's limits.
    fn solid_fits(&mut self, block: &Block, by: XY, near: &dyn Fn(&Stroke) -> Vec<u32>) -> R<bool> {
        let least = self.least();
        for (net, strokes) in &block.solid {
            for was in strokes {
                let now = was.by(by);
                for i in near(&now) {
                    let t = self.items[i as usize];
                    let on_edge = t.kind == KB_ITEM_GRAPHIC;
                    if on_edge && t.layer != self.layers.iter().find(|l| l.name == "Edge.Cuts").map_or(-1, |l| l.id) || !matches!(t.kind, KB_ITEM_GRAPHIC | KB_ITEM_PAD | KB_ITEM_VIA | KB_ITEM_TRACK) {
                        continue;
                    }
                    let other = self.text_at(t.net_off, t.net_len)?.to_owned();
                    if !on_edge && other == *net && !net.is_empty() {
                        continue;
                    }
                    let known = block.drawn.near.borrow().get(&i).cloned();
                    let theirs = match known {
                        Some(s) => s,
                        None => {
                            let s = std::rc::Rc::new(self.apart_of(&block.drawn.all, &t)?);
                            block.drawn.near.borrow_mut().insert(i, s.clone());
                            s
                        }
                    };
                    for o in theirs.iter().filter(|o| o.layers & now.layers != 0) {
                        let gap = now.gap(o);
                        // Farther than any clearance is not worth asking for one.
                        if gap > NEAR {
                            continue;
                        }
                        let mut need = if on_edge { least.edge } else { least.copper.max(self.gap_of(block, net)?).max(self.gap_of(block, &other)?) };
                        if now.hole || o.hole {
                            need = least.hole;
                        }
                        // What was as close before is no worse.
                        if gap < need - SLACK && gap < was.gap(o) - 2e-6 {
                            return Ok(false);
                        }
                    }
                }
            }
        }
        Ok(true)
    }
    /// Whether the block, and the tracks that follow it, have room with the cursor at `to`.
    fn block_fits(&mut self, held: &Held, block: &Block, lines: &[Vec<XY>], to: XY) -> R<bool> {
        let fresh;
        let block = if block.drawn.revision == self.rev { block } else {
            // Someone else changed the board meanwhile.
            fresh = Block { drawn: self.drawn()?, ..block.clone() };
            &fresh
        };
        let by = [to[0] - block.at[0], to[1] - block.at[1]];
        // What follows is on new ground where it does not lie on itself.
        let mut follows: Vec<(&str, Vec<Stroke>, Vec<Stroke>)> = vec![];
        for (run, line) in held.runs.iter().zip(lines) {
            let layers = self.mask(&run.layer)?;
            let strokes = |line: &[XY]| line.windows(2).filter(|w| key(w[0]) != key(w[1])).map(|w| Stroke { ends: [w[0], w[1]], width: run.width, layers, hole: false }).collect::<Vec<_>>();
            let new = line.windows(2).filter(|w| !run.points.windows(2).any(|o| on_run(w[0], o) && on_run(w[1], o)));
            follows.push((&run.net, new.flat_map(strokes).collect(), strokes(&run.points)));
        }
        let there = |all: &[(String, Vec<Stroke>)]| all.iter().map(|(n, s)| (n.clone(), s.iter().map(|s| s.by(by)).collect::<Vec<_>>())).collect::<Vec<_>>();
        let (solid, tracks) = (there(&block.solid), there(&block.lines));
        let drawn = || tracks.iter().map(|m| (m.0.as_str(), &m.1)).chain(follows.iter().map(|f| (f.0, &f.1)));
        let every = || solid.iter().map(|m| (m.0.as_str(), &m.1)).chain(drawn());
        let Some(area) = every().flat_map(|m| m.1).map(|s| s.area(NEAR)).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]) else { return Ok(true) };
        let own: HashSet<u64> = block.moved.iter().chain(held.runs.iter().flat_map(|r| &r.from)).copied().collect();
        // Only what comes near something is asked about.
        let about = self.about(&own, area)?;
        let squares = |[x, y, r, b]: [f64; 4]| (x.floor() as i64..=r.floor() as i64).flat_map(move |x| (y.floor() as i64..=b.floor() as i64).map(move |y| (x, y)));
        let clip = |b: [f64; 4]| [b[0].max(area[0]), b[1].max(area[1]), b[2].min(area[2]), b[3].min(area[3])];
        let mut there: HashMap<At, Vec<usize>> = HashMap::new();
        about.iter().enumerate().for_each(|(i, (_, b))| squares(clip(*b)).for_each(|s| there.entry(s).or_default().push(i)));
        let close = |s: &Stroke| squares(s.area(NEAR)).any(|q| there.get(&q).is_some_and(|l| l.iter().any(|i| meet(s.area(NEAR), about[*i].1))));
        let beside = |s: &Stroke| {
            let area = s.area(NEAR);
            let mut out: Vec<usize> = squares(area).filter_map(|q| there.get(&q)).flatten().copied().filter(|i| meet(area, about[*i].1)).collect();
            out.sort_unstable();
            out.dedup();
            out.into_iter().map(|i| about[i].0).collect()
        };
        let by_engine = block.rigid.is_some();
        let fits = match &block.rigid {
            // It could say so where all was as it is.
            Some(r) => {
                // First those that something was in the way of last time, then all others at once.
                let first = r.stuck.get().min(r.moved.len() / PORTION) * PORTION;
                let end = (first + PORTION).min(r.moved.len());
                let rest = [&r.moved[..first], &r.moved[end..]].concat();
                let mut fits = true;
                for some in [&r.moved[first..end], &rest[..]].into_iter().filter(|s| !s.is_empty()) {
                    let hits = self.rigid_hits(r, some, by)?.ok_or("What is dragged has changed meanwhile")?;
                    let new = hits.difference(&r.before).next().map(|h| h.0.clone());
                    if let Some(one) = new.map_or_else(|| self.closer(block, by, &hits), |n| Ok(Some(n)))? {
                        if let Some(k) = r.moved.iter().position(|m| *m == one) {
                            r.stuck.set(k / PORTION);
                        }
                        fits = false;
                        break;
                    }
                }
                fits
            }
            None => self.solid_fits(block, by, &beside)?,
        };
        if !fits {
            return Ok(false);
        }
        let mut ask: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
        for (net, strokes) in drawn().skip(if by_engine { tracks.len() } else { 0 }) {
            for s in strokes.iter().filter(|s| close(s)) {
                let [a, b] = s.ends;
                let leg = json!({ "a": super::super::routing::at_nm(a)?, "b": super::super::routing::at_nm(b)?, "trace": { "net": 1, "width": units(s.width)?, "layers": s.layers } });
                ask.entry(net).or_default().push(leg);
            }
        }
        // Tracks that follow have the block beside them where it is now, which the board does not know.
        for (k, (net, now, was)) in follows.iter().enumerate() {
            let others = solid.iter().zip(&block.solid).chain(tracks.iter().zip(&block.lines)).map(|(m, w)| (m.0.as_str(), &m.1, &w.1)).chain(follows[..k].iter().map(|f| (f.0, &f.1, &f.2)));
            for (other, there, before) in others.filter(|o| o.0 != *net) {
                let mut least = None;
                for s in now {
                    let area = s.area(NEAR);
                    for o in there.iter().filter(|o| o.layers & s.layers != 0 && meet(area, o.area(0.))) {
                        let gap = s.gap(o);
                        let need = match least {
                            Some(l) => l,
                            None => *least.insert(self.gap_of(block, net)?.max(self.gap_of(block, other)?)),
                        };
                        // As close as they were before is no worse.
                        let closest = || was.iter().flat_map(|a| before.iter().filter(|b| a.layers & b.layers != 0).map(move |b| a.gap(b))).fold(f64::MAX, f64::min);
                        if gap < need - SLACK && gap < closest() - 2e-6 {
                            return Ok(false);
                        }
                    }
                }
            }
        }
        for (net, path) in ask {
            let found = self.ask_route("route.board_hits", net, &path, 0.);
            if !only_own(held, &found?)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
    fn gap_of(&mut self, block: &Block, net: &str) -> R<f64> {
        if let Some(gap) = block.gaps.borrow().get(net) {
            return Ok(*gap);
        }
        let board = self.folder.join(format!("{}.kicad_pcb", self.project));
        self.load_rules(&board, net)?;
        let gap = self.rules.clearance();
        block.gaps.borrow_mut().insert(net.into(), gap);
        Ok(gap)
    }
    /// Where the block and its tracks are with the cursor at `to`. It goes there also without room.
    pub(super) fn block_lead(&mut self, held: &Held, block: &Block, to: XY, way: Way) -> R<Dragged> {
        let lines = held.laid(to);
        let clear = way == Way::Free || self.block_fits(held, block, &lines, to)?;
        let runs = held.runs.iter().zip(lines).map(|(r, l)| (r.layer.clone(), r.width, l)).collect();
        Ok(Dragged { aim: to, to, runs, clear, ..Dragged::default() })
    }
    /// Write it, with or without room.
    pub(in super::super) fn drag_block(&mut self, ids: &[u64], delta: XY) -> R<Option<Batch>> {
        let Some(held) = self.hold_block(ids, [0.; 2])? else { return Ok(None) };
        let Grip::Block(block) = &held.grip else { return Ok(None) };
        let lead = self.block_lead(&held, block, nm(delta), Way::Free)?;
        let mut batch = Batch::default();
        for id in &block.moved {
            let mut n = self.expression(self.get(*id)?)?;
            board_edits::shift(&mut n, delta);
            if ids.contains(id) {
                batch.made.push(batch.put.len());
            }
            batch.put.push(n);
        }
        batch.put.extend(self.stacks_moved(&block.moved, &|p| [p[0] + delta[0], p[1] + delta[1]])?);
        // Even when nothing of it is held afterwards, the tracks that follow are not either.
        self.write_runs(&held, &lead, ids, &mut batch)?;
        Ok(Some(batch))
    }
}
impl Web {
    fn run(&self, net: &str, layer: &str, points: Vec<XY>, from: &[u64], all: &[usize]) -> Run {
        let rest = self.links.iter().enumerate().filter(|(i, l)| from.contains(&l.id) && !all.contains(i)).map(|(_, l)| (l.id, l.ends)).collect();
        Run { net: net.into(), layer: layer.into(), width: all.first().map_or(0., |i| self.links[*i].width), points, from: from.to_vec(), rest, curve: None, holds: false }
    }
}

#[cfg(test)]
#[path = "block_drag_tests.rs"]
mod tests;
