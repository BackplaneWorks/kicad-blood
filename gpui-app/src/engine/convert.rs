//! What is drawn made into something else of the same shape: an outline, a zone, a rule area,
//! lines, tracks or an arc, by KiCad's rules (`convert_tool.cpp`).
use super::board_edits::{self, Batch};
use super::corner_cuts::{center, joined, len, mm_of, nm, sub};
use super::zone_shapes::{Area, covered};
use super::*;
use crate::editors::{pad_shapes, sexpr::{Sexpr, atom, list, num, quote}};
use crate::editors::tools::Form;

/// A side of an outline, in whole nanometres: from, over, to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Side {
    pub a: XY,
    pub mid: Option<XY>,
    pub b: XY,
}
impl Side {
    fn back(self) -> Self {
        Self { a: self.b, b: self.a, ..self }
    }
}
/// The sides of a closed outline, each beginning where the one before it ends.
pub(super) type Ring = Vec<Side>;

/// Ends this near to each other, in nm, are in the same place.
const NEAR: f64 = 100.;
/// The width of what has none of its own, in mm, as KiCad's new lines and tracks have.
pub(super) const LINE: f64 = 0.1;
const TRACK: f64 = 0.2;

pub(super) fn straight(v: &[XY]) -> Ring {
    (0..v.len()).map(|i| Side { a: v[i], mid: None, b: v[(i + 1) % v.len()] }).filter(|s| s.a != s.b).collect()
}
fn around(c: XY, r: f64) -> Ring {
    let [e, s, w, n] = [[r, 0.], [0., r], [-r, 0.], [0., -r]].map(|d| [c[0] + d[0], c[1] + d[1]]);
    vec![Side { a: w, mid: Some(n), b: e }, Side { a: e, mid: Some(s), b: w }]
}
/// A `pts` with its arcs.
pub(super) fn ring(n: &Sexpr) -> R<Ring> {
    const BAD: &str = "Invalid outline";
    let mut sides: Vec<Side> = vec![];
    let mut first = None;
    let mut last: Option<XY> = None;
    for p in &n.get("pts").ok_or("There is no outline")?.items()[1..] {
        let arc = p.key() == "arc";
        let xy = |k: &str| p.xy(k).map(nm).ok_or(BAD);
        let a = if arc { xy("start")? } else { nm([p.num(0).ok_or(BAD)?, p.num(1).ok_or(BAD)?]) };
        first.get_or_insert(a);
        if let Some(l) = last.filter(|l| *l != a) {
            sides.push(Side { a: l, mid: None, b: a });
        }
        last = Some(a);
        if arc {
            let (mid, b) = (xy("mid")?, xy("end")?);
            if a == b {
                sides.extend(around([(a[0] + mid[0]) / 2., (a[1] + mid[1]) / 2.], len(sub(mid, a)) / 2.));
            } else {
                sides.push(Side { a, mid: Some(mid), b });
            }
            last = Some(b);
        }
    }
    let (Some(a), Some(l)) = (first, last) else { return Err(BAD.into()) };
    if a != l {
        sides.push(Side { a: l, mid: None, b: a });
    }
    Ok(sides)
}
pub(super) fn pts(ring: &Ring) -> Sexpr {
    let xy = |k: &str, p: XY| list(k, mm_of(p).map(num));
    let mut out = vec![];
    for (i, s) in ring.iter().enumerate() {
        match s.mid {
            Some(m) => out.push(list("arc", [xy("start", s.a), xy("mid", m), xy("end", s.b)])),
            // An arc before it ends here already.
            None if ring[(i + ring.len() - 1) % ring.len()].mid.is_none() => out.push(xy("xy", s.a)),
            None => {}
        }
    }
    list("pts", out)
}
/// The corners of a rectangle, round when it says so.
pub(super) fn rectangle(n: &Sexpr) -> Option<Ring> {
    let (a, b) = (nm(n.xy("start")?), nm(n.xy("end")?));
    let k = n.get("radius").and_then(|k| k.num(0)).map_or(0., |k| (k * 1e6).round());
    Some(rounded([a[0].min(b[0]), a[1].min(b[1])], [a[0].max(b[0]), a[1].max(b[1])], k))
}
/// The same from its top left to its bottom right, with corners of this radius.
pub(super) fn rounded([l, t]: XY, [r, d]: XY, k: f64) -> Ring {
    let k = k.min(((r - l) / 2.).min((d - t) / 2.).floor());
    if k <= 0. {
        return straight(&[[l, t], [r, t], [r, d], [l, d]]);
    }
    let h = k * std::f64::consts::FRAC_1_SQRT_2;
    let turn = |c: XY, a: XY, m: XY, b: XY| Side { a: [c[0] + a[0], c[1] + a[1]], mid: Some([c[0] + m[0], c[1] + m[1]].map(f64::round)), b: [c[0] + b[0], c[1] + b[1]] };
    let corners = [
        turn([l + k, t + k], [-k, 0.], [-h, -h], [0., -k]),
        turn([r - k, t + k], [0., -k], [h, -h], [k, 0.]),
        turn([r - k, d - k], [k, 0.], [h, h], [0., k]),
        turn([l + k, d - k], [0., k], [-h, h], [-k, 0.]),
    ];
    let mut out = vec![];
    for i in 0..4 {
        let (c, next) = (corners[i], corners[(i + 1) % 4]);
        out.push(c);
        out.extend(Some(Side { a: c.b, mid: None, b: next.a }).filter(|s| s.a != s.b));
    }
    out
}

/// The closed outlines among lines that end where others begin, and which lines are in them. Each
/// line is used once. What leads nowhere stays out.
fn closed(lines: &[Vec<Side>]) -> Vec<(Ring, Vec<usize>)> {
    closed_within(lines, NEAR)
}
/// The same with ends that are this near to each other, in nm, as one.
pub(super) fn closed_within(lines: &[Vec<Side>], near: f64) -> Vec<(Ring, Vec<usize>)> {
    // Where the ends are, those near each other as one.
    let mut joints: HashMap<[i64; 2], Vec<(XY, usize)>> = HashMap::new();
    let mut count = 0;
    let mut joint = |p: XY| {
        let cell = p.map(|v| (v / near).floor() as i64);
        for (x, y) in (-1..=1).flat_map(|x| (-1..=1).map(move |y| (x, y))) {
            let found = joints.get(&[cell[0] + x, cell[1] + y]).and_then(|v| v.iter().find(|(q, _)| len(sub(*q, p)) <= near));
            if let Some((_, k)) = found {
                return *k;
            }
        }
        joints.entry(cell).or_default().push((p, count));
        count += 1;
        count - 1
    };
    let ends: Vec<Option<[usize; 2]>> = lines.iter().map(|l| Some([joint(l.first()?.a), joint(l.last()?.b)]).filter(|e| e[0] != e[1])).collect();
    let mut at: Vec<Vec<usize>> = vec![vec![]; count];
    for (i, e) in ends.iter().enumerate() {
        e.iter().flatten().for_each(|j| at[*j].push(i));
    }
    let mut free: Vec<bool> = ends.iter().map(Option::is_some).collect();
    let mut left: Vec<usize> = at.iter().map(Vec::len).collect();
    let mut out = vec![];
    let mut loose: Vec<usize> = (0..count).filter(|j| left[*j] == 1).collect();
    for from in 0..lines.len() {
        loop {
            // Without the ends that hang loose every way leads on.
            while let Some(j) = loose.pop() {
                for &i in &at[j] {
                    let Some([p, q]) = ends[i].filter(|_| free[i] && left[j] == 1) else { continue };
                    free[i] = false;
                    for k in [p, q] {
                        left[k] -= 1;
                        if left[k] == 1 {
                            loose.push(k);
                        }
                    }
                }
            }
            let Some([start, mut here]) = ends[from].filter(|_| free[from]) else { break };
            let mut way = vec![(from, false)];
            let mut seen = vec![start];
            let first = loop {
                if let Some(k) = seen.iter().position(|j| *j == here) {
                    break k;
                }
                seen.push(here);
                let last = way[way.len() - 1].0;
                let Some(&next) = at[here].iter().find(|i| free[**i] && **i != last) else { break way.len() };
                let Some([p, q]) = ends[next] else { break way.len() };
                way.push((next, q == here));
                here = if q == here { p } else { q };
            };
            let round = &way[first..];
            if round.is_empty() {
                break;
            }
            let mut ring: Ring = vec![];
            for &(i, back) in round {
                free[i] = false;
                for j in ends[i].iter().flatten() {
                    left[*j] -= 1;
                    if left[*j] == 1 {
                        loose.push(*j);
                    }
                }
                let sides = &lines[i];
                let its: Vec<Side> = if back { sides.iter().rev().map(|s| s.back()).collect() } else { sides.clone() };
                // Ends that nearly meet, meet.
                if let (Some(last), Some(new)) = (ring.last_mut(), its.first()) {
                    last.b = new.a;
                }
                ring.extend(its);
            }
            let start = ring[0].a;
            if let Some(last) = ring.last_mut() {
                last.b = start;
            }
            ring.retain(|s| s.a != s.b);
            if ring.len() > 2 || ring.len() == 2 && ring.iter().any(|s| s.mid.is_some()) {
                out.push((ring, round.iter().map(|w| w.0).collect()));
            }
        }
    }
    out
}

/// What an item is made of.
pub(super) enum Made {
    /// Outlines, the first of each with its holes after it.
    Closed(Vec<Vec<Ring>>),
    /// A line, an arc or a curve from one end to the other.
    Open(Vec<Side>),
}
pub(super) fn made_of(n: &Sexpr) -> R<Option<Made>> {
    let xy = |k: &str| n.xy(k).map(nm);
    Ok(match n.key() {
        "gr_line" | "segment" => xy("start").zip(xy("end")).filter(|(a, b)| a != b).map(|(a, b)| Made::Open(vec![Side { a, mid: None, b }])),
        "gr_arc" | "arc" => match (xy("start"), xy("mid"), xy("end")) {
            (Some(a), Some(m), Some(b)) if a != b => {
                // One that is as good as straight has no middle.
                let mid = center([a, m, b]).map(|_| m);
                Some(Made::Open(vec![Side { a, mid, b }]))
            }
            _ => None,
        },
        "gr_curve" => {
            let v = n.get("pts").map(|p| p.items()[1..].iter().filter_map(|p| Some(nm([p.num(0)?, p.num(1)?]))).collect::<Vec<_>>()).unwrap_or_default();
            let [a, b, c, d] = v[..] else { return Ok(None) };
            let p = |p: XY| lyon::geom::point(p[0], p[1]);
            let mut out = vec![a];
            lyon::geom::CubicBezierSegment { from: p(a), ctrl1: p(b), ctrl2: p(c), to: p(d) }.for_each_flattened(2500., &mut |l| out.push([l.to.x, l.to.y].map(f64::round)));
            out.dedup();
            Some(Made::Open(out.windows(2).map(|w| Side { a: w[0], mid: None, b: w[1] }).collect()))
        }
        "gr_rect" => rectangle(n).filter(|r| r.len() > 3).map(|r| Made::Closed(vec![vec![r]])),
        "gr_circle" => xy("center").zip(xy("end")).map(|(c, e)| (c, len(sub(e, c)).round())).filter(|c| c.1 > 0.).map(|(c, r)| Made::Closed(vec![vec![around(c, r)]])),
        "gr_ellipse" | "gr_ellipse_arc" => ellipses::read(n).map(|o| (solid::flattened(&o), o.part.is_none())).filter(|o| o.0.len() > 1).map(|(v, whole)| {
            if whole { Made::Closed(vec![vec![straight(&v)]]) } else { Made::Open(v.windows(2).map(|w| Side { a: w[0], mid: None, b: w[1] }).collect()) }
        }),
        "gr_poly" => Some(Made::Closed(vec![vec![ring(n)?]])),
        "zone" => Some(Made::Closed(vec![n.all("polygon").map(ring).collect::<R<_>>()?])),
        _ => None,
    })
}
/// The width of its own line. A filled drawing has none.
pub(super) fn width(n: &Sexpr) -> Option<f64> {
    let own = match n.key() {
        "segment" | "arc" => n.get("width").and_then(|w| w.num(0)),
        "zone" => None,
        _ => n.get("stroke").and_then(|s| s.get("width")).and_then(|w| w.num(0)),
    };
    let solid = n.key() != "gr_line" && n.get("fill").is_some_and(|f| matches!(f.arg(0).as_str(), "yes" | "solid"));
    own.filter(|w| *w > 0. && !solid)
}

/// A line or an arc, drawn or as a track.
pub(super) fn drawn(s: Side, layer: &str, width: f64, net: Option<Sexpr>, track: bool) -> Sexpr {
    let end = |k: &str, p: XY| list(k, mm_of(p).map(num));
    let mut body = vec![end("start", s.a)];
    body.extend(s.mid.map(|m| end("mid", m)));
    body.push(end("end", s.b));
    body.push(if track { list("width", [num(width)]) } else { list("stroke", [list("width", [num(width)]), list("type", [atom("solid")])]) });
    body.push(list("layer", [quote(layer)]));
    // As in KiCad, what is drawn is on no net.
    body.extend(net.filter(|_| track));
    body.push(placement::fresh());
    list(match (track, s.mid.is_some()) { (true, false) => "segment", (true, true) => "arc", (_, false) => "gr_line", _ => "gr_arc" }, body)
}

/// Areas from what is drawn, as polygons or zones on `layer`, and which of `items` are in them.
/// `solid` says what letters, codes, pads and lines with their widths cover.
pub fn filled(items: &[&Sexpr], to: &Form, layer: &str, around: Option<f64>, solid: &dyn Fn(usize) -> R<Vec<Area>>) -> R<(Vec<Sexpr>, Vec<usize>)> {
    let (mut out, mut gone) = (vec![], vec![]);
    let poly = matches!(to, Form::Polygon { .. });
    // A drawing has one outline, so that a hole has to be cut open.
    let put = |a: Area| if poly { vec![straight(&joined(a))] } else { a.into_iter().map(|c| straight(&solid::whole(&c))).collect::<Vec<Ring>>() };
    let mut found: Vec<Vec<Ring>> = vec![];
    if let Some(gap) = around {
        found.extend(solid::hull(items, solid, gap)?.into_iter().map(put));
        gone.extend(0..items.len());
    } else {
        let (mut lines, mut whose) = (vec![], vec![]);
        for (i, &n) in items.iter().enumerate() {
            if solid::is_text(n) || matches!(n.key(), "barcode" | "pad") {
                let areas = solid(i)?;
                if !areas.is_empty() {
                    gone.push(i);
                }
                found.extend(areas.into_iter().map(put));
                continue;
            }
            match made_of(n)? {
                Some(Made::Closed(all)) if poly && all.iter().any(|a| a.len() > 1) => {
                    found.extend(covered(n)?.into_iter().map(put));
                    gone.push(i);
                }
                Some(Made::Closed(all)) => {
                    found.extend(all);
                    gone.push(i);
                }
                Some(Made::Open(sides)) => {
                    lines.push(sides);
                    whose.push(i);
                }
                None => {}
            }
        }
        for (ring, used) in closed(&lines) {
            found.push(vec![ring]);
            gone.extend(used.into_iter().map(|i: usize| whose[i]));
        }
    }
    if found.is_empty() {
        return Err(if around.is_some() { "Nothing would be left" } else { "The lines must form a closed shape" }.into());
    }
    if let Form::Zone { spec } = to {
        for area in &found {
            // Its settings first, then the outlines with their arcs.
            let mut n = board_edits::zone(layer, &[[0., 0.], [1., 0.], [1., 1.]], spec)?;
            n.items_mut().retain(|c| c.key() != "polygon");
            n.items_mut().extend(area.iter().map(|r| list("polygon", [pts(r)])));
            out.push(n);
        }
    } else {
        // The line of the one furthest to the left, when it is to have one.
        let first = items.iter().filter_map(|n| {
            let w = n.get("stroke").and_then(|s| s.get("width")).or(n.get("width")).and_then(|w| w.num(0))?;
            Some((n.xy("start").or(n.xy("center")).or_else(|| made_first(n))?, w))
        });
        let wide = first.min_by(|a, b| a.0[0].total_cmp(&b.0[0]).then(a.0[1].total_cmp(&b.0[1]))).map_or(LINE, |f| f.1);
        let &Form::Polygon { line, width } = to else { return Err("That is no polygon".into()) };
        let wide = width.unwrap_or(wide);
        for r in found.iter().flatten() {
            out.push(list("gr_poly", [
                pts(r),
                list("stroke", [list("width", [num(if line { wide } else { 0. })]), list("type", [atom("solid")])]),
                list("fill", [atom(if line { "no" } else { "yes" })]),
                list("layer", [quote(layer)]),
                placement::fresh(),
            ]));
        }
    }
    Ok((out, gone))
}
/// The sides of outlines, zones and ellipses as lines; for tracks also those of lines and arcs.
fn lined(n: &Sexpr, track: bool) -> R<Option<Vec<Side>>> {
    Ok(match made_of(n)? {
        Some(Made::Closed(all)) => Some(all.into_iter().flatten().flatten().collect()),
        Some(Made::Open(sides)) if n.key() == "gr_ellipse_arc" || track && matches!(n.key(), "gr_line" | "gr_arc" | "gr_curve") => Some(sides),
        _ => None,
    })
}
/// An outline, zone or ellipse as lines on `layer`. None where there is nothing to take apart.
pub fn lines(n: &Sexpr, layer: &str) -> R<Option<Vec<Sexpr>>> {
    Ok(lined(n, false)?.map(|v| v.into_iter().map(|s| drawn(s, layer, width(n).unwrap_or(LINE), None, false)).collect()))
}

impl Doc {
    /// Its net by name, as a zone, track or drawing on copper has one.
    fn net_node(&self, id: u64) -> R<Option<Sexpr>> {
        let t = self.get(id)?;
        let name = self.text_at(t.net_off, t.net_len)?;
        if name.is_empty() {
            return Ok(None);
        }
        self.named_nets()?;
        Ok(Some(list("net", [quote(name)])))
    }
    /// These as `to` on `layer`, instead of them unless `keep`. An arc keeps its layer and what it
    /// was made from, as in KiCad. With `around` the polygons and zones cover all of it, with its
    /// line widths and this much more.
    pub(super) fn convert(&self, ids: &[u64], to: &Form, layer: &str, keep: bool, around: Option<f64>) -> R<Batch> {
        if ids.is_empty() {
            return Err("No items selected".into());
        }
        self.known_layer(layer)?;
        let copper = |l: &str| l.ends_with(".Cu");
        let mut items = vec![];
        for &id in ids {
            let (t, n) = (self.raw(id)?, self.node_of(id)?);
            // The letters of a footprint can be converted, its other parts only in the footprint editor.
            if t.parent != KB_NONE && !(solid::is_text(&n) && matches!(to, Form::Polygon { .. } | Form::Zone { .. })) {
                return Err("That belongs to a footprint".into());
            }
            items.push((id, n));
        }
        let (mut batch, mut gone) = (Batch::default(), vec![]);
        match to {
            Form::Arc => {
                let [(id, n)] = &items[..] else { return Err("Select one line, track or arc first".into()) };
                let (Some(Made::Open(sides)), true) = (made_of(n)?, matches!(n.key(), "gr_line" | "segment" | "gr_arc" | "arc")) else { return Err("Select one line, track or arc first".into()) };
                let mut s = sides[0];
                let own = n.get("layer").map(|l| l.arg(0)).unwrap_or_default();
                // A line becomes an arc; an arc drawn becomes one of copper, and the other way round.
                let track = match (n.key(), s.mid) {
                    ("segment" | "gr_line", _) => {
                        let v = sub(s.b, s.a);
                        let by = |v: f64| (v * 0.1).round();
                        s.mid = Some([((s.a[0] + s.b[0]) / 2.).trunc() - by(v[1]), ((s.a[1] + s.b[1]) / 2.).trunc() + by(v[0])]);
                        n.key() == "segment"
                    }
                    (_, None) => return Err("This arc is straight".into()),
                    (key, _) => key == "gr_arc",
                };
                if track && !copper(&own) {
                    return Err("Only an arc on a copper layer can become a track".into());
                }
                batch.put.push(drawn(s, &own, width(n).unwrap_or(if track { TRACK } else { LINE }), self.net_node(*id)?, track));
            }
            Form::Lines | Form::Tracks => {
                let track = matches!(to, Form::Tracks);
                if track && !copper(layer) {
                    return Err("Choose a copper layer for the tracks".into());
                }
                for (id, n) in &items {
                    let Some(sides) = lined(n, track)? else { continue };
                    let net = self.net_node(*id)?;
                    let wide = width(n).unwrap_or(if track { TRACK } else { LINE });
                    batch.put.extend(sides.into_iter().map(|s| drawn(s, layer, wide, net.clone(), track)));
                    gone.push(*id);
                }
                if batch.put.is_empty() {
                    return Err(if track { "Select drawn lines, arcs, outlines or zones first" } else { "Select outlines, rectangles, circles, ellipses or zones first" }.into());
                }
            }
            Form::Polygon { .. } | Form::Zone { .. } => {
                if matches!(to, Form::Zone { spec } if spec.keepout.is_none()) && !copper(layer) {
                    return Err("Choose a copper layer for the zone".into());
                }
                if let Form::Zone { spec } = to {
                    spec.layers.iter().try_for_each(|l| self.known_layer(l))?;
                }
                let nodes: Vec<&Sexpr> = items.iter().map(|i| &i.1).collect();
                let (made, used) = filled(&nodes, to, layer, around, &|i| self.solid(items[i].0))?;
                batch.put = made;
                gone.extend(used.into_iter().map(|i| items[i].0));
            }
        }
        batch.made = (0..batch.put.len()).collect();
        let mut parts: BTreeMap<u32, Sexpr> = BTreeMap::new();
        let whole = |at: u32| self.expression(*self.items.get(at as usize).ok_or("That footprint is gone")?);
        // Polygons from the letters of one footprint become a part of it. From those of several, or with
        // others, they go on the board: KiCad takes the one that is first in its memory.
        let homes = ids.iter().map(|id| self.raw(*id).map(|t| t.parent)).collect::<R<BTreeSet<_>>>()?;
        let home = homes.first().copied().filter(|h| homes.len() == 1 && *h != KB_NONE && matches!(to, Form::Polygon { .. }));
        if let Some(home) = home {
            let mut fp = whole(home)?;
            let place = pads::Place::of(&fp)?;
            let made = std::mem::take(&mut batch.put).into_iter().map(|mut n| {
                n.items_mut()[0] = atom("fp_poly");
                for p in n.get_mut("pts").into_iter().flat_map(|p| p.items_mut()[1..].iter_mut()) {
                    if let (Some(x), Some(y)) = (p.num(0), p.num(1)) {
                        *p = list("xy", pads::Place::into(&place, [x, y]).map(num));
                    }
                }
                n
            }).collect();
            pad_shapes::put_in(&mut fp, made);
            parts.insert(home, fp);
            // The person holds the footprint then.
            batch.made = vec![0];
        }
        if !keep {
            let (own, inside): (Vec<u64>, Vec<u64>) = gone.iter().partition(|id| !pieces::is_piece(**id));
            let mut used: BTreeMap<u32, Vec<u64>> = BTreeMap::new();
            for id in inside {
                used.entry(self.raw(id)?.parent).or_default().push(id);
            }
            for (at, used) in used {
                let mut fp = parts.remove(&at).map_or_else(|| whole(at), Ok)?;
                let places = used.iter().map(|id| self.place_in(&fp, *id)).collect::<R<Vec<_>>>()?;
                pad_shapes::remove(&mut fp, &places);
                parts.insert(at, fp);
            }
            for id in self.groups.deletion(&own) {
                batch.gone.push(self.get(id)?);
            }
        }
        batch.put.extend(parts.into_values());
        Ok(batch)
    }
}
#[path = "convert_solid.rs"]
pub(crate) mod solid;

/// Where an outline begins, in mm.
fn made_first(n: &Sexpr) -> Option<XY> {
    let p = n.get("pts")?.items().get(1)?;
    p.xy("start").or(Some([p.num(0)?, p.num(1)?]))
}

#[cfg(test)]
#[path = "convert_tests.rs"]
mod tests;
