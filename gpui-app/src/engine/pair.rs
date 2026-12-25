//! Differential pairs on a real board: finding the other half, leaving and reaching pads side by
//! side, and asking the engine whether both traces clear what is there.
use super::board_edits::Batch;
use super::routing::Sizes;
use super::*;
use crate::editors::pair::*;
use crate::editors::tools::{Half, Pushed, Span, Way, elbow45};

/// A way off two pads that clears the board: where the traces are side by side, heading `dir`.
#[derive(Clone, Debug)]
struct Fan {
    at: XY,
    dir: XY,
    /// Without pushing anything.
    clear: bool,
}
/// The ways off the pads last asked about, so the cursor can move freely.
#[derive(Default)]
pub(super) struct Fans(Vec<(String, Vec<Fan>)>, Option<(String, PairLead)>);

/// How far a line runs straight before it bends.
const STUBS: [f64; 3] = [0., 1., 2.];
/// How many ways are checked against the board for each place of the cursor.
const TRIES: usize = 12;
/// How many ways round are looked for.
const WALKS: usize = 4;
const PATIENCE: std::time::Duration = std::time::Duration::from_millis(60);

struct Ask<'a> {
    nets: &'a Two<String>,
    layer: &'a str,
    sizes: PairSizes,
    /// The vias that it ends on.
    span: Option<&'a Span>,
    before: &'a Before,
    /// What the board asks for from a hole to copper and to another hole.
    holes: [f64; 2],
}

fn sizes_of(s: PairSizes) -> Sizes {
    Sizes { width: s.width, via: s.via, drill: s.drill }
}
fn far(a: XY, b: XY) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

impl Doc {
    /// The copper of `net` nearest to `at`: the middle of a pad or via, or the end of a track.
    fn mate(&mut self, net: &str, at: XY, layer: &str) -> R<Option<XY>> {
        let ids: Vec<i32> = self.layers.iter().filter(|l| l.copper && l.name == layer).map(|l| l.id).collect();
        let (x, y) = (units(at[0])?, units(at[1])?);
        let hits = read(64, |p, n, want| unsafe {
            api().kb_hit_test(self.h, x, y, 3_000_000, ids.as_ptr(), ids.len(), p, n, want)
        })?;
        let mut best: Option<XY> = None;
        for i in hits {
            let t = self.items[i as usize];
            if t.net_len == 0 || self.text_at(t.net_off, t.net_len)? != net {
                continue;
            }
            let ends = match t.kind {
                KB_ITEM_PAD | KB_ITEM_VIA => vec![xy(t.at_x, t.at_y)],
                KB_ITEM_TRACK => {
                    let s = self.expression(t)?;
                    ["start", "end"].iter().filter_map(|k| s.get(k).and_then(|p| Some([p.num(0)?, p.num(1)?]))).collect()
                }
                _ => continue,
            };
            for p in ends {
                if best.is_none_or(|b| far(p, at) < far(b, at)) {
                    best = Some(p);
                }
            }
        }
        Ok(best)
    }

    pub(super) fn pair_start(&mut self, path: &Path, at: XY, layer: &str, reach: f64) -> R<PairStart> {
        let start = self.route_start(path, at, None, layer, reach)?;
        let (other, positive) = partner(&start.net).ok_or_else(|| {
            format!("{} is not half of a pair. Pairs are named with + and -, or P and N, at the end", start.net)
        })?;
        let Some(mate) = self.mate(&other, start.at, &start.layer)? else {
            let known = (0..self.items.len()).any(|i| {
                let t = self.items[i];
                t.net_len > 0 && self.text_at(t.net_off, t.net_len).is_ok_and(|n| n == other)
            });
            return Err(if known {
                format!("There is no {other} beside it on {}", start.layer)
            } else {
                format!("{} is not half of a pair: there is no {other} on this board", start.net)
            });
        };
        let mut out = PairStart {
            nets: [start.net.clone(), other],
            at: [start.at, mate],
            layer: start.layer,
            via_size: start.via_size,
            via_drill: start.via_drill,
            micro: start.micro,
            ..PairStart::default()
        };
        if !positive {
            out.nets.swap(0, 1);
            out.at.swap(0, 1);
        }
        let project = path.with_extension("kicad_pro");
        if project.is_file() {
            let class = dispatch("pcb.query_netclass", &serde_json::json!({ "project": project, "net": start.net }))?;
            let size = |k: &str| class[k].as_i64().filter(|&v| v > 0).map(mm);
            out.width = size("diff_pair_width_nm");
            out.gap = size("diff_pair_gap_nm");
        }
        Ok(out)
    }

    /// Whether these traces, and the vias they end on, keep off what was drawn of the pair before:
    /// the board does not have that yet. Copper of its own net may touch, but no two holes.
    fn keeps_off(&self, ask: &Ask, vias: Option<Two>, traces: &Two<Vec<XY>>) -> R<bool> {
        let PairSizes { width, gap, .. } = ask.sizes;
        let [hole, holes] = ask.holes;
        if vias.is_none() && ask.before == &Before::default() {
            return Ok(true);
        }
        // From the middle of a via to the edge of what is beside it.
        let room = |s: &Span| (s.size / 2. + gap).max(s.drill / 2. + hole) - 3e-6;
        let off = |at: &Two, run: &Two<Vec<XY>>| (0..2).map(|i| apart(&[at[i], at[i]], &run[1 - i])).fold(f64::MAX, f64::min);
        let layers = |s: &Span| -> R<Vec<String>> { Ok(self.spanned(s)?.iter().map(|l| l.1.to_owned()).collect()) };
        let new = match vias.zip(ask.span) {
            Some((at, span)) => Some((at, span, layers(span)?)),
            None => None,
        };
        if new.as_ref().is_some_and(|(at, span, _)| off(at, traces) < room(span) + width / 2.) {
            return Ok(false);
        }
        for (at, span) in &ask.before.vias {
            let on = layers(span)?;
            if on.iter().any(|l| l == ask.layer) && off(at, traces) < room(span) + width / 2. {
                return Ok(false);
            }
            let Some((to, other, _)) = new.as_ref().filter(|n| n.2.iter().any(|l| on.contains(l))) else { continue };
            // The hole of either keeps off the copper of the other, and off its hole.
            let copper = (room(span) + other.size / 2.).max(room(other) + span.size / 2.);
            // Only two holes that are both made by laser may be closer, as in KiCad.
            let drills = if span.micro && other.micro { 0. } else { (span.drill + other.drill) / 2. + holes };
            for i in 0..2 {
                if far(at[i], to[1 - i]) < copper || at.iter().any(|a| nearer(*a, to[i], drills)) {
                    return Ok(false);
                }
            }
        }
        for (layer, was) in &ask.before.traces {
            if layer == ask.layer && (0..2).any(|i| apart(&was[i], &traces[1 - i]) < width + gap - 3e-6) {
                return Ok(false);
            }
            if new.as_ref().is_some_and(|(at, span, on)| on.contains(layer) && off(at, was) < room(span) + width / 2.) {
                return Ok(false);
            }
        }
        Ok(true)
    }
    fn hole_rules(&self) -> [f64; 2] {
        let project: Value = serde_json::from_str(self.rules.texts().0).unwrap_or(Value::Null);
        ["min_hole_clearance", "min_hole_to_hole"].map(|key| project.pointer(&format!("/board/design_settings/rules/{key}")).and_then(Value::as_f64).unwrap_or(0.))
    }

    fn pair_clear(&mut self, ask: &Ask, traces: &Two<Vec<XY>>) -> R<bool> {
        if !self.keeps_off(ask, None, traces)? {
            return Ok(false);
        }
        let mask = self.mask(ask.layer)?;
        for (net, run) in ask.nets.iter().zip(traces) {
            let legs = self.legs(run, ask.sizes.width, mask)?;
            if !self.clear(net, &legs, ask.sizes.drill)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// What gives way to both traces, and the vias they end on.
    fn pair_push(&mut self, ask: &Ask, traces: &Two<Vec<XY>>, vias: Option<Two>) -> R<Option<Vec<Pushed>>> {
        if !self.keeps_off(ask, vias, traces)? {
            return Ok(None);
        }
        let mask = self.mask(ask.layer)?;
        let mut paths = [vec![], vec![]];
        for i in 0..2 {
            paths[i] = self.legs(&traces[i], ask.sizes.width, mask)?;
            if let Some(at) = vias {
                paths[i].push(match ask.span {
                    Some(span) if self.sort(span)?.is_some() => self.span_copper(at[i], span)?,
                    _ => self.via(at[i], ask.sizes.via)?,
                });
            }
        }
        self.push_aside(&[(&ask.nets[0], &paths[0]), (&ask.nets[1], &paths[1])], ask.sizes.drill, &[])
    }

    /// The nearest clear way off two pads in each of the eight directions.
    fn fans(&mut self, ask: &Ask, ends: Two, way: Way) -> R<Vec<Fan>> {
        let key = format!("{} {way:?} {ends:?} {} {:?} {:?}", self.rev, ask.layer, ask.sizes, ask.before);
        if let Some(known) = self.fans.0.iter().find(|f| f.0 == key) {
            return Ok(known.1.clone());
        }
        let half = ask.sizes.pitch() / 2.;
        let from = middle(ends);
        let mut out = vec![];
        for i in 0..8 {
            let angle = f64::from(i) * std::f64::consts::FRAC_PI_4;
            let dir = [angle.cos(), angle.sin()];
            let off = [ends[0][0] - from[0], ends[0][1] - from[1]];
            let (ahead, across) = (dot(off, dir).abs(), dot(off, left(dir)));
            // One pad behind the other: no side to be on.
            if across.abs() < 0.3 * (ahead + across.abs()) {
                continue;
            }
            let least = ahead + (across.abs() - half).abs();
            let mut blocked = None;
            for more in [0., 0.15, 0.3, 0.5, 0.8, 1.2, 1.8, 2.5] {
                let at = plus(from, dir, least + more);
                let n = plus([0.; 2], left(dir), half * across.signum());
                let side = [plus(at, n, 1.), plus(at, n, -1.)];
                let Some(runs) = fan(ends, side, ask.sizes.pitch()) else { continue };
                if way == Way::Free || self.pair_clear(ask, &runs)? {
                    out.push(Fan { at, dir, clear: true });
                    blocked = None;
                    break;
                }
                blocked = blocked.or(Some(Fan { at, dir, clear: false }));
            }
            out.extend(blocked.filter(|_| way == Way::Shove));
        }
        if self.fans.0.len() > 7 {
            self.fans.0.remove(0);
        }
        self.fans.0.push((key, out.clone()));
        Ok(out)
    }

    /// The way on from `corners` to `to`, or onto pads of both nets near `raw`. With `vias`, it
    /// ends on two of them instead.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn pair_lead(
        &mut self, nets: &Two<String>, leg: &PairLeg, sizes: PairSizes, to: XY, raw: XY, straight: bool, way: Way, reach: f64, vias: Option<&Span>,
    ) -> R<PairLead> {
        // Vias of another kind have a size of their own.
        let sizes = vias.map_or(sizes, |s| PairSizes { via: s.size, drill: s.drill, ..sizes });
        let holes = self.hole_rules();
        let lead = self.pair_lead_to(nets, leg, sizes, to, raw, straight, way, reach, vias, holes)?;
        if lead.clear || way == Way::Free {
            return Ok(lead);
        }
        let ask = Ask { nets, layer: &leg.layer, sizes, span: vias, before: &leg.before, holes };
        if let Some(end) = lead.end.filter(|_| vias.is_none()) {
            return Ok(self.finish_alone(&ask, leg, end)?.unwrap_or(lead));
        }
        if vias.is_some() {
            let began = std::time::Instant::now();
            for near in around(to) {
                let other = self.pair_lead_to(nets, leg, sizes, near, raw, straight, way, reach, vias, holes)?;
                if other.clear {
                    return Ok(other);
                }
                if began.elapsed() > PATIENCE * 5 {
                    break;
                }
            }
            return Ok(lead);
        }
        // In a narrow place the grid may miss the middle.
        let near = self.beside_obstacles(&ask, to)?;
        let fresh = leg.corners.is_empty() && leg.alone.is_none();
        if fresh && !self.fans(&ask, leg.from, way)?.iter().any(|f| f.clear) {
            return Ok(self.start_alone(&ask, leg.from, near)?.unwrap_or(lead));
        }
        if far(near, to) > 1e-6 {
            let other = self.pair_lead_to(nets, leg, sizes, near, raw, straight, way, reach, vias, holes)?;
            if other.clear {
                return Ok(other);
            }
        }
        if fresh {
            return Ok(self.start_alone(&ask, leg.from, near)?.unwrap_or(lead));
        }
        let began = std::time::Instant::now();
        for moved in self.given_way(&ask, leg)? {
            if began.elapsed() > PATIENCE * 3 {
                break;
            }
            let other = self.pair_lead_to(nets, &moved, sizes, near, raw, straight, way, reach, vias, holes)?;
            if other.clear {
                return Ok(other);
            }
        }
        Ok(lead)
    }

    /// Each trace on its own between its pad and its side of the pair, which goes on along `on`
    /// from there. The shortest two that keep off each other.
    fn alone(&mut self, ask: &Ask, pads: Two, sides: Two, on: XY) -> R<Option<Two<Vec<XY>>>> {
        let mask = self.mask(ask.layer)?;
        let mut ways: Two<Vec<Vec<XY>>> = Default::default();
        for i in 0..2 {
            let arrives = |run: &[XY]| match run {
                [.., a, b] => toward(*a, *b).is_some_and(|d| dot(d, on) > -1e-3),
                _ => false,
            };
            for turn in [true, false] {
                let mut run = vec![pads[i]];
                run.extend(elbow45(pads[i], sides[i], turn));
                if arrives(&run) && self.clear(&ask.nets[i], &self.legs(&run, ask.sizes.width, mask)?, ask.sizes.drill)? {
                    ways[i].push(run);
                }
            }
            if ways[i].is_empty() {
                // Clear of its neighbours first, then over.
                let mut runs: Vec<(f64, Vec<XY>)> = vec![];
                for k in 0..8 {
                    let angle = f64::from(k) * std::f64::consts::FRAC_PI_4;
                    for off in [0.4, 0.7, 1., 1.4, 1.9] {
                        let out = plus(pads[i], [angle.cos(), angle.sin()], off);
                        for turn in [true, false] {
                            let mut run = vec![pads[i], out];
                            run.extend(elbow45(out, sides[i], turn));
                            let kinks = run.windows(3).any(|w| match (toward(w[0], w[1]), toward(w[1], w[2])) {
                                (Some(a), Some(b)) => dot(a, b) < -1e-3,
                                _ => false,
                            });
                            if arrives(&run) && !kinks {
                                runs.push((span(&run), run));
                            }
                        }
                    }
                }
                runs.sort_by(|a, b| a.0.total_cmp(&b.0));
                for (_, run) in runs {
                    if self.clear(&ask.nets[i], &self.legs(&run, ask.sizes.width, mask)?, ask.sizes.drill)? {
                        ways[i].push(run);
                        if ways[i].len() == 3 {
                            break;
                        }
                    }
                }
            }
            if ways[i].is_empty() {
                let whole = self.legs(&[pads[i], sides[i]], ask.sizes.width, mask)?;
                if let Some(way) = self.walk(&ask.nets[i], &whole, ask.sizes.drill, Some((3., 128)))? {
                    let mut run = vec![pads[i]];
                    run.extend(way);
                    if arrives(&run) && run.last().is_some_and(|l| far(*l, sides[i]) < 2e-6) {
                        run.pop();
                        run.push(sides[i]);
                        ways[i].push(run);
                    }
                }
            }
            if ways[i].is_empty() {
                return Ok(None);
            }
        }
        let least = ask.sizes.pitch().min(far(pads[0], pads[1])) - 2e-6;
        let mut best: Option<(f64, Two<Vec<XY>>)> = None;
        for p in &ways[0] {
            for n in &ways[1] {
                let cost = span(p) + span(n);
                if best.as_ref().is_none_or(|b| cost < b.0) && apart(p, n) >= least {
                    let both = [p.clone(), n.clone()];
                    if self.keeps_off(ask, None, &both)? {
                        best = Some((cost, both));
                    }
                }
            }
        }
        Ok(best.map(|b| b.1))
    }

    /// From pads with no way out side by side: each trace alone to `to`, or close by, where the
    /// pair begins.
    fn start_alone(&mut self, ask: &Ask, pads: Two, to: XY) -> R<Option<PairLead>> {
        let from = middle(pads);
        if far(from, to) < ask.sizes.pitch() {
            return Ok(None);
        }
        let key = format!("{} start {pads:?} {to:?} {} {:?} {:?}", self.rev, ask.layer, ask.sizes, ask.before);
        if let Some((_, lead)) = self.fans.1.as_ref().filter(|k| k.0 == key) {
            return Ok(Some(lead.clone()).filter(|l| l.clear));
        }
        let mut lead = self.start_from(ask, pads, to, PATIENCE * 4)?;
        let began = std::time::Instant::now();
        for near in ring(to, 0.25).chain(ring(to, 0.5)) {
            if lead.is_some() || began.elapsed() > PATIENCE * 8 {
                break;
            }
            lead = self.start_from(ask, pads, near, PATIENCE * 2)?;
        }
        self.fans.1 = Some((key, lead.clone().unwrap_or_default()));
        Ok(lead)
    }

    fn start_from(&mut self, ask: &Ask, pads: Two, to: XY, patience: std::time::Duration) -> R<Option<PairLead>> {
        let from = middle(pads);
        let ahead = toward(from, to).unwrap_or([1., 0.]);
        let mut ways: Vec<XY> = (0..8).map(|i| f64::from(i) * std::f64::consts::FRAC_PI_4).map(|a| [a.cos(), a.sin()]).collect();
        ways.retain(|d| dot(*d, ahead) > 0.3);
        ways.sort_by(|a, b| dot(*b, ahead).total_cmp(&dot(*a, ahead)));
        let began = std::time::Instant::now();
        let mut best: Option<(f64, PairLead)> = None;
        for d in ways {
            if best.is_some() {
                break;
            }
            let n = plus([0.; 2], left(d), ask.sizes.pitch() / 2.);
            for side in [1., -1.] {
                if began.elapsed() > patience {
                    break;
                }
                let at = [plus(to, n, side), plus(to, n, -side)];
                let Some(traces) = self.alone(ask, pads, at, d)? else { continue };
                let [p, n] = [span(&traces[0]), span(&traces[1])];
                let cost = p + n + (p - n).abs();
                if best.as_ref().is_none_or(|b| cost < b.0) {
                    best = Some((cost, PairLead { traces, clear: true, gathered: Some(at), ..PairLead::default() }));
                }
            }
        }
        Ok(best.map(|b| b.1))
    }

    /// `leg` with its last corner moved a little or left out, where the board has room for that.
    fn given_way(&mut self, ask: &Ask, leg: &PairLeg) -> R<Vec<PairLeg>> {
        let Some((last, before)) = leg.corners.split_last() else { return Ok(vec![]) };
        let mut lines: Vec<Vec<XY>> = vec![];
        for near in ring(*last, 0.25).chain(ring(*last, 0.5)) {
            // The first corner is the way off the pads, and stays.
            if let Some(b) = before.last() {
                lines.extend([true, false].map(|turn| [before, &elbow45(*b, near, turn)].concat()));
            }
        }
        if before.len() > 1 {
            lines.push(before.to_vec());
        }
        let mut out = vec![];
        for corners in lines {
            let moved = PairLeg { corners, ..leg.clone() };
            let Some(runs) = moved.traces(&moved.corners, None, ask.sizes.pitch()) else { continue };
            if self.pair_clear(ask, &runs)? {
                out.push(moved);
            }
        }
        Ok(out)
    }

    /// Onto pads the pair cannot reach side by side. When there is no way on from the last corner,
    /// the corner gives way a little: a click on the grid seldom hits the middle of a narrow place.
    fn finish_alone(&mut self, ask: &Ask, leg: &PairLeg, pads: Two) -> R<Option<PairLead>> {
        let key = format!("{} end {leg:?} {pads:?} {:?}", self.rev, ask.sizes);
        if let Some((_, lead)) = self.fans.1.as_ref().filter(|k| k.0 == key) {
            return Ok(Some(lead.clone()).filter(|l| l.clear));
        }
        let mut lead = self.finish_from(ask, leg, pads, PATIENCE * 6)?;
        if lead.is_none() {
            let began = std::time::Instant::now();
            for moved in self.given_way(ask, leg)? {
                if began.elapsed() > PATIENCE * 15 {
                    break;
                }
                lead = self.finish_from(ask, &moved, pads, PATIENCE * 3)?;
                if lead.is_some() {
                    break;
                }
            }
        }
        self.fans.1 = Some((key, lead.clone().unwrap_or_default()));
        Ok(lead)
    }

    /// Together as far as there is room, then each trace alone.
    fn finish_from(&mut self, ask: &Ask, leg: &PairLeg, pads: Two, patience: std::time::Duration) -> R<Option<PairLead>> {
        let pitch = ask.sizes.pitch();
        let (mask, wide) = (self.mask(ask.layer)?, ask.sizes.width + pitch);
        let goal = middle(pads);
        // Straight from its pads, it first has to come off them.
        let mut bases = vec![];
        if leg.corners.is_empty() {
            for f in self.fans(ask, leg.from, Way::Walk)? {
                bases.push(vec![f.at, plus(f.at, f.dir, 0.1)]);
            }
            bases.sort_by(|a, b| far(a[1], goal).total_cmp(&far(b[1], goal)));
            bases.truncate(3);
        } else {
            bases.push(leg.corners.clone());
        }
        let Some(last) = bases.first().and_then(|b| b.last()).copied() else {
            return Ok(None);
        };
        let began = std::time::Instant::now();
        let mut best: Option<(f64, PairLead)> = None;
        // From where it is now, then from nearer and nearer the pads' edge outwards.
        let mut rings: Vec<Vec<XY>> = vec![];
        for r in [0.8, 1.2, 1.8, 2.6, 3.6, 5.] {
            let mut ring: Vec<XY> = (0..8)
                .map(|i| f64::from(i) * std::f64::consts::FRAC_PI_4)
                .map(|a| snapped([goal[0] + r * a.cos(), goal[1] + r * a.sin()]))
                .filter(|p| far(*p, last) > pitch)
                .collect();
            ring.sort_by(|a, b| far(*a, last).total_cmp(&far(*b, last)));
            rings.push(ring);
        }
        rings.push(vec![last]);
        for ring in rings {
            let mut walked = false;
            for at in ring {
                if began.elapsed() > patience {
                    break;
                }
                let mut lines: Vec<Vec<XY>> = vec![];
                if far(at, last) < 1e-6 {
                    lines.extend(bases.iter().cloned());
                } else {
                    let spot = self.legs(&[at, plus(at, [1., 0.], 1e-3)], wide, mask)?;
                    if !self.clear(&ask.nets[0], &spot, ask.sizes.drill)? {
                        continue;
                    }
                    for base in &bases {
                        for turn in [true, false] {
                            lines.push([&base[..], &elbow45(base[base.len() - 1], at, turn)].concat());
                        }
                    }
                }
                // When no simple bend gets there, round what is in the way.
                let mut open = false;
                for line in &lines {
                    if let Some(runs) = leg.traces(line, None, pitch) {
                        open |= self.pair_clear(ask, &runs)?;
                    }
                }
                if !open && !walked && far(at, last) > pitch {
                    walked = true;
                    let whole = self.legs(&[last, at], wide, mask)?;
                    let way = self.walk(&ask.nets[0], &whole, ask.sizes.drill, Some((4., 256)))?;
                    if let Some(way) = way.filter(|w| w.last().is_some_and(|l| far(*l, at) < 2e-6)) {
                        lines = vec![[&bases[0][..], &way].concat()];
                    }
                }
                for line in lines {
                    let (Some(runs), Some(on)) = (leg.traces(&line, None, pitch), line.windows(2).last().and_then(|w| toward(w[0], w[1]))) else { continue };
                    if !self.pair_clear(ask, &runs)? {
                        continue;
                    }
                    let sides = [0, 1].map(|i| runs[i][runs[i].len() - 1]);
                    let Some(tails) = self.alone(ask, pads, sides, [-on[0], -on[1]])? else { continue };
                    let back = tails.map(|t| t.into_iter().rev().collect());
                    let Some(traces) = follow(&runs, &back, pitch) else { continue };
                    let [p, n] = [span(&traces[0]), span(&traces[1])];
                    let cost = p + n + (p - n).abs();
                    if best.as_ref().is_none_or(|b| cost < b.0) {
                        best = Some((cost, PairLead { traces, clear: true, end: Some(pads), ..PairLead::default() }));
                    }
                }
            }
            if best.is_some() {
                break;
            }
        }
        Ok(best.map(|b| b.1))
    }

    #[allow(clippy::too_many_arguments)]
    fn pair_lead_to(
        &mut self, nets: &Two<String>, leg: &PairLeg, sizes: PairSizes, to: XY, raw: XY, straight: bool, way: Way, reach: f64, vias: Option<&Span>, holes: [f64; 2],
    ) -> R<PairLead> {
        let ask = Ask { nets, layer: &leg.layer, sizes, span: vias, before: &leg.before, holes };
        let pitch = sizes.pitch();
        let mut end = None;
        for (i, net) in nets.iter().enumerate().filter(|_| vias.is_none()) {
            let Some((_, at, _)) = self.joint(raw, None, Some(&leg.layer), reach, Some(net))? else { continue };
            if leg.from.iter().any(|p| far(*p, at) < 1e-6) {
                continue;
            }
            if let Some(mate) = self.mate(&nets[1 - i], at, &leg.layer)?.filter(|m| leg.from.iter().all(|p| far(*p, *m) > 1e-6)) {
                end = Some(if i == 0 { [at, mate] } else { [mate, at] });
                break;
            }
        }
        let stub = |f: &Fan, k: f64| {
            let mut run = vec![f.at];
            if k > 0. {
                run.push(plus(f.at, f.dir, k * pitch));
            }
            run
        };
        // Everything it can start with, and everything it can end with.
        let starts: Vec<Vec<XY>> = if leg.corners.is_empty() {
            let fans = self.fans(&ask, leg.from, way)?;
            fans.iter().flat_map(|f| STUBS.map(|k| stub(f, k))).collect()
        } else {
            vec![leg.corners.clone()]
        };
        let ends: Vec<Vec<XY>> = match end {
            Some(ends) => {
                let fans = self.fans(&ask, ends, way)?;
                fans.iter().flat_map(|f| STUBS.map(|k| stub(f, k).into_iter().rev().collect())).collect()
            }
            None => vec![vec![to]],
        };
        let between = between_vias(&sizes, holes);
        let shape = |line: &[XY]| -> Option<(Two<Vec<XY>>, Option<Two>)> {
            // It leaves its pads the way it came off them.
            let there = if vias.is_some() {
                let [.., a, b] = line else { return None };
                let d = toward(*a, *b)?;
                let half = (sizes.via + between) / 2.;
                let centre = plus(*b, d, (half - pitch / 2.).max(0.));
                let from = [leg.from[0][0] - leg.from[1][0], leg.from[0][1] - leg.from[1][1]];
                let side = dot(from, left(toward(line[0], line[1])?)).signum();
                let n = plus([0.; 2], left(d), side * half);
                Some([plus(centre, n, 1.), plus(centre, n, -1.)].map(snapped))
            } else {
                end
            };
            Some((leg.traces(line, there, pitch)?, there))
        };
        let mut found: Vec<(f64, Vec<XY>, Two<Vec<XY>>, Option<Two>)> = vec![];
        for a in &starts {
            for b in &ends {
                for turn in [straight, !straight] {
                    let mut line = a.clone();
                    line.extend(elbow45(*a.last().unwrap_or(&to), b[0], turn));
                    line.extend(&b[1..]);
                    // The first bend belongs after the pads, not at them.
                    if leg.corners.is_empty() && line.len() > 1 {
                        let off = toward(middle(leg.from), line[0]);
                        if let (Some(off), Some(d)) = (off, toward(line[0], line[1])) {
                            if dot(off, d) < 0.999 {
                                continue;
                            }
                        }
                    }
                    if let (Some(ends), [.., y, z]) = (end, &line[..]) {
                        if let (Some(d), Some(off)) = (toward(*y, *z), toward(*z, middle(ends))) {
                            if dot(off, d) < 0.999 {
                                continue;
                            }
                        }
                    }
                    if let Some((runs, there)) = shape(&line) {
                        let (p, n) = (span(&runs[0]), span(&runs[1]));
                        let bends = crate::editors::tools::simplify(&line).len() as f64;
                        // Short first, then few bends and equal lengths. The person's posture breaks a tie.
                        let cost = (p + n) / 2. + 0.3 * bends + 0.5 * (p - n).abs() + if turn == straight { 0. } else { 0.2 };
                        found.push((cost, line, runs, there));
                    }
                }
            }
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        let kept = leg.corners.len();
        let lead = |(_, line, traces, there): (f64, Vec<XY>, Two<Vec<XY>>, Option<Two>), clear| PairLead {
            corners: line,
            traces,
            clear,
            end: there,
            gathered: None,
            pushed: vec![],
        };
        if found.is_empty() {
            return Ok(PairLead { end, ..PairLead::default() });
        }
        if way == Way::Free {
            return Ok(lead(found.remove(0), true));
        }
        for i in 0..found.len().min(TRIES) {
            if self.pair_clear(&ask, &found[i].2)? && self.vias_fit(&ask, found[i].3.filter(|_| vias.is_some()), &found[i].2)? {
                return Ok(lead(found.swap_remove(i), true));
            }
        }
        if way == Way::Shove {
            let began = std::time::Instant::now();
            for i in 0..found.len().min(TRIES) {
                if began.elapsed() > PATIENCE * 4 {
                    break;
                }
                if let Some(pushed) = self.pair_push(&ask, &found[i].2, found[i].3.filter(|_| vias.is_some()))? {
                    return Ok(PairLead { pushed, ..lead(found.swap_remove(i), true) });
                }
            }
        }
        // Round what is in the way, as one wide track between places where that has room.
        let mask = self.mask(&leg.layer)?;
        let wide = sizes.width + pitch;
        let mut ways_out = vec![];
        if kept == 0 {
            for f in self.fans(&ask, leg.from, way)?.into_iter().filter(|f| f.clear) {
                ways_out.extend(self.open(&ask, &f, wide)?);
            }
        } else {
            ways_out.push(leg.corners.clone());
        }
        let mut ways_in = vec![];
        match end {
            Some(ends) => {
                for f in self.fans(&ask, ends, way)?.into_iter().filter(|f| f.clear) {
                    ways_in.extend(self.open(&ask, &f, wide)?.map(|w| w.into_iter().rev().collect::<Vec<_>>()));
                }
            }
            None => ways_in.push(vec![to]),
        }
        let mut both: Vec<(&Vec<XY>, &Vec<XY>)> = ways_out.iter().flat_map(|a| ways_in.iter().map(move |b| (a, b))).collect();
        let reachable = |p: &(&Vec<XY>, &Vec<XY>)| far(p.0[p.0.len() - 1], p.1[0]);
        both.retain(|p| reachable(p) > pitch);
        both.sort_by(|p, q| reachable(p).total_cmp(&reachable(q)));
        let began = std::time::Instant::now();
        for (a, b) in both.into_iter().take(if end.is_some() { WALKS * 3 } else { WALKS }) {
            // The cursor is waiting. Over pads it is worth more.
            if began.elapsed() > PATIENCE * if end.is_some() { 4 } else { 1 } {
                break;
            }
            let whole = self.legs(&[a[a.len() - 1], b[0]], wide, mask)?;
            let Some(way) = self.walk(&nets[0], &whole, sizes.drill, Some((4., 256)))? else { continue };
            if way.last().is_none_or(|l| far(*l, b[0]) > 2e-6) {
                continue;
            }
            let mut line = a.clone();
            line.extend(way);
            line.extend(&b[1..]);
            let Some((runs, there)) = shape(&line) else { continue };
            if self.pair_clear(&ask, &runs)? && self.vias_fit(&ask, there.filter(|_| vias.is_some()), &runs)? {
                return Ok(lead((0., line, runs, there), true));
            }
        }
        Ok(lead(found.remove(0), false))
    }
    /// The nearest place to `at` where the pair has room, or `at` when there is none close by.
    fn beside_obstacles(&mut self, ask: &Ask, at: XY) -> R<XY> {
        let mask = self.mask(ask.layer)?;
        let wide = ask.sizes.width + ask.sizes.pitch();
        for p in std::iter::once(at).chain(around(at)) {
            let spot = self.legs(&[p, plus(p, [1., 0.], 1e-3)], wide, mask)?;
            if self.clear(&ask.nets[0], &spot, ask.sizes.drill)? {
                return Ok(p);
            }
        }
        Ok(at)
    }
    /// Straight on from a way off the pads to where one track as wide as the pair has room.
    fn open(&mut self, ask: &Ask, f: &Fan, wide: f64) -> R<Option<Vec<XY>>> {
        let mask = self.mask(ask.layer)?;
        for more in [0.3, 0.6, 1., 1.5, 2.2, 3.] {
            let p = plus(f.at, f.dir, more);
            let spot = self.legs(&[p, plus(p, f.dir, 1e-3)], wide, mask)?;
            if self.clear(&ask.nets[0], &spot, ask.sizes.drill)? {
                return Ok(Some(vec![f.at, p]));
            }
        }
        Ok(None)
    }
    fn vias_fit(&mut self, ask: &Ask, vias: Option<Two>, traces: &Two<Vec<XY>>) -> R<bool> {
        if !self.keeps_off(ask, vias, traces)? {
            return Ok(false);
        }
        for (net, at) in ask.nets.iter().zip(vias.into_iter().flatten()) {
            let fits = match ask.span {
                Some(span) if self.sort(span)?.is_some() => self.span_fits(net, at, span)?,
                _ => self.via_fits(net, at, sizes_of(ask.sizes))?,
            };
            if !fits {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Both halves as one step.
    pub(super) fn pair_batch(&mut self, halves: &Two<Half>, sizes: Sizes, shove: bool, keep_loops: bool) -> R<Batch> {
        let (mut paths, mut put) = (vec![], vec![]);
        for half in halves {
            let (net, path, nodes) = self.route(&half.legs, &half.vias, &half.spans, sizes.width, sizes.via, sizes.drill, !shove)?;
            paths.push((net, path));
            put.extend(nodes);
        }
        let mut batch = if shove {
            let both: Vec<_> = paths.iter().map(|(n, p)| (n.as_str(), &p[..])).collect();
            self.shove(&both, sizes.drill, &[], put)?
        } else {
            Batch { made: (0..put.len()).collect(), put, ..Batch::default() }
        };
        for (half, (net, _)) in halves.iter().zip(paths) {
            self.split_at_joints(&net, &half.legs, &half.vias, &half.spans, &mut batch)?;
            if !keep_loops {
                self.drop_loops(&net, &mut batch)?;
            }
        }
        Ok(batch)
    }
}
/// From the copper of one via of a pair to that of the other: the pair's gap, or more where the holes
/// have to be farther from each other or from copper, as KiCad's router reckons it. Each hole also keeps
/// off the other trace, which comes in beside it and turns off at 45 degrees just before its own via.
fn between_vias(sizes: &PairSizes, [off, holes]: [f64; 2]) -> f64 {
    let ring = (sizes.via - sizes.drill) / 2.;
    let (reach, beside) = (sizes.drill / 2. + off + sizes.width / 2., sizes.pitch() / 2.);
    // Up to the nanometre, so that rounding does not eat into it.
    let turned = if off > 0. { 2. * (reach * reach / 2. - beside * beside).max(0.).sqrt() - sizes.via + 4e-6 } else { 0. };
    sizes.gap.max(holes - 2. * ring).max(off - ring).max(turned)
}
/// Places near `at`, the nearest first.
fn around(at: XY) -> impl Iterator<Item = XY> {
    [0.05, 0.1, 0.2, 0.3, 0.45].into_iter().flat_map(move |r| ring(at, r))
}
fn ring(at: XY, r: f64) -> impl Iterator<Item = XY> {
    (0..8).map(move |i| {
        let angle = f64::from(i) * std::f64::consts::FRAC_PI_4;
        snapped([at[0] + r * angle.cos(), at[1] + r * angle.sin()])
    })
}
/// Whether two vias are nearer than this, in whole nanometres as the board has them.
fn nearer(a: XY, b: XY, least: f64) -> bool {
    let nm = |v: f64| (v * 1e6).round() as i128;
    let [x, y] = [0, 1].map(|k| nm(a[k]) - nm(b[k]));
    x * x + y * y < nm(least).pow(2)
}
/// On the nanometre, where vias sit.
fn snapped(p: XY) -> XY {
    p.map(|v| (v * 1e6).round() / 1e6)
}

impl Document {
    pub fn pair_start(&mut self, at: XY, layer: &str, reach: f64) -> Result<PairStart, String> {
        let _turn = agents::person();
        self.engine.pair_start(&self.path, at, layer, reach)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn pair_lead(
        &mut self, nets: &Two<String>, leg: &PairLeg, sizes: PairSizes, to: XY, raw: XY, straight: bool, way: Way, reach: f64, vias: Option<&Span>,
    ) -> Result<PairLead, String> {
        let _turn = agents::person();
        self.engine.pair_lead(nets, leg, sizes, to, raw, straight, way, reach, vias)
    }
}

#[cfg(test)]
#[path = "pair_tests.rs"]
mod tests;
