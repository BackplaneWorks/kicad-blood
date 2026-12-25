//! Pairs drawn on real boards. Each test writes a board for KiCad's own rules check to judge.
use super::*;
use crate::editors::sexpr::{self, Sexpr};
use crate::editors::tools::Leg;
use std::collections::BTreeMap;
use std::time::Instant;

fn sizes(s: &PairStart) -> PairSizes {
    PairSizes { width: s.width.unwrap_or(0.2), gap: s.gap.unwrap_or(0.25), via: s.via_size.unwrap_or(0.6), drill: s.via_drill.unwrap_or(0.3) }
}
fn spot(n: &Sexpr, key: &str) -> XY {
    n.get(key).map(|p| [p.num(0).unwrap(), p.num(1).unwrap()]).unwrap()
}

/// The unbranched runs of a net's tracks on each layer.
fn runs(board: &Sexpr, net: &str) -> Vec<(String, Vec<XY>)> {
    let bit = |p: XY| [(p[0] * 1e4).round() as i64, (p[1] * 1e4).round() as i64];
    let mut left: Vec<(String, XY, XY)> = ["segment", "arc"]
        .iter()
        .flat_map(|k| board.all(k))
        .filter(|s| s.get("net").is_some_and(|n| n.arg(0) == net))
        .map(|s| (s.get("layer").unwrap().arg(0), spot(s, "start"), spot(s, "end")))
        .collect();
    let mut ends: BTreeMap<(String, [i64; 2]), usize> = BTreeMap::new();
    for (l, a, b) in &left {
        for p in [a, b] {
            *ends.entry((l.clone(), bit(*p))).or_default() += 1;
        }
    }
    for v in board.all("via").filter(|v| v.get("net").is_some_and(|n| n.arg(0) == net)) {
        for (k, n) in ends.iter_mut() {
            if k.1 == bit(spot(v, "at")) {
                *n = 9;
            }
        }
    }
    let mut out = vec![];
    while let Some(i) = left.iter().position(|(l, a, b)| [a, b].iter().any(|p| ends[&(l.clone(), bit(**p))] != 2)) {
        let (layer, a, b) = left.remove(i);
        let mut run = if ends[&(layer.clone(), bit(a))] != 2 { vec![a, b] } else { vec![b, a] };
        while ends[&(layer.clone(), bit(run[run.len() - 1]))] == 2 {
            let at = bit(run[run.len() - 1]);
            let Some(j) = left.iter().position(|(l, a, b)| *l == layer && (bit(*a) == at || bit(*b) == at)) else { break };
            let (_, a, b) = left.remove(j);
            run.push(if bit(a) == at { b } else { a });
        }
        out.push((layer, crate::editors::tools::simplify(&run)));
    }
    out
}

/// The board's own pairs, taken off and drawn again with a click at every corner they had.
#[test]
#[ignore = "requires KICAD_TEST_BOARD and the real Blood library"]
fn pairs_are_drawn_again() {
    draw("pair", 0., false, Way::Walk);
}
/// The same without the corners near the pads, so that the ways off and onto them are not given.
#[test]
#[ignore = "requires KICAD_TEST_BOARD and the real Blood library"]
fn pairs_find_their_pads() {
    draw("free", 4., false, Way::Walk);
}
/// And from the other end.
#[test]
#[ignore = "requires KICAD_TEST_BOARD and the real Blood library"]
fn pairs_find_their_pads_backwards() {
    draw("back", 4., true, Way::Walk);
}
/// With only the ends given, pushing what is between them.
#[test]
#[ignore = "requires KICAD_TEST_BOARD and the real Blood library"]
fn pairs_push_aside() {
    draw("push", 4., false, Way::Shove);
}
fn draw(name: &str, hidden: f64, backwards: bool, way_on: Way) {
    let board = PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap());
    let mut doc = Document::open(&board).unwrap();
    let whole = sexpr::parse(&doc.text().unwrap()).unwrap();
    let names: std::collections::BTreeSet<String> = doc.nets().unwrap().into_iter().map(|n| n.0).collect();
    let pairs: Vec<Two<String>> = names
        .iter()
        .filter_map(|n| partner(n).filter(|p| p.1 && names.contains(&p.0)).map(|p| [n.clone(), p.0]))
        .collect();
    let mut gone = vec![];
    for n in ["segment", "arc", "via"].iter().flat_map(|k| whole.all(k)) {
        if n.get("net").is_some_and(|w| pairs.iter().flatten().any(|p| *p == w.arg(0))) {
            gone.push(doc.find(&n.get("uuid").unwrap().arg(0)).unwrap());
        }
    }
    println!("note: {} pairs, {} tracks and vias taken away", pairs.len(), gone.len());
    doc.apply(&Edit::Delete { ids: gone }).unwrap();
    let before = doc.text().unwrap();
    let (mut tried, mut done, mut clicks, mut refused, mut slow) = (0, 0, 0, 0, vec![]);
    let mut pushing = 0;
    for [p, n] in &pairs {
        let (theirs, others) = (runs(&whole, p), runs(&whole, n));
        for (layer, run) in &theirs {
            // The other half's run between the same two places.
            let close = |q: &[XY], a: XY, b: XY| far(q[0], a) < 2.5 && far(q[q.len() - 1], b) < 2.5;
            let (a, b) = (run[0], run[run.len() - 1]);
            let mate = others.iter().filter(|o| o.0 == *layer).find_map(|o| {
                let back: Vec<XY> = o.1.iter().rev().copied().collect();
                if close(&o.1, a, b) { Some(o.1.clone()) } else { close(&back, a, b).then_some(back) }
            });
            let Some(mate) = mate.filter(|_| span(run) > 1.5) else { continue };
            // From the end that has pads.
            let mut way = None;
            for turned in [backwards, !backwards] {
                let (mut r, mut m) = (run.clone(), mate.clone());
                if turned {
                    r.reverse();
                    m.reverse();
                }
                if let Ok(s) = doc.pair_start(r[0], layer, 0.02) {
                    if s.layer == *layer && s.nets[0] == *p {
                        way = Some((s, r, m));
                        break;
                    }
                }
            }
            let Some((s, run, mate)) = way else { continue };
            tried += 1;
            let z = sizes(&s);
            let mut corners: Vec<XY> = vec![];
            for q in &run[1..run.len() - 1] {
                let other = mate.iter().min_by(|a, b| far(**a, *q).total_cmp(&far(**b, *q))).unwrap();
                let near = |p: XY| [run[0], run[run.len() - 1]].iter().any(|e| far(*e, p) < hidden);
                if far(*other, *q) < 2.5 * z.pitch() && !near(*q) {
                    corners.push(snapped(middle([*q, *other])));
                }
            }
            let ends = [run[run.len() - 1], mate[mate.len() - 1]];
            let mut leg = PairLeg::new(layer.clone(), s.at);
            for c in corners {
                let began = Instant::now();
                let lead = doc.pair_lead(&s.nets, &leg, z, c, c, true, way_on, 0.01, false).unwrap();
                slow.push(began.elapsed().as_secs_f64() * 1e3);
                clicks += 1;
                if let Some(at) = lead.gathered {
                    (leg.from, leg.alone) = (at, Some(lead.traces));
                } else if lead.clear && lead.end.is_none() {
                    leg.corners = lead.corners;
                } else {
                    refused += 1;
                }
            }
            // Onto the pads, or onto new vias where the old ones were.
            let mut lead;
            let mut vias = false;
            loop {
                let to = if vias { middle(ends) } else { ends[0] };
                let began = Instant::now();
                lead = doc.pair_lead(&s.nets, &leg, z, to, to, true, way_on, 0.02, vias).unwrap();
                slow.push(began.elapsed().as_secs_f64() * 1e3);
                if vias || lead.clear && lead.end.is_some() {
                    break;
                }
                vias = true;
            }
            let good = lead.clear && lead.end.is_some();
            println!(
                "note: {p} {layer} {:.1} mm, {} corners, {:.2?} to {:.2?}: {} skew {:.3}, {} pushed", span(&run), run.len() - 2, s.at, ends,
                if !good { "stuck" } else if vias { "drawn, onto new vias" } else { "drawn, onto the pads or vias" }, span(&lead.traces[0]) - span(&lead.traces[1]), lead.pushed.len()
            );
            if !good {
                continue;
            }
            let onto_vias = lead.end.is_some_and(|e| far(e[0], ends[0]) > 1e-3);
            let vias = [0, 1].map(|i| if onto_vias { vec![lead.end.unwrap()[i]] } else { vec![] });
            let halves = [0, 1].map(|i| Half { legs: vec![Leg { layer: layer.clone(), points: lead.traces[i].clone() }], vias: vias[i].clone() });
            doc.apply(&Edit::RoutePair { halves, width: z.width, via_size: z.via, via_drill: z.drill, keep_loops: false, shove: way_on == Way::Shove }).unwrap_or_else(|e| panic!("{p}: {e}"));
            done += 1;
            pushing += usize::from(!lead.pushed.is_empty());
        }
    }
    slow.sort_by(f64::total_cmp);
    let at = |k: f64| slow.get(((slow.len() as f64 * k) as usize).min(slow.len().saturating_sub(1))).copied().unwrap_or(0.);
    println!("fill: {name}: {done} of {tried} drawn, {pushing} pushing, {refused} of {clicks} corners refused; ms {:.0} middle, {:.0} at 90%, {:.0} most", at(0.5), at(0.9), at(1.));
    if let Some(out) = std::env::var_os("KICAD_TEST_OUT") {
        for (name, text) in [(name, doc.text().unwrap()), ("stripped", before.clone())] {
            std::fs::write(PathBuf::from(&out).join(format!("{name}.kicad_pcb")), text).unwrap();
        }
    }
    for _ in 0..done {
        doc.undo().unwrap();
    }
    assert!(doc.text().unwrap() == before);
}

/// Draws one pair through clicks given as `x,y x,y ...` on the board without its pairs, saying at
/// each what the tool found.
#[test]
#[ignore = "requires KICAD_TEST_BOARD, KICAD_TEST_CLICKS and the real Blood library"]
fn one_pair_is_drawn_through_these_places() {
    let mut doc = Document::open(std::path::Path::new(&std::env::var_os("KICAD_TEST_BOARD").unwrap())).unwrap();
    let clicks: Vec<XY> = std::env::var("KICAD_TEST_CLICKS").unwrap().split(' ').map(|p| {
        let (x, y) = p.split_once(',').unwrap();
        [x.parse().unwrap(), y.parse().unwrap()]
    }).collect();
    let way = if std::env::var_os("KICAD_TEST_SHOVE").is_some() { Way::Shove } else { Way::Walk };
    let s = doc.pair_start(clicks[0], "F.Cu", 0.3).unwrap();
    let z = sizes(&s);
    println!("note: {s:?}");
    let mut leg = PairLeg::new(s.layer.clone(), s.at);
    let mut k = 1;
    while k < clicks.len() {
        let c = clicks[k];
        let began = Instant::now();
        let lead = doc.pair_lead(&s.nets, &leg, z, c, c, true, way, 0.1, false).unwrap();
        println!(
            "fill: {c:?}: {}{}{} {:.0} ms, {:.2} and {:.2} mm", if lead.clear { "clear" } else { "BLOCKED" },
            if lead.gathered.is_some() { ", each alone so far" } else { "" }, if lead.end.is_some() { ", onto pads" } else { "" },
            began.elapsed().as_secs_f64() * 1e3, span(&lead.traces[0]), span(&lead.traces[1])
        );
        if !lead.clear {
            println!("note: {:.3?}", lead.traces);
            break;
        }
        if lead.end.is_some() {
            let halves = [0, 1].map(|i| Half { legs: vec![Leg { layer: s.layer.clone(), points: lead.traces[i].clone() }], vias: vec![] });
            doc.apply(&Edit::RoutePair { halves, width: z.width, via_size: z.via, via_drill: z.drill, keep_loops: false, shove: way == Way::Shove }).unwrap();
            let out = PathBuf::from(std::env::var_os("KICAD_TEST_OUT").unwrap());
            std::fs::write(out.join("one.kicad_pcb"), doc.text().unwrap()).unwrap();
            println!("note: {:.3?}", lead.traces);
            break;
        }
        match lead.gathered {
            Some(at) => (leg.from, leg.alone) = (at, Some(lead.traces)),
            None => leg.corners = lead.corners,
        }
        k += 1;
    }
}
