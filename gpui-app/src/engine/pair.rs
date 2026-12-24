//! Differential pairs on a real board: finding the other half, leaving and reaching pads side by
//! side, and asking the engine whether both traces clear what is there.
use super::board_edits::Batch;
use super::routing::Sizes;
use super::*;
use crate::editors::pair::*;
use crate::editors::tools::{Half, Way, elbow45};

/// A way off two pads that clears the board: where the traces are side by side, heading `dir`.
#[derive(Clone, Debug)]
struct Fan {
    at: XY,
    dir: XY,
}
/// The ways off the pads last asked about, so the cursor can move freely.
#[derive(Default)]
pub(super) struct Fans(Vec<(String, Vec<Fan>)>);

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
        let start = self.route_start(path, at, layer, reach)?;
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

    fn pair_clear(&mut self, ask: &Ask, traces: &Two<Vec<XY>>) -> R<bool> {
        let mask = self.mask(ask.layer)?;
        for (net, run) in ask.nets.iter().zip(traces) {
            let legs = self.legs(run, ask.sizes.width, mask)?;
            if !self.clear(net, &legs, ask.sizes.drill)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The nearest clear way off two pads in each of the eight directions.
    fn fans(&mut self, ask: &Ask, ends: Two, way: Way) -> R<Vec<Fan>> {
        let key = format!("{} {way:?} {ends:?} {} {:?}", self.rev, ask.layer, ask.sizes);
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
            for more in [0., 0.15, 0.3, 0.5, 0.8, 1.2, 1.8, 2.5] {
                let at = plus(from, dir, least + more);
                let n = plus([0.; 2], left(dir), half * across.signum());
                let side = [plus(at, n, 1.), plus(at, n, -1.)];
                let Some(runs) = fan(ends, side, ask.sizes.pitch()) else { continue };
                if way == Way::Free || self.pair_clear(ask, &runs)? {
                    out.push(Fan { at, dir });
                    break;
                }
            }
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
        &mut self, nets: &Two<String>, leg: &PairLeg, sizes: PairSizes, to: XY, raw: XY, straight: bool, way: Way, reach: f64, vias: bool,
    ) -> R<PairLead> {
        let lead = self.pair_lead_to(nets, leg, sizes, to, raw, straight, way, reach, vias)?;
        if lead.clear || (lead.end.is_some() && !vias) || way == Way::Free {
            return Ok(lead);
        }
        if vias {
            let began = std::time::Instant::now();
            for near in around(to) {
                let other = self.pair_lead_to(nets, leg, sizes, near, raw, straight, way, reach, vias)?;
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
        let near = self.beside_obstacles(&Ask { nets, layer: &leg.layer, sizes }, to)?;
        if far(near, to) < 1e-6 {
            return Ok(lead);
        }
        let other = self.pair_lead_to(nets, leg, sizes, near, raw, straight, way, reach, vias)?;
        Ok(if other.clear { other } else { lead })
    }
    #[allow(clippy::too_many_arguments)]
    fn pair_lead_to(
        &mut self, nets: &Two<String>, leg: &PairLeg, sizes: PairSizes, to: XY, raw: XY, straight: bool, way: Way, reach: f64, vias: bool,
    ) -> R<PairLead> {
        let ask = Ask { nets, layer: &leg.layer, sizes };
        let pitch = sizes.pitch();
        let mut end = None;
        for (i, net) in nets.iter().enumerate().filter(|_| !vias) {
            let Some((_, at, _)) = self.joint(raw, Some(&leg.layer), reach, Some(net))? else { continue };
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
        let shape = |line: &[XY]| -> Option<(Two<Vec<XY>>, Option<Two>)> {
            // It leaves its pads the way it came off them.
            let there = if vias {
                let [.., a, b] = line else { return None };
                let d = toward(*a, *b)?;
                let half = (sizes.via + sizes.gap) / 2.;
                let centre = plus(*b, d, (half - pitch / 2.).max(0.));
                let from = [leg.from[0][0] - leg.from[1][0], leg.from[0][1] - leg.from[1][1]];
                let side = dot(from, left(toward(line[0], line[1])?)).signum();
                let n = plus([0.; 2], left(d), side * half);
                Some([plus(centre, n, 1.), plus(centre, n, -1.)].map(snapped))
            } else {
                end
            };
            Some((traces(leg.from, line, there, pitch)?, there))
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
            corners: line[kept..].to_vec(),
            traces,
            clear,
            end: there,
        };
        if found.is_empty() {
            return Ok(PairLead::default());
        }
        if way == Way::Free {
            return Ok(lead(found.remove(0), true));
        }
        for i in 0..found.len().min(TRIES) {
            if self.pair_clear(&ask, &found[i].2)? && self.vias_fit(&ask, found[i].3.filter(|_| vias))? {
                return Ok(lead(found.swap_remove(i), true));
            }
        }
        // Round what is in the way, as one wide track between places where that has room.
        let mask = self.mask(&leg.layer)?;
        let wide = sizes.width + pitch;
        let mut ways_out = vec![];
        if kept == 0 {
            for f in self.fans(&ask, leg.from, way)? {
                ways_out.extend(self.open(&ask, &f, wide)?);
            }
        } else {
            ways_out.push(leg.corners.clone());
        }
        let mut ways_in = vec![];
        match end {
            Some(ends) => {
                for f in self.fans(&ask, ends, way)? {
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
        for (a, b) in both.into_iter().take(WALKS) {
            // The cursor is waiting.
            if began.elapsed() > PATIENCE {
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
            if self.pair_clear(&ask, &runs)? && self.vias_fit(&ask, there.filter(|_| vias))? {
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
    fn vias_fit(&mut self, ask: &Ask, vias: Option<Two>) -> R<bool> {
        for (net, at) in ask.nets.iter().zip(vias.into_iter().flatten()) {
            if !self.via_fits(net, at, sizes_of(ask.sizes))? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Both halves as one step.
    pub(super) fn pair_batch(&mut self, halves: &Two<Half>, sizes: Sizes) -> R<Batch> {
        let mut batch = Batch::default();
        for half in halves {
            let (net, _, nodes) = self.route(&half.legs, &half.vias, sizes.width, sizes.via, sizes.drill, true)?;
            let first = batch.put.len();
            batch.made.extend(first..first + nodes.len());
            batch.put.extend(nodes);
            self.split_at_joints(&net, &half.legs, &half.vias, &mut batch)?;
        }
        Ok(batch)
    }
}
/// Places near `at`, the nearest first.
fn around(at: XY) -> impl Iterator<Item = XY> {
    [0.05, 0.1, 0.2, 0.3, 0.45].into_iter().flat_map(move |ring| {
        (0..8).map(move |i| {
            let angle = f64::from(i) * std::f64::consts::FRAC_PI_4;
            snapped([at[0] + ring * angle.cos(), at[1] + ring * angle.sin()])
        })
    })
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
        &mut self, nets: &Two<String>, leg: &PairLeg, sizes: PairSizes, to: XY, raw: XY, straight: bool, way: Way, reach: f64, vias: bool,
    ) -> Result<PairLead, String> {
        let _turn = agents::person();
        self.engine.pair_lead(nets, leg, sizes, to, raw, straight, way, reach, vias)
    }
}

#[cfg(test)]
#[path = "pair_tests.rs"]
mod tests;
