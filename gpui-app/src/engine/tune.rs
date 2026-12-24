//! Length tuning on a real board: how long a net is, as KiCad counts it, and room for bumps.
use super::*;
use super::board_edits::Batch;
use crate::editors::pair::{apart, partner, span};
use crate::editors::sexpr::{self, Sexpr, num, quote};
use crate::editors::tune::{TuneSpec, Tuned, bumps};

/// What was measured of a net, until the board changes.
#[derive(Default)]
pub(super) struct Measured {
    key: (u64, String),
    now: f64,
    partner: Option<(String, f64)>,
}
/// How long the cursor waits for a place.
const PATIENCE: std::time::Duration = std::time::Duration::from_millis(90);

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
    fn depths(&mut self) -> R<Vec<(i32, f64, f64)>> {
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
        let mut total = 0.;
        let mut touched: Vec<(i32, XY)> = vec![];
        let mut vias = vec![];
        for i in 0..self.items.len() {
            let t = self.items[i];
            if t.net_len == 0 || !matches!(t.kind, KB_ITEM_TRACK | KB_ITEM_VIA) || self.text_at(t.net_off, t.net_len)? != net {
                continue;
            }
            if t.kind == KB_ITEM_VIA {
                let size = self.expression(t)?.get("size").and_then(|s| s.num(0)).unwrap_or(0.);
                vias.push((xy(t.at_x, t.at_y), size / 2.));
                continue;
            }
            let s = self.expression(t)?;
            let Some([a, b]) = ends(&s) else { continue };
            total += match s.get("mid").and_then(|p| Some([p.num(0)?, p.num(1)?])) {
                Some(m) => arc(a, m, b),
                None => span(&[a, b]),
            };
            touched.extend([(t.layer, a), (t.layer, b)]);
        }
        if !vias.is_empty() {
            let depths = self.depths()?;
            for (v, ring) in vias {
                // Tracks that end on it and pads it sits in. One that only passes does not count.
                let mut used = vec![];
                for d in &depths {
                    if touched.iter().any(|(l, p)| *l == d.0 && span(&[*p, v]) < ring) {
                        used.push(*d);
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
                    total += used.iter().map(|d| d.2).fold(0., f64::max) - top;
                }
            }
        }
        Ok(total)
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
        let now = self.measured.now;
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
        let (None, Some([a, b])) = (&out.why, ends(&s)) else { return Ok(Some(out)) };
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

    /// One straight track along `points` instead, which start and end where it does.
    pub(super) fn reshape(&mut self, id: u64, points: &[XY]) -> R<Batch> {
        let raw = self.get(id)?;
        let s = self.expression(raw)?;
        let (Some([a, b]), "segment") = (ends(&s), s.key()) else { return Err("Only a straight track takes a new course".into()) };
        let same = |p: XY, q: XY| span(&[p, q]) < 2e-6;
        if points.len() < 2 || !same(points[0], a) || !same(points[points.len() - 1], b) {
            return Err("The new course must start and end where the track does".into());
        }
        let net = self.text_at(raw.net_off, raw.net_len)?.to_owned();
        let layer = self.layers.iter().find(|l| l.id == raw.layer).map(|l| l.name.clone()).unwrap_or_default();
        let width = s.get("width").and_then(|w| w.num(0)).ok_or("A track without a width")?;
        let mask = self.mask(&layer)?;
        let legs = self.legs(points, width, mask)?;
        if !self.clear(&net, &legs, 0.)? {
            return Err("The new course runs into something".into());
        }
        let mut batch = Batch::default();
        for (i, run) in points.windows(2).enumerate() {
            let mut part = s.clone();
            for (key, p) in [("start", run[0]), ("end", run[1])] {
                *part.get_mut(key).ok_or("A track without ends")? = sexpr::list(key, p.map(num));
            }
            if i > 0 {
                let id = crate::editors::library::uuid().text();
                *part.get_mut("uuid").ok_or("A track without a UUID")? = sexpr::list("uuid", [quote(&id)]);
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
