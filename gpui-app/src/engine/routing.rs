//! Interactive routing. While a track is drawn, the engine answers from the board as it stands and
//! the project's own rules: whether the way is clear, how to go round, what would have to give way.
//! Poured copper does not count, since it is poured again afterwards.
use super::board_edits::Batch;
use super::*;
use crate::editors::sexpr::{Sexpr, num};
#[cfg(test)]
use crate::editors::tools::Leg;
use crate::editors::tools::{Lead, Pushed, Span, Start, Way};
use serde_json::json;
use std::path::Path as FilePath;

/// The project's settings and custom rules, read when a route is started.
#[derive(Default, Clone)]
pub(super) struct Rules {
    pub(super) project: String,
    dru: String,
    clearance: f64,
    /// The engine could not use them, so only the net class's clearance is kept.
    refused: bool,
    /// The least track width in nm. The engine finds no way for a thinner track, but says what is in its way.
    least_width: i64,
    /// They have been used once, so a later refusal is about the route.
    pub(super) proven: bool,
    /// What sort of via is being asked about, when it is not one that goes through.
    pub(super) via: Option<&'static str>,
}

#[derive(Clone, Copy)]
pub struct Sizes {
    pub width: f64,
    pub via: f64,
    pub drill: f64,
}

/// A net and the tracks and vias drawn on it.
pub(super) type Path<'a> = (&'a str, &'a [Value]);

pub(super) fn at_nm(p: XY) -> R<Value> {
    Ok(json!({ "x": units(p[0])?, "y": units(p[1])? }))
}
fn point_of(v: &Value) -> Option<XY> {
    Some(xy(v["x"].as_i64()?, v["y"].as_i64()?))
}
fn away(a: XY, b: XY) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}
/// The nearest point to `p` on the run from `a` to `b`.
fn onto(p: XY, a: XY, b: XY) -> XY {
    let [dx, dy] = [b[0] - a[0], b[1] - a[1]];
    let len = dx * dx + dy * dy;
    if len < 1e-12 {
        return a;
    }
    let t = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len).clamp(0., 1.);
    [a[0] + t * dx, a[1] + t * dy]
}
/// Where the lines of the grid through `grid`, or its diagonals, cross the run from `a` to `b`: the nearest place, as
/// KiCad's `PCB_GRID_HELPER::AlignToSegment`.
fn crossing(grid: XY, a: XY, b: XY) -> Option<XY> {
    let d = [b[0] - a[0], b[1] - a[1]];
    let at = |[x, y]: XY| {
        let by = d[0] * y - d[1] * x;
        let t = ((grid[0] - a[0]) * y - (grid[1] - a[1]) * x) / by;
        (by.abs() > 1e-9 && (0. ..=1.).contains(&t)).then(|| [a[0] + t * d[0], a[1] + t * d[1]])
    };
    [[1., 0.], [0., 1.], [1., 1.], [1., -1.]].into_iter().filter_map(at).min_by(|p, q| away(*p, grid).total_cmp(&away(*q, grid)))
}

impl Rules {
    pub(super) fn clearance(&self) -> f64 {
        self.clearance
    }
    /// The project's settings and custom rules, or nothing when the engine could not use them.
    pub(super) fn texts(&self) -> (&str, &str) {
        if self.refused { ("", "") } else { (&self.project, &self.dru) }
    }
}

impl Doc {
    pub(super) fn mask(&self, layer: &str) -> R<u64> {
        let l = self.layers.iter().find(|l| l.copper && l.name == layer).ok_or("Tracks run on copper layers")?;
        if (0..64).contains(&l.id) { Ok(1 << l.id) } else { Err("Unknown copper layer".into()) }
    }
    fn all_copper(&self) -> u64 {
        self.layers.iter().filter(|l| l.copper && (0..64).contains(&l.id)).map(|l| 1u64 << l.id).sum()
    }

    /// Where a track would join copper at `at`: the middle of a pad or via, or the end of a track.
    /// What is right under `at` goes before what is only near.
    /// On the middle of a track it is where the grid at `grid` crosses that.
    pub(super) fn joint(&mut self, at: XY, grid: Option<XY>, layer: Option<&str>, reach: f64, net: Option<&str>) -> R<Option<(String, XY, i32)>> {
        for near in [0., 0.25, 0.5] {
            if let Some(found) = self.joint_within(at, grid, layer, reach * near, net)? {
                return Ok(Some(found));
            }
        }
        self.joint_within(at, grid, layer, reach, net)
    }
    fn joint_within(&mut self, at: XY, grid: Option<XY>, layer: Option<&str>, reach: f64, net: Option<&str>) -> R<Option<(String, XY, i32)>> {
        let layers: Vec<i32> =
            self.layers.iter().filter(|l| l.copper && layer.is_none_or(|n| n == l.name)).map(|l| l.id).collect();
        let (x, y, r) = (units(at[0])?, units(at[1])?, units(reach)?);
        let hits = read(16, |p, n, want| unsafe {
            api().kb_hit_test(self.h, x, y, r, layers.as_ptr(), layers.len(), p, n, want)
        })?;
        let mut track = None;
        for i in hits {
            let t = self.items[i as usize];
            if t.net_len == 0 || !matches!(t.kind, KB_ITEM_PAD | KB_ITEM_TRACK | KB_ITEM_VIA) {
                continue;
            }
            let name = self.text_at(t.net_off, t.net_len)?;
            if net.is_some_and(|n| n != name) {
                continue;
            }
            let name = name.to_owned();
            if t.kind != KB_ITEM_TRACK {
                return Ok(Some((name, xy(t.at_x, t.at_y), t.layer)));
            }
            if track.is_none() {
                let s = self.expression(t)?;
                let end = |k: &str| s.get(k).and_then(|p| Some([p.num(0)?, p.num(1)?]));
                if let (Some(a), Some(b)) = (end("start"), end("end")) {
                    let close = if away(at, a) < away(at, b) { a } else { b };
                    let p = if away(at, close) <= reach.max(0.1) { close } else if s.key() == "arc" { close } else { grid.and_then(|g| crossing(g, a, b)).unwrap_or_else(|| onto(at, a, b)) };
                    // On the nanometre, where tracks end.
                    track = Some((name, [mm(units(p[0])?), mm(units(p[1])?)], t.layer));
                }
            }
        }
        Ok(track)
    }

    /// Take up a route on the copper at `at`. A pad that is only on another layer changes to it.
    pub(super) fn route_start(&mut self, path: &FilePath, at: XY, grid: Option<XY>, layer: &str, reach: f64) -> R<Start> {
        let found = match self.joint(at, grid, Some(layer), reach, None)? {
            Some(j) => Some(j),
            None => self.joint(at, grid, None, reach, None)?,
        };
        let (net, at, on) = found.ok_or("Start on a pad, via or track that has a net")?;
        let same = self.joint(at, None, Some(layer), 1e-3, Some(&net))?.is_some();
        let layer = if same {
            layer.to_owned()
        } else {
            self.layers.iter().find(|l| l.id == on && l.copper).map_or_else(|| layer.to_owned(), |l| l.name.clone())
        };
        let mut start = Start { net, at, layer, ..Start::default() };
        let class = self.load_rules(path, &start.net)?;
        let size = |k: &str| class[k].as_i64().filter(|&v| v > 0).map(mm);
        start.width = size("track_width_nm");
        start.via_size = size("via_diameter_nm");
        start.via_drill = size("via_drill_nm");
        let one = std::iter::once(start.net.clone()).collect();
        start.micro = self.net_sizes(path, one)?.remove(&start.net).and_then(|s| s.micro);
        Ok(start)
    }
    /// Read the project's rules afresh. Gives the class of `net`, or null without a project.
    pub(super) fn load_rules(&mut self, path: &FilePath, net: &str) -> R<Value> {
        let beside = |e| std::fs::read_to_string(path.with_extension(e)).unwrap_or_default();
        let mut rules = Rules { project: beside("kicad_pro"), dru: beside("kicad_dru"), clearance: 0.2, ..Rules::default() };
        let mut class = Value::Null;
        if !rules.project.is_empty() {
            let set: Value = serde_json::from_str(&rules.project).unwrap_or_default();
            rules.least_width = set.pointer("/board/design_settings/rules/min_track_width").and_then(Value::as_f64).and_then(|w| units(w).ok()).unwrap_or(0);
            class = dispatch("pcb.query_netclass", &json!({ "project": path.with_extension("kicad_pro"), "net": net }))?;
            rules.clearance = class["clearance_nm"].as_i64().filter(|&v| v > 0).map_or(rules.clearance, mm);
        }
        self.rules = rules;
        Ok(class)
    }

    pub(super) fn ask_route(&mut self, op: &str, net: &str, path: &[Value], drill: f64) -> R<Value> {
        self.ask_route_within(op, net, path, drill, None, None)
    }
    /// What gives way to one track, both halves of a pair or more tracks at once. Null when nothing can.
    /// `going` are tracks that are taken away with it, which are not in the way.
    fn ask_shove(&mut self, halves: &[Path], drill: f64, going: &[String]) -> R<Value> {
        let (first, more) = halves.split_first().ok_or("Nothing to push for")?;
        // As many as the engine takes.
        if more.len() > 256 {
            return Ok(Value::Null);
        }
        let found = self.ask_route_within("route.board_hits", first.0, first.1, drill, Some((more, going)), None)?;
        // An engine that only knows single tracks would leave the other half out.
        let all: usize = halves.iter().map(|h| h.1.len()).sum();
        if !found.is_null() && found["path"].as_array().is_none_or(|p| p.len() != all) {
            return Ok(Value::Null);
        }
        Ok(found)
    }
    /// `room` widens the search for a way round: how far aside, in mm, and how many steps.
    fn ask_route_within(&mut self, op: &str, net: &str, path: &[Value], drill: f64, push: Option<(&[Path], &[String])>, room: Option<(f64, u32)>) -> R<Value> {
        let shove = push.is_some();
        let rules = self.rules.clone();
        // Tracks thinner than the project allows find room by their net class, and only they.
        let plain = op == "route.board_hits" && !shove;
        let thin = |p: &[Value]| !plain && p.iter().any(|l| l["trace"]["width"].as_i64().is_some_and(|w| w < rules.least_width));
        let ruled = !rules.project.is_empty() && !rules.refused && !thin(path) && !push.is_some_and(|p| p.0.iter().any(|h| thin(h.1)));
        let gap = if ruled { 0 } else { units(rules.clearance)? };
        let mut input = json!({
            "net": net, "path": path, "copper": gap, "edge": gap, "hole": gap, "cached_pours": false, "shove": shove,
        });
        if plain {
            // As much short of a clearance as KiCad's router lets pass: its DRC epsilon, in nm.
            input["slack"] = json!(500);
        }
        if let Some((_, going)) = push.filter(|p| !p.1.is_empty()) {
            input["moving"] = json!(going);
        }
        if shove {
            input["curves"] = json!(true);
        }
        match push.map(|p| p.0) {
            Some([(mate, path)]) if *mate != net => {
                input["mate_net"] = json!(mate);
                input["mate_path"] = json!(path);
            }
            Some(more) if !more.is_empty() => {
                input["mates"] = more.iter().map(|(net, path)| json!({ "net": net, "path": path })).collect();
            }
            _ => {}
        }
        if let Some((aside, steps)) = room {
            input["margin"] = json!(units(aside)?);
            input["budget"] = json!(steps);
        }
        if ruled {
            input["project"] = json!(rules.project);
            input["rules"] = json!(rules.dru);
            if let Some(sort) = rules.via {
                input["via_kind"] = json!(sort);
            }
            input["drill"] = json!(units(drill)?);
        } else if shove {
            input["drill"] = json!(units(drill)?);
        }
        match self.zone_read(op, &input) {
            Ok(text) => {
                self.rules.proven |= ruled;
                serde_json::from_str(&text).map_err(|e| format!("Invalid Blood reply: {e}"))
            }
            // How Blood says that there is no room to push.
            Err(_) if shove && (rules.proven || !ruled) => Ok(Value::Null),
            Err(_) if ruled && !rules.proven => {
                self.rules.refused = true;
                self.ask_route_within(op, net, path, drill, push, room)
            }
            Err(e) => Err(e),
        }
    }
    pub(super) fn legs(&self, points: &[XY], width: f64, mask: u64) -> R<Vec<Value>> {
        points
            .windows(2)
            .map(|p| {
                Ok(json!({ "a": at_nm(p[0])?, "b": at_nm(p[1])?, "trace": { "net": 1, "width": units(width)?, "layers": mask } }))
            })
            .collect()
    }
    pub(super) fn clear(&mut self, net: &str, path: &[Value], drill: f64) -> R<bool> {
        Ok(path.is_empty() || self.ask_route("route.board_hits", net, path, drill)?.as_array().is_some_and(|a| a.is_empty()))
    }

    /// Round what is in the way of the straight run in `whole`, as the corners after its start.
    pub(super) fn walk(&mut self, net: &str, whole: &[Value], drill: f64, room: Option<(f64, u32)>) -> R<Option<Vec<XY>>> {
        let found = self.ask_route_within("route.board_walk", net, whole, drill, None, room)?;
        Ok(found.as_array().and_then(|a| a.iter().map(|s| point_of(&s["b"])).collect()))
    }

    /// The way from `from` to `to`, or onto copper of its own net within `reach` of `raw`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn route_lead(
        &mut self, net: &str, layer: &str, sizes: Sizes, from: XY, to: XY, raw: XY, straight: bool, way: Way, reach: f64,
    ) -> R<Lead> {
        let mask = self.mask(layer)?;
        let joint = self.joint(raw, Some(to), Some(layer), reach, Some(net))?.map(|j| j.1).filter(|p| away(*p, from) > 1e-6);
        let to = joint.unwrap_or(to);
        let lead = |points: Vec<XY>, clear, pushed| Lead { points, clear, joined: joint.is_some(), pushed };
        let elbow = |straight| -> Vec<XY> {
            let mut run = vec![from];
            run.extend(crate::editors::tools::elbow45(from, to, straight));
            run
        };
        if away(from, to) < 1e-6 {
            return Ok(lead(vec![], true, vec![]));
        }
        for turn in [straight, !straight] {
            let run = elbow(turn);
            if self.clear(net, &self.legs(&run, sizes.width, mask)?, sizes.drill)? {
                return Ok(lead(run[1..].to_vec(), true, vec![]));
            }
        }
        let direct = elbow(straight);
        match way {
            Way::Free => {}
            Way::Walk | Way::Shove => {
                for turn in [straight, !straight] {
                    if way == Way::Walk {
                        break;
                    }
                    let run = elbow(turn);
                    let path = self.legs(&run, sizes.width, mask)?;
                    if let Some(pushed) = self.push_aside(&[(net, &path)], sizes.drill, &[])? {
                        return Ok(lead(run[1..].to_vec(), true, pushed));
                    }
                }
                // Round what does not give way.
                let whole = self.legs(&[from, to], sizes.width, mask)?;
                let points = self.walk(net, &whole, sizes.drill, None)?;
                if let Some(points) = points.filter(|p| p.last().is_some_and(|l| away(*l, to) < 2e-6)) {
                    return Ok(lead(points, true, vec![]));
                }
            }
        }
        Ok(lead(direct[1..].to_vec(), false, vec![]))
    }
    pub(super) fn push_aside(&mut self, halves: &[Path], drill: f64, going: &[String]) -> R<Option<Vec<Pushed>>> {
        let found = self.ask_shove(halves, drill, going)?;
        if found.is_null() { Ok(None) } else { self.pushed(&found).map(Some) }
    }
    fn pushed(&self, found: &Value) -> R<Vec<Pushed>> {
        let mut out = vec![];
        for s in found["displaced"].as_array().ok_or("Invalid shove")?.iter().chain(reshaped(found)) {
            let bits = s["trace"]["layers"].as_u64().ok_or("Invalid shove layer")?;
            let layer = self.layers.iter().find(|l| l.copper && (0..64).contains(&l.id) && bits & (1 << l.id) != 0);
            let layer = layer.ok_or("Invalid shove layer")?;
            let width = mm(s["trace"]["width"].as_i64().ok_or("Invalid shove width")?);
            let (from, to) = (point_of(&s["a"]).ok_or("Invalid shove")?, point_of(&s["b"]).ok_or("Invalid shove")?);
            out.push(Pushed { layer: layer.name.clone(), from, mid: point_of(&s["mid"]), to, width });
        }
        Ok(out)
    }

    /// Where a route joins the middle of a track, make that two tracks that end at the join, as
    /// KiCad does. Otherwise its rules check calls the new end loose.
    pub(super) fn split_at_joints(&mut self, net: &str, legs: &[crate::editors::tools::Leg], vias: &[XY], spans: &[Option<Span>], batch: &mut Batch) -> R<()> {
        let mut joints: Vec<(XY, Vec<i32>)> = vec![];
        let on = |layer: Option<&str>| -> Vec<i32> { self.layers.iter().filter(|l| l.copper && layer.is_none_or(|n| n == l.name)).map(|l| l.id).collect() };
        for leg in legs {
            for p in [leg.points.first(), leg.points.last()].into_iter().flatten() {
                joints.push((*p, on(Some(&leg.layer))));
            }
        }
        for (i, at) in vias.iter().enumerate() {
            let layers = match spans.get(i).and_then(Option::as_ref) {
                Some(span) => self.spanned(span)?.iter().map(|l| l.0).collect(),
                None => on(None),
            };
            joints.push((*at, layers));
        }
        let mut cut: HashMap<(u64, u64), (Raw, Vec<XY>)> = HashMap::new();
        for (at, layers) in joints {
            let hits = read(16, |p, n, want| unsafe {
                api().kb_hit_test(self.h, units(at[0]).unwrap_or(0), units(at[1]).unwrap_or(0), 1, layers.as_ptr(), layers.len(), p, n, want)
            })?;
            for i in hits {
                let t = self.items[i as usize];
                if t.kind == KB_ITEM_TRACK && self.text_at(t.net_off, t.net_len)? == net {
                    let points = &mut cut.entry((t.uuid_hi, t.uuid_lo)).or_insert((t, vec![])).1;
                    if !points.iter().any(|p| away(*p, at) < 2e-6) {
                        points.push(at);
                    }
                }
            }
        }
        for (_, (t, mut points)) in cut {
            let s = self.expression(t)?;
            let end = |k: &str| s.get(k).and_then(|p| Some([p.num(0)?, p.num(1)?]));
            let (Some(a), Some(b)) = (end("start"), end("end")) else { continue };
            // A point off the middle of the track touches only its edge.
            points.retain(|p| away(*p, a) > 2e-6 && away(*p, b) > 2e-6 && away(onto(*p, a, b), *p) < 2e-6);
            if s.key() != "segment" || points.is_empty() || batch.gone.iter().any(|g| (g.uuid_hi, g.uuid_lo) == (t.uuid_hi, t.uuid_lo)) {
                continue;
            }
            points.sort_by(|p, q| away(*p, a).total_cmp(&away(*q, a)));
            points.insert(0, a);
            points.push(b);
            for (i, run) in points.windows(2).enumerate() {
                let mut part = s.clone();
                *part.get_mut("start").ok_or("A track without ends")? = place("start", run[0]);
                *part.get_mut("end").ok_or("A track without ends")? = place("end", run[1]);
                if i > 0 {
                    super::placement::renew(&mut part);
                    let from = self.stable.get(&(t.uuid_hi, t.uuid_lo)).copied();
                    batch.born.extend(super::board_edits::identity(&part).map(|u| u.arg(0)).zip(from));
                }
                batch.put.push(part);
            }
        }
        Ok(())
    }

    pub(super) fn via(&self, at: XY, size: f64) -> R<Value> {
        Ok(json!({ "a": at_nm(at)?, "b": at_nm(at)?, "trace": { "net": 1, "width": units(size)?, "layers": self.all_copper() } }))
    }
    /// Whether a through via fits here.
    pub(super) fn via_fits(&mut self, net: &str, at: XY, sizes: Sizes) -> R<bool> {
        let via = self.via(at, sizes.via)?;
        let fits = self.clear(net, &[via], sizes.drill);
        self.allowed(fits, sizes.via, sizes.drill)
    }

    /// The route in `path` with what it pushes aside: the new places of what moves, and what goes.
    pub(super) fn shove(&mut self, halves: &[Path], drill: f64, going: &[String], mut put: Vec<Sexpr>) -> R<Batch> {
        let mut batch = Batch::default();
        let mut clear = true;
        for (net, path) in halves {
            clear = clear && self.clear(net, path, drill)?;
        }
        if clear {
            batch.made = (0..put.len()).collect();
            batch.put = put;
            return Ok(batch);
        }
        let found = self.ask_shove(halves, drill, going)?;
        if found.is_null() {
            return Err("Nothing here can be pushed out of the way".into());
        }
        // What was there, with the points it hung on. Those stay where they were.
        let mut old = vec![];
        for uuid in found["replaced"].as_array().ok_or("Invalid shove")? {
            let uuid = uuid.as_str().ok_or("Invalid shove")?;
            let id = uuid_words(uuid).and_then(|k| self.stable.get(&k)).ok_or("Something moved meanwhile")?;
            let raw = self.get(*id)?;
            old.push((raw, self.expression(raw)?));
        }
        batch.made = (0..put.len()).collect();
        let spot = |n: &Sexpr, k: &str| n.get(k).and_then(|p| Some([p.num(0)?, p.num(1)?]));
        let near = |a: Option<XY>, b: XY| a.is_some_and(|a| away(a, b) < 2e-6);
        let name = |n: &Sexpr| n.get("net").map(|c| c.arg(0)).unwrap_or_default();
        let moved = found["displaced"].as_array().ok_or("Invalid shove")?;
        let mut kept = std::collections::HashSet::new();
        // The engine numbers nets its own way. It says which is which, or an end that stayed put does.
        let named = found["names"].as_array().into_iter().flatten();
        let mut nets: HashMap<i64, String> =
            named.filter_map(|n| Some((n["net"].as_i64()?, n["name"].as_str()?.to_owned()))).collect();
        for s in moved {
            let code = s["trace"]["net"].as_i64().ok_or("Invalid shove net")?;
            for p in [&s["a"], &s["b"]] {
                let p = point_of(p).ok_or("Invalid shove")?;
                if let Some((_, n)) = old.iter().find(|(_, n)| near(spot(n, "start"), p) || near(spot(n, "end"), p)) {
                    nets.entry(code).or_insert_with(|| name(n));
                }
            }
        }
        for s in moved {
            let code = s["trace"]["net"].as_i64().unwrap_or(0);
            let net = nets.get(&code).ok_or("Blood pushed a track without saying which")?;
            let (a, b) = (point_of(&s["a"]).ok_or("Invalid shove")?, point_of(&s["b"]).ok_or("Invalid shove")?);
            let width = mm(s["trace"]["width"].as_i64().ok_or("Invalid shove width")?);
            let bits = s["trace"]["layers"].as_u64().ok_or("Invalid shove layer")?;
            let mut like: Vec<_> = old.iter().filter(|(_, n)| name(n) == *net).collect();
            if a == b {
                like.retain(|(t, n)| n.key() == "via" && !kept.contains(&(t.uuid_hi, t.uuid_lo)));
                like.sort_by(|x, y| {
                    let d = |n: &Sexpr| spot(n, "at").map_or(f64::MAX, |p| away(p, a));
                    d(&x.1).total_cmp(&d(&y.1))
                });
                let (t, via) = like.first().ok_or("Blood pushed an unknown via")?;
                kept.insert((t.uuid_hi, t.uuid_lo));
                let mut via = via.clone();
                *via.get_mut("at").ok_or("A via without a place")? = place("at", a);
                put.push(via);
                continue;
            }
            let layer = self.layers.iter().find(|l| l.copper && (0..64).contains(&l.id) && bits & (1 << l.id) != 0);
            let layer = layer.ok_or("Invalid shove layer")?.name.clone();
            like.retain(|(_, n)| {
                n.key() == "segment"
                    && super::exposed::copper(n).is_some_and(|l| l == layer)
                    && n.get("width").and_then(|w| w.num(0)).is_some_and(|w| (w - width).abs() < 2e-6)
            });
            // Of several the one that ran nearest: the solder mask may be open over some of them.
            let mut track = super::exposed::nearest([a, b], like.iter().map(|l| &l.1)).ok_or("Blood pushed an unknown track")?.clone();
            for (key, value) in [("start", place("start", a)), ("end", place("end", b))] {
                *track.get_mut(key).ok_or("A track without ends")? = value;
            }
            let from = super::board_edits::identity(&track).and_then(|u| self.stable.get(&uuid_words(&u.arg(0))?)).copied();
            super::placement::renew(&mut track);
            batch.born.extend(super::board_edits::identity(&track).map(|u| u.arg(0)).zip(from));
            put.push(track);
        }
        // Curves with another radius and the tracks at their ends stay what they are, elsewhere.
        for s in reshaped(&found) {
            let id = s["uuid"].as_str().and_then(uuid_words).and_then(|k| self.stable.get(&k)).ok_or("Something moved meanwhile")?;
            let mut n = self.expression(self.get(*id)?)?;
            if s["mid"].is_object() != (n.key() == "arc") {
                return Err("Blood pushed an unknown track".into());
            }
            for (key, at) in [("start", "a"), ("mid", "mid"), ("end", "b")] {
                if s[at].is_object() {
                    n.set(place(key, point_of(&s[at]).ok_or("Invalid shove")?));
                }
            }
            put.push(n);
        }
        batch.gone = old.iter().filter(|(t, _)| !kept.contains(&(t.uuid_hi, t.uuid_lo))).map(|o| o.0).collect();
        batch.put = put;
        Ok(batch)
    }
}
/// What an answer to a shove says of curves, and of the tracks they run on into.
fn reshaped(found: &Value) -> impl Iterator<Item = &Value> {
    found["reshaped"].as_array().into_iter().flatten()
}
pub(super) fn place(key: &str, p: XY) -> Sexpr {
    sexpr::list(key, p.map(num))
}

impl Document {
    pub fn route_start(&mut self, at: XY, layer: &str, reach: f64) -> Result<Start, String> {
        self.route_start_on(at, None, layer, reach)
    }
    /// The same with the place on the grid that is nearest to `at`.
    pub fn route_start_on(&mut self, at: XY, grid: Option<XY>, layer: &str, reach: f64) -> Result<Start, String> {
        let _turn = agents::person();
        self.engine.route_start(&self.path, at, grid, layer, reach)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn route_lead(
        &mut self, net: &str, layer: &str, sizes: [f64; 3], from: XY, to: XY, raw: XY, straight: bool, way: Way, reach: f64,
    ) -> Result<Lead, String> {
        let _turn = agents::person();
        let sizes = Sizes { width: sizes[0], via: sizes[1], drill: sizes[2] };
        self.engine.route_lead(net, layer, sizes, from, to, raw, straight, way, reach)
    }
    /// A via of `sizes` that goes all the way through, or else `span`.
    pub fn via_fits(&mut self, net: &str, at: XY, sizes: [f64; 3], span: Option<&Span>) -> Result<bool, String> {
        let _turn = agents::person();
        if let Some(span) = span {
            return self.engine.span_fits(net, at, span);
        }
        self.engine.via_fits(net, at, Sizes { width: sizes[0], via: sizes[1], drill: sizes[2] })
    }
}

#[cfg(test)]
#[path = "routing_tests.rs"]
mod tests;
