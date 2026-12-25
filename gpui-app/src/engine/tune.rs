//! Length tuning on a real board: how long a net is, as KiCad counts it, and room for bumps.
use super::*;
use super::board_edits::Batch;
use super::review::Copper;
use crate::editors::pair::{apart, partner, span};
use crate::editors::sexpr::{self, Sexpr, num};
use crate::editors::pair::Two;
use crate::editors::tune::{Beside, Mate, TuneSpec, Tuned, bumps};

/// What was measured of a net, until the board changes.
#[derive(Default)]
pub(super) struct Measured {
    key: (u64, String),
    now: f64,
    partner: Option<(String, f64)>,
}
/// How long the cursor waits for a place.
const PATIENCE: std::time::Duration = std::time::Duration::from_millis(90);
/// Further apart than this, in mm, two tracks are no pair.
const REACH: f64 = 3.;

type Uuid = (u64, u64);
fn uuid_of(t: &Raw) -> Uuid {
    (t.uuid_hi, t.uuid_lo)
}

fn ends(s: &Sexpr) -> Option<[XY; 2]> {
    let end = |k: &str| s.get(k).and_then(|p| Some([p.num(0)?, p.num(1)?]));
    Some([end("start")?, end("end")?])
}
/// The length of an arc through three points.
fn arc(a: XY, m: XY, b: XY) -> f64 {
    let (ab, am, mb) = (span(&[a, b]), span(&[a, m]), span(&[m, b]));
    let area = ((m[0] - a[0]) * (b[1] - a[1]) - (m[1] - a[1]) * (b[0] - a[0])).abs() / 2.;
    if area < 1e-9 {
        return am + mb;
    }
    let r = ab * am * mb / (4. * area);
    2. * r * ((am / (2. * r)).clamp(-1., 1.).asin() + (mb / (2. * r)).clamp(-1., 1.).asin())
}

impl Doc {
    /// Where each copper layer begins and ends, from the top of the board, from the stackup or spread over the thickness.
    pub(super) fn depths(&mut self) -> R<Vec<(i32, f64, f64)>> {
        let copper: Vec<(i32, String)> = self.layers.iter().filter(|l| l.copper).map(|l| (l.id, l.name.clone())).collect();
        let text = crate::engine::decode_snapshot(self.render()?)?;
        let list = |key: &str| -> Option<Sexpr> {
            let from = text.find(&format!("({key}"))?;
            let (mut open, mut quoted, mut escaped) = (0, false, false);
            for (i, c) in text[from..].char_indices() {
                match c {
                    _ if escaped => escaped = false,
                    '\\' if quoted => escaped = true,
                    '"' => quoted = !quoted,
                    '(' if !quoted => open += 1,
                    ')' if !quoted => {
                        open -= 1;
                        if open == 0 {
                            return sexpr::parse(&text[from..from + i + 1]).ok();
                        }
                    }
                    _ => {}
                }
            }
            None
        };
        let mut out = vec![];
        if let Some(stack) = list("stackup") {
            let mut at = 0.;
            for l in stack.all("layer") {
                let thick = l.all("thickness").filter_map(|t| t.num(0)).sum::<f64>();
                if let Some((id, _)) = copper.iter().find(|c| c.1 == l.arg(0)) {
                    out.push((*id, at, at + thick));
                }
                if copper.iter().any(|c| c.1 == l.arg(0)) || !out.is_empty() {
                    at += thick;
                }
            }
        }
        if out.len() != copper.len() {
            let thick = list("general").and_then(|g| g.get("thickness")?.num(0)).unwrap_or(1.6);
            // F.Cu, the inner layers, then B.Cu.
            let mut order: Vec<i32> = copper.iter().map(|c| c.0).collect();
            order.sort_by_key(|&id| if id == 2 { i32::MAX } else { id });
            let step = thick / (order.len().max(2) - 1) as f64;
            out = order.into_iter().enumerate().map(|(i, id)| (id, i as f64 * step, i as f64 * step)).collect();
        }
        Ok(out)
    }

    /// Tracks, and vias as far as the net uses them.
    pub(super) fn net_length(&mut self, net: &str) -> R<f64> {
        let mut items = vec![];
        for (i, t) in self.items.iter().enumerate() {
            if t.net_len > 0 && matches!(t.kind, KB_ITEM_TRACK | KB_ITEM_VIA) && self.text_at(t.net_off, t.net_len)? == net {
                items.push(i);
            }
        }
        let depths = if items.iter().any(|&i| self.items[i].kind == KB_ITEM_VIA) { self.depths()? } else { vec![] };
        self.lengths(net, &items, &depths, None).map(|(tracks, vias)| tracks + vias)
    }
    /// The length of these tracks of `net`, and how far its current goes down these vias. Without
    /// the net's `pads`, the board is searched for them.
    pub(super) fn lengths(&mut self, net: &str, items: &[usize], depths: &[(i32, f64, f64)], pads: Option<&[Copper]>) -> R<(f64, f64)> {
        let (mut tracks, mut down) = (0., 0.);
        let mut touched: Vec<(i32, XY)> = vec![];
        let mut vias = vec![];
        for &i in items {
            let t = self.items[i];
            let s = self.expression(t)?;
            if t.kind == KB_ITEM_VIA {
                vias.push((xy(t.at_x, t.at_y), s.get("size").and_then(|s| s.num(0)).unwrap_or(0.) / 2.));
                continue;
            }
            let Some([a, b]) = ends(&s) else { continue };
            tracks += match s.get("mid").and_then(|p| Some([p.num(0)?, p.num(1)?])) {
                Some(m) => arc(a, m, b),
                None => span(&[a, b]),
            };
            touched.extend([(t.layer, a), (t.layer, b)]);
        }
        for (v, ring) in vias {
            // Tracks that end on it and pads it sits in. One that only passes does not count.
            let mut used = vec![];
            for d in depths {
                if touched.iter().any(|(l, p)| *l == d.0 && span(&[*p, v]) < ring) {
                    used.push(*d);
                    continue;
                }
                if let Some(pads) = pads {
                    if pads.iter().any(|p| p.layer == d.0 && p.holds(v, 0., None)) {
                        used.push(*d);
                    }
                    continue;
                }
                let hits = read(16, |p, n, want| unsafe {
                    api().kb_hit_test(self.h, units(v[0]).unwrap_or(0), units(v[1]).unwrap_or(0), 1, &d.0, 1, p, n, want)
                })?;
                for i in hits {
                    let t = self.items[i as usize];
                    if t.kind == KB_ITEM_PAD && self.text_at(t.net_off, t.net_len)? == net {
                        used.push(*d);
                        break;
                    }
                }
            }
            // From the top of the upper track to the bottom of the lower one.
            if used.iter().any(|d| d.0 != used[0].0) {
                let top = used.iter().map(|d| d.1).fold(f64::MAX, f64::min);
                down += used.iter().map(|d| d.2).fold(0., f64::max) - top;
            }
        }
        Ok((tracks, down))
    }

    /// The straight track under `at`, right under it before near it, and on `layer` before any other.
    fn track_at(&mut self, at: XY, layer: &str, reach: f64) -> R<Option<Raw>> {
        for (near, only) in [(0., Some(layer)), (0., None), (reach, Some(layer)), (reach, None)] {
            let ids: Vec<i32> = self.layers.iter().filter(|l| l.copper && only.is_none_or(|n| n == l.name)).map(|l| l.id).collect();
            let (x, y, r) = (units(at[0])?, units(at[1])?, units(near)?);
            let hits = read(16, |p, n, want| unsafe { api().kb_hit_test(self.h, x, y, r, ids.as_ptr(), ids.len(), p, n, want) })?;
            let found = hits.iter().map(|&i| self.items[i as usize]).find(|t| t.kind == KB_ITEM_TRACK && t.net_len > 0);
            if found.is_some() {
                return Ok(found);
            }
        }
        Ok(None)
    }

    /// What tuning the track under `at` comes to.
    pub(super) fn tune_lead(&mut self, path: &Path, at: XY, layer: &str, reach: f64, spec: &TuneSpec) -> R<Option<Tuned>> {
        let Some(track) = self.track_at(at, layer, reach)? else { return Ok(None) };
        let net = self.text_at(track.net_off, track.net_len)?.to_owned();
        let key = (self.rev, net.clone());
        if self.measured.key != key {
            // The rules of this net's class, too.
            self.load_rules(path, &net)?;
            let now = self.net_length(&net)?;
            let partner = match partner(&net) {
                Some((other, _)) => Some((other.clone(), self.net_length(&other)?)).filter(|p| p.1 > 0.),
                None => None,
            };
            self.measured = Measured { key, now, partner };
        }
        let s = self.expression(track)?;
        let width = s.get("width").and_then(|w| w.num(0)).ok_or("A track without a width")?;
        let on = self.layers.iter().find(|l| l.id == track.layer).map(|l| l.name.clone()).unwrap_or_default();
        let id = self.stable.get(&(track.uuid_hi, track.uuid_lo)).copied().unwrap_or_default();
        let mut now = self.measured.now;
        if let (true, Some((_, other))) = (spec.pair, &self.measured.partner) {
            // A pair is as long as its longer half, as in KiCad.
            now = now.max(*other);
        }
        let mut out = Tuned { track: id, net: net.clone(), width, layer: on.clone(), now, then: now, target: spec.target, ..Tuned::default() };
        if spec.partner {
            let Some((_, length)) = &self.measured.partner else {
                out.why = Some(format!("{net} has no routed other half to match"));
                return Ok(Some(out));
            };
            out.target = *length;
        }
        let extra = out.target - now;
        out.why = if out.target <= 0. {
            Some("Type the length this net should have in the strip above".into())
        } else if extra < -1e-3 {
            Some(format!("{net} is already {:.3} mm too long", -extra))
        } else if extra < 1e-3 {
            Some(format!("{net} has the right length"))
        } else if s.key() != "segment" {
            Some("Bumps go on a straight track".into())
        } else {
            None
        };
        if spec.pair && self.measured.partner.is_none() {
            out.why = Some(format!("{net} has no routed other half"));
        }
        let (None, Some([a, b])) = (&out.why, ends(&s)) else { return Ok(Some(out)) };
        if spec.pair {
            self.tune_pair(track, [a, b], at, extra, spec, &mut out)?;
            return Ok(Some(out));
        }
        if spec.spacing < 2. * width {
            out.why = Some(format!("The spacing must be at least {:.3} mm, twice the track's width", 2. * width));
            return Ok(Some(out));
        }
        // The rules check does not mind a net touching itself, but that would be a short cut.
        let mut own = vec![];
        for i in 0..self.items.len() {
            let t = self.items[i];
            if t.kind == KB_ITEM_TRACK && t.layer == track.layer && (t.uuid_hi, t.uuid_lo) != (track.uuid_hi, track.uuid_lo) && self.text_at(t.net_off, t.net_len)? == net {
                own.extend(ends(&self.expression(t)?));
            }
        }
        let mask = self.mask(&on)?;
        let began = std::time::Instant::now();
        let mut best: Option<(f64, Vec<XY>)> = None;
        for plan in bumps(a, b, at, extra, spec) {
            if best.as_ref().is_some_and(|b| b.0 <= plan.short) {
                continue;
            }
            let bent = &plan.points[1..plan.points.len() - 1];
            if own.iter().any(|o| apart(bent, o) < 2. * width) {
                continue;
            }
            let legs = self.legs(&plan.points, width, mask)?;
            if self.clear(&net, &legs, 0.)? {
                let whole = plan.short < 1e-6;
                best = Some((plan.short, plan.points));
                if whole {
                    break;
                }
            }
            if began.elapsed() > PATIENCE {
                break;
            }
        }
        match best {
            Some((_, points)) => {
                out.then = now + span(&points) - span(&[a, b]);
                out.points = points;
            }
            None => out.why = Some("There is no room for bumps on this track".into()),
        }
        Ok(Some(out))
    }

    /// The straight track of `net` that runs beside `run` on the same layer, nearest to `at`.
    fn beside(&mut self, track: Raw, run: Two, net: &str, at: XY) -> R<Option<(Raw, Beside)>> {
        let mut best: Option<(f64, Raw, Beside)> = None;
        for i in 0..self.items.len() {
            let t = self.items[i];
            if t.kind != KB_ITEM_TRACK || t.layer != track.layer || t.net_len == 0 || self.text_at(t.net_off, t.net_len)? != net {
                continue;
            }
            let s = self.expression(t)?;
            let (Some(other), "segment") = (ends(&s), s.key()) else { continue };
            let Some(pair) = Beside::new(run, other).filter(|p| p.pitch < REACH) else { continue };
            let off = apart(&[at, at], &pair.line);
            if best.as_ref().is_none_or(|b| off < b.0) {
                best = Some((off, t, pair));
            }
        }
        Ok(best.map(|b| (b.1, b.2)))
    }

    /// The same bumps on both halves of a pair, which keep their distance.
    fn tune_pair(&mut self, track: Raw, run: Two, at: XY, extra: f64, spec: &TuneSpec, out: &mut Tuned) -> R<()> {
        let Some((other, _)) = self.measured.partner.clone() else { return Ok(()) };
        let Some((mate, pair)) = self.beside(track, run, &other, at)? else {
            out.why = Some(format!("{other} does not run beside this track"));
            return Ok(());
        };
        let width = self.expression(mate)?.get("width").and_then(|w| w.num(0)).ok_or("A track without a width")?;
        // Two traces side by side need twice the room.
        let spec = spec.for_pair(pair.pitch);
        let raws = [track, mate];
        let rest = self.rest_of(&raws)?;
        let began = std::time::Instant::now();
        let mut best: Option<(f64, Two<Vec<XY>>)> = None;
        for plan in bumps(pair.line[0], pair.line[1], at, extra, &spec) {
            if began.elapsed() > PATIENCE {
                break;
            }
            if best.as_ref().is_some_and(|b| b.0 <= plan.short) {
                continue;
            }
            let Some(both) = pair.both(&plan.points) else { continue };
            if !self.pair_fits(&raws, &both, &rest, pair.pitch)? {
                continue;
            }
            let whole = plan.short < 1e-6;
            best = Some((plan.short, both));
            if whole {
                break;
            }
        }
        match best {
            Some((short, [points, others])) => {
                out.then = out.now + extra - short;
                out.points = points;
                let id = self.stable.get(&uuid_of(&mate)).copied().unwrap_or_default();
                out.mate = Some(Mate { track: id, net: other, width, points: others });
            }
            None => out.why = Some("There is no room for bumps on this pair".into()),
        }
        Ok(())
    }

    /// The other tracks of both nets on the layer of these two.
    fn rest_of(&mut self, raws: &Two<Raw>) -> R<Vec<(Uuid, Two)>> {
        let nets = [self.text_at(raws[0].net_off, raws[0].net_len)?.to_owned(), self.text_at(raws[1].net_off, raws[1].net_len)?.to_owned()];
        let mut out = vec![];
        for i in 0..self.items.len() {
            let t = self.items[i];
            if t.kind != KB_ITEM_TRACK || t.layer != raws[0].layer || t.net_len == 0 || raws.iter().any(|r| uuid_of(r) == uuid_of(&t)) {
                continue;
            }
            let name = self.text_at(t.net_off, t.net_len)?;
            if nets.iter().any(|n| n == name) {
                out.extend(ends(&self.expression(t)?).map(|e| (uuid_of(&t), e)));
            }
        }
        Ok(out)
    }

    /// Whether the two may take these courses. The clearance between nets does not hold within a
    /// pair, which is closer than that. There the bumps keep the distance the two tracks have.
    fn pair_fits(&mut self, raws: &Two<Raw>, both: &Two<Vec<XY>>, rest: &[(Uuid, Two)], pitch: f64) -> R<bool> {
        if apart(&both[0], &both[1]) < pitch - 5e-6 {
            return Ok(false);
        }
        for points in both {
            let Some(bent) = points.get(1..points.len() - 1) else { return Ok(false) };
            if rest.iter().any(|(_, run)| apart(bent, run) < pitch - 5e-6) {
                return Ok(false);
            }
        }
        for (raw, points) in raws.iter().zip(both) {
            let net = self.text_at(raw.net_off, raw.net_len)?.to_owned();
            let layer = self.layers.iter().find(|l| l.id == raw.layer).map(|l| l.name.clone()).unwrap_or_default();
            let width = self.expression(*raw)?.get("width").and_then(|w| w.num(0)).ok_or("A track without a width")?;
            let legs = self.legs(points, width, self.mask(&layer)?)?;
            let hits = self.ask_route("route.board_hits", &net, &legs, 0.)?;
            let own = |id: Uuid| raws.iter().any(|r| uuid_of(r) == id) || rest.iter().any(|r| r.0 == id);
            let hits = hits.as_array().ok_or("Invalid clearance answer")?;
            if !hits.iter().all(|h| h["uuid"].as_str().and_then(uuid_words).is_some_and(own)) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// One straight track along `points` instead, which start and end where it does.
    pub(super) fn reshape(&mut self, id: u64, points: &[XY]) -> R<Batch> {
        self.recourse(id, points, true)
    }
    /// Both halves of a pair at once.
    pub(super) fn reshape_pair(&mut self, ids: Two<u64>, points: &Two<Vec<XY>>) -> R<Batch> {
        let raws = [self.get(ids[0])?, self.get(ids[1])?];
        let nets = [self.text_at(raws[0].net_off, raws[0].net_len)?, self.text_at(raws[1].net_off, raws[1].net_len)?];
        if raws[0].layer != raws[1].layer || partner(nets[0]).is_none_or(|p| p.0 != nets[1]) {
            return Err("These two tracks are not a pair".into());
        }
        let runs = [ends(&self.expression(raws[0])?), ends(&self.expression(raws[1])?)];
        let [Some(one), Some(other)] = runs else { return Err("A track without ends".into()) };
        let rest = self.rest_of(&raws)?;
        if !self.pair_fits(&raws, points, &rest, apart(&one, &other))? {
            return Err("The new course runs into something".into());
        }
        let mut batch = self.recourse(ids[0], &points[0], false)?;
        let second = self.recourse(ids[1], &points[1], false)?;
        batch.put.extend(second.put);
        batch.born.extend(second.born);
        Ok(batch)
    }
    fn recourse(&mut self, id: u64, points: &[XY], check: bool) -> R<Batch> {
        let raw = self.get(id)?;
        let s = self.expression(raw)?;
        let (Some([a, b]), "segment") = (ends(&s), s.key()) else { return Err("Only a straight track takes a new course".into()) };
        let same = |p: XY, q: XY| span(&[p, q]) < 2e-6;
        // The other half may see it from its other end.
        let turned: Vec<XY>;
        let mut points = points;
        if points.first().is_some_and(|p| same(*p, b)) && points.last().is_some_and(|p| same(*p, a)) {
            turned = points.iter().rev().copied().collect();
            points = &turned;
        }
        if points.len() < 2 || !same(points[0], a) || !same(points[points.len() - 1], b) {
            return Err("The new course must start and end where the track does".into());
        }
        let net = self.text_at(raw.net_off, raw.net_len)?.to_owned();
        let layer = self.layers.iter().find(|l| l.id == raw.layer).map(|l| l.name.clone()).unwrap_or_default();
        let width = s.get("width").and_then(|w| w.num(0)).ok_or("A track without a width")?;
        let mask = self.mask(&layer)?;
        let legs = self.legs(points, width, mask)?;
        if check && !self.clear(&net, &legs, 0.)? {
            return Err("The new course runs into something".into());
        }
        let mut batch = Batch::default();
        for (i, run) in points.windows(2).enumerate() {
            let mut part = s.clone();
            for (key, p) in [("start", run[0]), ("end", run[1])] {
                *part.get_mut(key).ok_or("A track without ends")? = sexpr::list(key, p.map(num));
            }
            if i > 0 {
                super::placement::renew(&mut part);
                batch.born.extend(super::board_edits::identity(&part).map(|u| (u.arg(0), id)));
            }
            batch.put.push(part);
        }
        Ok(batch)
    }
}

impl Document {
    pub fn tune_lead(&mut self, at: XY, layer: &str, reach: f64, spec: &TuneSpec) -> Result<Option<Tuned>, String> {
        let _turn = agents::person();
        self.engine.tune_lead(&self.path, at, layer, reach, spec)
    }
}

#[cfg(test)]
#[path = "tune_tests.rs"]
mod tests;
