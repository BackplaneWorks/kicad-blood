use super::*;
use crate::editors::tools::{Edit, Leg, Way};
use crate::engine::Document;
use std::path::PathBuf;

/// On KICAD_TEST_BOARD, with inner layers: from vias and plated pads a short track, then each sort of
/// via, wherever they fit. Undone, the board is what it was. KICAD_TEST_OUT gets the board.
#[test]
#[ignore = "requires KICAD_TEST_BOARD and the real Blood library"]
fn vias_of_every_sort_on_a_real_board() {
    let mut doc = Document::open(&PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap())).unwrap();
    let before = doc.text().unwrap();
    let mut copper: Vec<_> = doc.layers().unwrap().into_iter().filter(|l| l.copper).collect();
    copper.sort_by_key(|l| (l.name == "B.Cu", l.name != "F.Cu", l.id));
    let copper: Vec<String> = copper.into_iter().map(|l| l.name).collect();
    let n = copper.len();
    assert!(n > 3, "inner layers");
    let span = |a: usize, b: usize, micro| Span { ends: [copper[a].clone(), copper[b].clone()], micro, size: if micro { 0.3 } else { 0.6 }, drill: if micro { 0.12 } else { 0.3 }, stack: None };
    let sorts = [span(0, 1, true), span(1, 0, false), span(1, 2, false), span(n - 1, n - 2, true), span(n - 1, 1, false)];
    let whole_time = std::time::Instant::now();
    let whole = crate::editors::sexpr::parse(&before).unwrap();
    let mut from = vec![];
    for f in whole.all("footprint") {
        let at = f.get("at").unwrap();
        let (x, y, turn) = (at.num(0).unwrap(), at.num(1).unwrap(), at.num(2).unwrap_or(0.).to_radians());
        for p in f.all("pad").filter(|p| p.arg(1) == "thru_hole" && p.get("net").is_some()) {
            let q = p.get("at").unwrap();
            let (px, py) = (q.num(0).unwrap(), q.num(1).unwrap());
            from.push([x + px * turn.cos() + py * turn.sin(), y - px * turn.sin() + py * turn.cos()]);
        }
    }
    from.extend(whole.all("via").filter(|v| v.items().len() > 6).map(|v| [0, 1].map(|i| v.get("at").unwrap().num(i).unwrap())));
    // A hole that no board takes: a reason, not a riddle.
    let first = doc.route_start(from[0], "F.Cu", 0.01).unwrap();
    doc.route_lead(&first.net, "F.Cu", [0.15, 0.6, 0.3], first.at, [first.at[0], first.at[1] + 1.5], first.at, true, Way::Walk, 0.01).unwrap();
    let thin = Span { size: 0.06, drill: 0.05, ..span(0, 1, false) };
    if let Err(e) = doc.via_fits(&first.net, first.at, [0.15, 0.6, 0.3], Some(&thin)) {
        assert!(e.contains("rules do not allow"), "{e}");
    }
    let class = first.micro;
    let (mut made, mut tried, mut refused, mut slow) = (vec![0; sorts.len()], 0, 0, [vec![], vec![]]);
    for (i, a) in from.into_iter().take(120).enumerate() {
        let k = i % sorts.len();
        let span = &sorts[k];
        let Ok(start) = doc.route_start(a, &span.ends[0], 0.01) else { continue };
        if start.layer != span.ends[0] {
            continue;
        }
        if whole_time.elapsed().as_secs() > 40 {
            break;
        }
        tried += 1;
        for turn in 0..8 {
            let b = [start.at[0] + 1.5 * f64::from(turn).mul_add(0.785398, 0.).cos(), start.at[1] + 1.5 * f64::from(turn).mul_add(0.785398, 0.).sin()];
            let b = b.map(|v| (v * 1e3).round() / 1e3);
            let lead = doc.route_lead(&start.net, &start.layer, [0.15, 0.6, 0.3], start.at, b, b, true, Way::Walk, 0.01).unwrap();
            let began = std::time::Instant::now();
            let fits = lead.clear && !lead.joined && doc.via_fits(&start.net, b, [0.15, 0.6, 0.3], Some(span)).unwrap_or_else(|e| {
                assert!(e.contains("rules do not allow"), "{e}");
                refused += 1;
                false
            });
            if lead.clear && !lead.joined {
                slow[usize::from(span.micro)].push(began.elapsed().as_secs_f64() * 1e3);
            }
            if !fits {
                continue;
            }
            let mut points = vec![start.at];
            points.extend(lead.points);
            let legs = vec![Leg { layer: start.layer.clone(), points }];
            let edit = Edit::Route { legs, vias: vec![b], spans: vec![Some(span.clone())], width: 0.15, via_size: 0.6, via_drill: 0.3, keep_loops: false, shove: i % 2 == 0 };
            doc.apply(&edit).unwrap_or_else(|e| panic!("{} at {b:?}: {e}", start.net));
            made[k] += 1;
            break;
        }
    }
    println!("result: micro size of the class {class:?}; {made:?} of {tried} tried, {refused} places refused by a rule, ms for others and micro {:.1?}", slow.map(|mut v| { v.sort_by(f64::total_cmp); (v.get(v.len() / 2).copied(), v.last().copied()) }));
    if let Some(out) = std::env::var_os("KICAD_TEST_OUT") {
        std::fs::write(out, doc.text().unwrap()).unwrap();
    }
    for _ in 0..made.iter().sum() {
        doc.undo().unwrap();
    }
    assert!(doc.text().unwrap() == before);
}

/// On KICAD_TEST_BOARD, one with room: a track in the way on one layer only bothers the vias that reach it.
#[test]
#[ignore = "requires KICAD_TEST_BOARD and the real Blood library"]
fn only_the_layers_of_a_via_count() {
    let mut doc = Document::open(&PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap())).unwrap();
    let sizes = [0.15, 0.6, 0.3];
    let (a, b) = ([30., 30.], [30., 34.]);
    let start = doc.route_start(a, "In4.Cu", 0.01).unwrap();
    let legs = vec![Leg { layer: "In4.Cu".into(), points: vec![a, b] }];
    doc.apply(&Edit::Route { legs, vias: vec![], spans: vec![], width: 0.15, via_size: 0.6, via_drill: 0.3, keep_loops: false, shove: false }).unwrap();
    let other = doc.route_start([32.54, 30.], "F.Cu", 0.01).unwrap();
    assert_ne!(start.net, other.net);
    let mut fits = |from: &str, to: &str, micro| {
        let span = Span { ends: [from.into(), to.into()], micro, size: if micro { 0.28 } else { 0.6 }, drill: if micro { 0.12 } else { 0.3 }, stack: None };
        doc.via_fits(&other.net, b, sizes, Some(&span)).unwrap()
    };
    let got = [fits("F.Cu", "In1.Cu", true), fits("F.Cu", "In3.Cu", false), fits("B.Cu", "In4.Cu", true), fits("In3.Cu", "In4.Cu", false), fits("B.Cu", "In1.Cu", false)];
    assert_eq!(got, [true, true, false, false, false]);
    assert!(!doc.via_fits(&other.net, b, sizes, None).unwrap());
}

#[test]
#[ignore = "requires a four-or-more-layer KICAD_TEST_BOARD and the Blood router"]
fn routing_toggle_works_with_current_and_legacy_routers() {
    let mut doc = Document::open(&PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap())).unwrap();
    let before = doc.text().unwrap();
    let outer = ["F.Cu".into(), "B.Cu".into()];
    let at = [12.5, 5.];
    doc.check_layer_change("F.Cu", "B.Cu", Some(&outer), None, at, None).unwrap();
    doc.check_layer_change("B.Cu", "F.Cu", Some(&outer), None, at, None).unwrap();
    doc.check_layer_change("In1.Cu", "F.Cu", Some(&outer), None, at, None).unwrap();
    assert!(doc.check_layer_change("F.Cu", "missing", None, None, at, None).is_err());
    assert_eq!(doc.text().unwrap(), before);
}

#[test]
#[ignore = "requires a four-or-more-layer KICAD_TEST_BOARD and the rigid-flex router"]
fn routing_toggle_respects_the_local_stack() {
    let mut doc = Document::open(&PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap())).unwrap();
    let before = doc.text().unwrap();
    let outer = ["F.Cu".into(), "B.Cu".into()];
    let inner = ["In1.Cu".into(), "In2.Cu".into()];
    let at = [12.5, 5.];
    // A resolved destination alone would also pass with an engine that ignores via_kind.
    let query = json!({
        "from": 0, "toggle": {"top": 0, "bottom": 2},
        "at": at_nm(at).unwrap(), "via_kind": "micro"
    });
    let reply = doc.engine.zone_read("route.layer_change", &query).unwrap();
    let result: Value = serde_json::from_str(&reply).unwrap();
    assert_eq!(result["ok"], true, "{reply}");
    assert_eq!(result["layer"], 4, "{reply}");
    assert_eq!(result["via_kind"], "micro", "{reply}");

    let back = RouteTarget { at: [16., 5.], layers: 1 << 2, hole_layers: 0 };
    assert_eq!(doc.check_layer_change("In1.Cu", "In2.Cu", Some(&inner), None, at, Some(back)).unwrap(), "B.Cu");
    let drilled = RouteTarget { hole_layers: u64::MAX, ..back };
    assert_eq!(doc.check_layer_change("In1.Cu", "In2.Cu", Some(&inner), None, at, Some(drilled)).unwrap(), "In2.Cu");
    let structure = json!({
        "schema_version":1,
        "stacks":[{"id":"f","name":"Flex","kind":"flex","copper_layers":[4,6],
                   "materials":[{"id":"m","thickness_nm":100000}]}],
        "regions":[{"id":"a","name":"Mid","stack_id":"f","shape":{"outline":[
            [10000000,0],[20000000,0],[20000000,10000000],[10000000,10000000]
        ]}}]
    });
    doc.engine.zone_read("route.set_structure", &structure).unwrap();
    doc.check_layer_change("In1.Cu", "In2.Cu", Some(&inner), None, at, None).unwrap();
    doc.check_layer_change("In2.Cu", "In1.Cu", Some(&inner), None, at, None).unwrap();
    let micro = Span { ends: inner.clone(), micro: true, size: 0.3, drill: 0.12, stack: None };
    doc.check_layer_change("In1.Cu", "In2.Cu", None, Some(&micro), at, None).unwrap();
    let blind = Span { ends: ["In1.Cu".into(), "F.Cu".into()], micro: false, size: 0.6, drill: 0.3, stack: None };
    assert!(doc.check_layer_change("In1.Cu", "F.Cu", None, Some(&blind), at, None).unwrap_err().contains("rigid-flex"));
    let reason = doc.check_layer_change("In1.Cu", "F.Cu", Some(&outer), None, at, None).unwrap_err();
    assert!(reason.contains("rigid-flex"), "{reason}");
    doc.check_layer_change("In1.Cu", "F.Cu", Some(&outer), None, [21., 5.], None).unwrap();
    assert_eq!(doc.text().unwrap(), before);
}
