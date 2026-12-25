use super::*;
use crate::engine::Document;
use std::collections::{BTreeMap, BTreeSet};
use core::prelude::v1::test;

fn zone(id: u64, x: f64, y: f64) -> ZoneLine {
    let outline = vec![vec![[x, y], [x + 10., y], [x + 10., y + 10.], [x, y + 10.]]];
    ZoneLine { id, priority: 0, layers: vec!["F.Cu".into()], outline, rule: false, filled: true }
}
fn square(x: i32, y: i32, side: i32) -> Vec<Point> {
    [(0, 0), (side, 0), (side, side), (0, side)].map(|(a, b)| Point::new(x + a, y + b)).to_vec()
}

#[test]
fn zones_that_touch_go_together_whatever_their_order() {
    // 3 touches 1 only through 2, which comes after it.
    let mut all = [zone(1, 0., 0.), zone(3, 18., 0.), zone(2, 9., 0.), zone(4, 40., 0.)];
    let sorted = |net: &str| {
        let zones: Vec<_> = all.iter().map(|z| (z, if z.id == 2 { net.to_string() } else { "GND".into() })).collect();
        sort_out(&zones)
    };
    assert_eq!(sorted("GND"), Merging { ids: vec![1, 2, 3], left: vec![(4, Apart::Away)] });
    assert_eq!(sorted("VCC").left, [(2, Apart::Net), (3, Apart::Away), (4, Apart::Away)]);
    all[1].layers = vec!["B.Cu".into()];
    all[3].rule = true;
    let zones: Vec<_> = all.iter().map(|z| (z, String::new())).collect();
    assert_eq!(sort_out(&zones).left, [(3, Apart::Layers), (4, Apart::Kind)]);
    // One that touches nothing does not keep the others apart.
    let all = [zone(4, 40., 0.), zone(1, 0., 0.), zone(2, 9., 0.)];
    let zones: Vec<_> = all.iter().map(|z| (z, String::new())).collect();
    assert_eq!(best(&zones), Merging { ids: vec![1, 2], left: vec![(4, Apart::Away)] });
}
#[test]
fn a_point_in_common_is_not_enough() {
    let union = |a: Vec<Point>, b: Vec<Point>| combine(&[vec![a]], &[vec![b]], OverlayRule::Union);
    // A whole side is.
    let side = union(square(0, 0, 100), square(100, 0, 100));
    assert!(side.len() == 1 && !pinched(&side[0]) && size(&side[0]) == 20000.);
    let corner = union(square(0, 0, 100), square(100, 100, 100));
    assert!(corner.len() > 1 || pinched(&corner[0]));
    // A hole that reaches the outline at a point.
    let mut ring = vec![square(0, 0, 100), square(20, 20, 40)];
    assert!(!pinched(&ring));
    ring[1] = [(0, 50), (30, 70), (30, 30)].map(|(x, y)| Point::new(x, y)).to_vec();
    assert!(pinched(&ring));
}
#[test]
fn an_outline_may_run_either_way_and_have_holes() {
    let text = r#"(zone (polygon (pts (xy 0 0) (xy 0 10) (xy 10 10) (xy 10 0))) (polygon (pts (xy 2 2) (xy 2 4) (xy 4 4) (xy 4 2))) (polygon (pts (xy 3 3) (xy 6 3) (xy 6 6) (xy 3 6))))"#;
    let area = covered(&crate::editors::sexpr::parse(text).unwrap()).unwrap();
    // The two holes overlap by one square millimetre.
    assert_eq!((area.len(), area[0].len(), size(&area[0]) / 1e12), (1, 2, 100. - 4. - 9. + 1.));
}
#[test]
fn an_arc_is_as_kicad_straightens_it() {
    // Ends exactly, and nothing further off than the error.
    let v = straightened([10., 0.], [0., 10.], [-10., 0.]);
    assert_eq!(v[0], [10., 0.]);
    assert!(v.len() > 20 && v.iter().all(|p| (p[0].hypot(p[1]) - 10.).abs() <= 0.001 && p[1] >= 0.));
    // The other way round.
    assert!(straightened([10., 0.], [0., -10.], [-10., 0.])[1][1] < 0.);
    assert_eq!(straightened([0., 0.], [5., 0.], [10., 0.]), [[0., 0.]]);
}
#[test]
fn copies_get_the_next_free_name() {
    let taken = ["GND", "GND_1", "A_x"].map(String::from);
    let names = ["GND", "GND_1", "A_x", "new", ""].map(|n| free_name(n, &taken));
    assert_eq!(names, ["GND_2", "GND_2", "A_x_1", "new", ""]);
}

/// On KICAD_TEST_BOARD: every pair of zones that touch is merged, and every zone is cut in ways
/// that leave a hole, a bite, two pieces and nothing. What comes out goes to KICAD_TEST_OUT as
/// JSON, for KiCad's own code to say whether it is right. Undo gives the same bytes.
#[test]
#[ignore = "requires KICAD_TEST_BOARD, KICAD_TEST_OUT and the real Blood library"]
fn merges_and_cuts_a_real_board() {
    let out = PathBuf::from(std::env::var("KICAD_TEST_OUT").unwrap());
    let mut doc = Document::open(&PathBuf::from(std::env::var("KICAD_TEST_BOARD").unwrap())).unwrap();
    let text = doc.text().unwrap();
    std::fs::write(out.join("board.kicad_pcb"), &text).unwrap();
    let start = doc.zones().unwrap();
    let ids = |doc: &mut Document| doc.zones().unwrap().iter().map(|z| z.id).collect::<BTreeSet<_>>();
    let names: BTreeMap<u64, String> = {
        let board = crate::editors::sexpr::parse(&text).unwrap();
        let own = |n: &&Sexpr| n.get("attr").is_none_or(|a| a.get("teardrop").is_none());
        let all: Vec<_> = board.all("zone").filter(own).map(|n| n.get("uuid").or(n.get("tstamp")).unwrap().arg(0)).collect();
        assert_eq!(all.len(), start.len());
        start.iter().map(|z| z.id).zip(all).collect()
    };
    let outlines = |doc: &mut Document, id: u64| doc.zones().unwrap().into_iter().find(|z| z.id == id).unwrap().outline;
    let most = std::env::var("KICAD_TEST_MOST").ok().and_then(|n| n.parse().ok()).unwrap_or(150);
    let (before, mut done) = (ids(&mut doc), vec![]);
    let mut refused = BTreeMap::new();
    'pairs: for (i, a) in start.iter().enumerate() {
        for b in &start[i + 1..] {
            if done.len() >= most {
                break 'pairs;
            }
            // The slow question only for those that can.
            if a.layers != b.layers || a.rule != b.rule || !crate::editors::corners::meet(&a.outline, &b.outline) {
                continue;
            }
            if doc.merging(&[a.id, b.id]).unwrap().ids.len() < 2 {
                continue;
            }
            let pair = [&names[&a.id], &names[&b.id]];
            match doc.apply(&Edit::MergeZones { ids: vec![a.id, b.id] }) {
                Ok(made) => {
                    assert_eq!(made, [a.id]);
                    let now = doc.zones().unwrap();
                    assert_eq!(now.iter().find(|z| z.id == a.id).unwrap().priority, a.priority.max(b.priority));
                    assert!(now.len() + 1 == start.len() && now.iter().all(|z| z.id != b.id));
                    done.push(serde_json::json!({"merge": pair, "result": [outlines(&mut doc, a.id)]}));
                    doc.undo().unwrap();
                }
                Err(e) => {
                    *refused.entry(e).or_insert(0) += 1;
                    done.push(serde_json::json!({"merge": pair, "result": null}));
                }
            }
        }
    }
    let merged = done.len();
    for z in start.iter().take(most / 2) {
        let all: Vec<XY> = z.outline[0].clone();
        let side = |k: usize, f: fn(f64, f64) -> f64, from: f64| all.iter().map(|p| p[k]).fold(from, f);
        let (x, y) = ([side(0, f64::min, f64::INFINITY), side(0, f64::max, f64::NEG_INFINITY)], [side(1, f64::min, f64::INFINITY), side(1, f64::max, f64::NEG_INFINITY)]);
        let at = |u: f64, v: f64| [x[0] + (x[1] - x[0]) * u, y[0] + (y[1] - y[0]) * v];
        let shapes = [
            // Inside, over a corner, right across, crossing itself, and all of it.
            vec![at(0.4, 0.4), at(0.6, 0.45), at(0.5, 0.6)],
            vec![at(0.7, 0.7), at(1.2, 0.7), at(1.2, 1.2), at(0.7, 1.2)],
            vec![at(0.45, -0.1), at(0.55, -0.1), at(0.52, 1.1), at(0.42, 1.1)],
            vec![at(0.2, 0.2), at(0.8, 0.8), at(0.8, 0.2), at(0.2, 0.8)],
            vec![at(-0.1, -0.1), at(1.1, -0.1), at(1.1, 1.1), at(-0.1, 1.1)],
        ];
        for points in shapes {
            let name = &names[&z.id];
            let result = match doc.apply(&Edit::CutZone { id: z.id, points: points.clone() }) {
                Ok(made) => {
                    let now = ids(&mut doc);
                    let mut all: Vec<u64> = now.difference(&before).copied().collect();
                    all.extend(now.contains(&z.id).then_some(z.id));
                    assert_eq!(made, if all.is_empty() { vec![] } else { vec![z.id] });
                    assert!(doc.zones().unwrap().iter().all(|n| !all.contains(&n.id) || !n.filled));
                    let v: Vec<_> = all.iter().map(|id| outlines(&mut doc, *id)).collect();
                    doc.undo().unwrap();
                    serde_json::json!(v)
                }
                Err(e) => {
                    *refused.entry(e).or_insert(0) += 1;
                    serde_json::Value::Null
                }
            };
            done.push(serde_json::json!({"cut": name, "with": points, "result": result}));
        }
    }
    assert!(doc.text().unwrap() == text);
    std::fs::write(out.join("done.json"), serde_json::to_vec(&done).unwrap()).unwrap();
    println!("result: {} zones, {merged} merges, {} cuts, refused {refused:?}", start.len(), done.len() - merged);
}

/// A zone of silkscreen: no net, filled like any other, and what KiCad makes of it is for `KICAD_TEST_OUT`.
#[test]
#[ignore = "requires the real Blood library"]
fn a_zone_lies_on_silkscreen() {
    use crate::editors::{sexpr::parse, tools::ZoneSpec};
    let folder = std::env::var_os("KICAD_TEST_OUT").map_or(std::env::temp_dir(), std::path::PathBuf::from);
    let file = folder.join("silk.kicad_pcb");
    std::fs::write(&file, r#"(kicad_pcb (version 20260206) (generator "pcbnew") (generator_version "10.0") (general (thickness 1.6)) (paper "A4") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (7 "B.SilkS" user) (25 "Edge.Cuts" user)) (setup (pad_to_mask_clearance 0)) (net 0 "") (net 1 "A")
        (segment (start 20 20) (end 30 20) (width 0.2) (layer "F.Cu") (net "A") (uuid "11111111-0000-4000-8000-000000000001"))
        (gr_text "KO" (at 20 20 0) (layer "F.SilkS" knockout) (uuid "11111111-0000-4000-8000-000000000002") (effects (font (size 2 2) (thickness 0.3))))
        (gr_rect (start 5 5) (end 45 45) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts") (uuid "11111111-0000-4000-8000-000000000003")))"#).unwrap();
    let mut doc = Document::open(&file).unwrap();
    let spec = ZoneSpec { net: "A".into(), ..ZoneSpec::default() };
    let points = vec![[10., 10.], [40., 10.], [40., 40.], [10., 40.]];
    let id = doc.apply(&Edit::Zone { layer: "F.SilkS".into(), points: points.clone(), spec: spec.clone() }).unwrap()[0];
    let names = |doc: &mut Document, id: u64| doc.properties(id).unwrap().into_iter().filter(|p| p.2).map(|p| p.0).collect::<Vec<_>>();
    let own = names(&mut doc, id);
    assert!(own.contains(&"Minimum width".into()) && !own.iter().any(|k| ["Net", "Priority", "Clearance", "Pad connection"].contains(&k.as_str())), "{own:?}");
    assert!(doc.apply(&Edit::SetProperty { id, key: "Net".into(), value: "A".into() }).is_err());
    let both = ZoneSpec { layers: vec!["F.Cu".into()], ..spec.clone() };
    assert!(doc.apply(&Edit::Zone { layer: "F.SilkS".into(), points: points.clone(), spec: both }).is_err());
    let two = ZoneSpec { layers: vec!["B.SilkS".into()], ..spec.clone() };
    doc.apply(&Edit::Zone { layer: "F.SilkS".into(), points: vec![[41., 10.], [44., 10.], [44., 40.]], spec: two }).unwrap();
    let filled = doc.start_fill().unwrap().run().unwrap();
    doc.finish_fill(None, filled).unwrap();
    let node = parse(&doc.text().unwrap()).unwrap();
    let on: Vec<BTreeSet<String>> = node.all("zone").map(|z| z.all("filled_polygon").map(|p| p.get("layer").unwrap().arg(0)).collect()).collect();
    assert_eq!(on, [BTreeSet::from(["F.SilkS".to_owned()]), BTreeSet::from(["F.SilkS".to_owned(), "B.SilkS".to_owned()])]);
    let zone = node.get("zone").unwrap();
    assert!(zone.get("net").is_none() && zone.get("filled_polygon").is_some(), "{}", zone.compact());
    doc.save().unwrap();
    // A pour of copper that moves to silkscreen loses its net.
    let copper = doc.apply(&Edit::Zone { layer: "F.Cu".into(), points, spec }).unwrap()[0];
    assert!(names(&mut doc, copper).contains(&"Net".into()));
    doc.apply(&Edit::SetProperty { id: copper, key: "Layer".into(), value: "B.SilkS".into() }).unwrap();
    let node = parse(&doc.text().unwrap()).unwrap();
    assert!(node.all("zone").all(|z| z.get("net").is_none()));
}
