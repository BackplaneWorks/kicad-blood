//! Parts dragged with their tracks on a small board, then on a real one for KiCad's rules check to judge.
use super::*;
use crate::editors::sexpr;
use std::path::PathBuf;

fn id(n: u32) -> String {
    format!("22222222-2222-4222-8222-2222222222{n:02}")
}
fn track(n: u32, net: &str, a: XY, b: XY) -> String {
    format!(r#"(segment (start {} {}) (end {} {}) (width 0.2) (layer "F.Cu") (net "{net}") (uuid "{}"))"#, a[0], a[1], b[0], b[1], id(n))
}
fn open(name: &str, items: &str) -> Document {
    let pad = |n: u32, name: &str, x: f64, net: &str| format!(r#"(pad "{name}" smd roundrect (at {x} 0) (size 1 1.4) (layers "F.Cu" "F.Mask" "F.Paste") (roundrect_rratio 0.25) (net "{net}") (uuid "{}"))"#, id(n));
    let part = format!(
        r#"(footprint "T:P" (layer "F.Cu") (uuid "{}") (at 20 20) (property "Reference" "U1" (at 0 -2) (layer "F.SilkS") (uuid "{}") (effects (font (size 1 1) (thickness 0.15)))) {} {} {} {})"#,
        id(50), id(51), pad(52, "1", -3., "A"), pad(53, "2", -1., "B"), pad(54, "3", 1., "C"), pad(55, "4", 3., "C")
    );
    let edge = r#"(gr_rect (start 0 0) (end 60 40) (stroke (width 0.05) (type default)) (fill no) (layer "Edge.Cuts") (uuid "33333333-3333-4333-8333-333333333333"))"#;
    let path = std::env::temp_dir().join(format!("{name}-{}.kicad_pcb", std::process::id()));
    std::fs::write(&path, format!(r#"(kicad_pcb (version 20260206) (generator "pcbnew") (generator_version "10.99") (general (thickness 1.6)) (paper "A4") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (1 "F.Mask" user) (13 "F.Paste" user) (25 "Edge.Cuts" user)) (setup (pad_to_mask_clearance 0)) {edge} {part} {items})"#)).unwrap();
    let doc = Document::open(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    doc
}
/// The tracks of a net as lines of points, by the UUID they have.
fn tracks(doc: &mut Document, net: &str) -> Vec<(String, Vec<XY>)> {
    let tree = sexpr::parse(&doc.text().unwrap()).unwrap();
    let of = |n: &Sexpr| (n.get("uuid").unwrap().arg(0), ["start", "mid", "end"].iter().filter_map(|k| n.xy(k)).collect::<Vec<_>>());
    tree.items().iter().filter(|n| matches!(n.key(), "segment" | "arc") && n.get("net").unwrap().arg(0) == net).map(of).collect()
}
fn ends_at(all: &[(String, Vec<XY>)], p: XY) -> bool {
    all.iter().any(|t| [t.1[0], t.1[t.1.len() - 1]].iter().any(|q| away(*q, p) < 1e-6))
}

#[test]
fn an_outline_is_edge_and_lines_across() {
    let all = filled(&[[0., 0.], [6., 0.], [6., 6.], [0., 6.]], 1);
    assert_eq!(all.len(), 4 + 5);
    let small = Stroke { ends: [[3., 3.], [3., 3.]], width: 0.3, layers: 1, hole: false };
    assert!(all.iter().any(|s| s.gap(&small) < 0.), "what lies inside is met");
    assert!(all.iter().all(|s| s.gap(&Stroke { ends: [[8., 3.], [8., 3.]], ..small }) > 1.8));
}

#[test]
#[ignore = "requires the real Blood library"]
fn a_part_takes_its_tracks_along() {
    let items = [
        // Pad 1 by a bend to a fixed via; pad 2 beside its middle.
        track(1, "A", [17., 20.], [12., 20.]),
        track(2, "A", [12., 20.], [10., 22.]),
        format!(r#"(via (at 10 22) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net "A") (uuid "{}"))"#, id(3)),
        track(4, "B", [19.2, 20.4], [19.2, 30.]),
        // Pads 3 and 4 by a line with a curve in it.
        track(5, "C", [21., 20.], [21., 16.]),
        format!(r#"(arc (start 21 16) (mid 22 15) (end 23 16) (width 0.2) (layer "F.Cu") (net "C") (uuid "{}"))"#, id(6)),
        track(7, "C", [23., 16.], [23., 20.]),
        // Not on it, and in the way farther down.
        track(8, "D", [14., 25.], [18., 25.]),
    ].concat();
    let mut doc = open("part", &items);
    let was = doc.text().unwrap();
    let part = doc.find(&id(50)).unwrap();
    let held = doc.hold_block(&[part], [20., 20.]).unwrap().unwrap();
    assert_eq!((held.runs.len(), held.block().unwrap().len(), held.stays()), (2, 1 + 3, 0), "{held:?}");
    let lead = doc.drag_lead(&held, [21., 21.], Way::Walk).unwrap();
    assert!(lead.clear, "{lead:?}");
    // Down onto the track below; free of the rules it goes there.
    assert!(!doc.drag_lead(&held, [20., 24.8], Way::Walk).unwrap().clear);
    assert!(doc.drag_lead(&held, [20., 24.8], Way::Free).unwrap().clear);
    // The bare end of the track of net D is in the way of the pad alone.
    assert!(!doc.drag_lead(&held, [21.5, 24.2], Way::Walk).unwrap().clear);
    assert!(doc.drag_lead(&held, [21.5, 23.], Way::Walk).unwrap().clear);
    // Off the board.
    assert!(!doc.drag_lead(&held, [57., 20.], Way::Walk).unwrap().clear);
    let made = doc.apply(&Edit::Drag { ids: vec![part], delta: [1., 1.] }).unwrap();
    assert_eq!(made, [part]);
    let (a, b, c) = (tracks(&mut doc, "A"), tracks(&mut doc, "B"), tracks(&mut doc, "C"));
    assert!(ends_at(&a, [18., 21.]) && ends_at(&a, [10., 22.]), "{a:?}");
    assert!(ends_at(&b, [20.2, 21.4]) && ends_at(&b, [19.2, 30.]), "{b:?}");
    assert_eq!(c.iter().find(|t| t.0 == id(6)).unwrap().1, [[22., 17.], [23., 16.], [24., 17.]]);
    assert!(c.len() == 3 && ends_at(&c, [22., 21.]) && ends_at(&c, [24., 21.]), "{c:?}");
    for t in a.iter().chain(&b) {
        let [p, q] = [t.1[0], t.1[1]].map(|p| p.map(|v| (v * 1e6).round()));
        let d = [(p[0] - q[0]).abs(), (p[1] - q[1]).abs()];
        assert!(d[0] < 1.5 || d[1] < 1.5 || (d[0] - d[1]).abs() < 1.5, "{t:?} is not at 45 degrees");
    }
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == was);
}

#[test]
#[ignore = "requires the real Blood library"]
fn a_block_of_vias_and_tracks() {
    let via = |n: u32, x: f64, y: f64| format!(r#"(via (at {x} {y}) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net "A") (uuid "{}"))"#, id(n));
    // A chain of vias and tracks; the middle two vias and the track between them are selected.
    let items = [via(1, 5., 5.), track(2, "A", [5., 5.], [10., 5.]), via(3, 10., 5.), track(4, "A", [10., 5.], [15., 5.]), via(5, 15., 5.), track(6, "A", [15., 5.], [20., 5.]), via(7, 20., 5.),
        // One ends on the middle of the selected track.
        track(8, "A", [12., 5.], [12., 12.])].concat();
    let mut doc = open("chain", &items);
    let ids: Vec<u64> = [3, 4, 5].map(|n| doc.find(&id(n)).unwrap()).to_vec();
    let held = doc.hold_block(&ids, [10., 5.]).unwrap().unwrap();
    assert_eq!((held.block().unwrap().len(), held.runs.len()), (3, 3), "{held:?}");
    let was = doc.text().unwrap();
    doc.apply(&Edit::Drag { ids: ids.clone(), delta: [0., 2.] }).unwrap();
    let a = tracks(&mut doc, "A");
    assert_eq!(a.iter().find(|t| t.0 == id(4)).unwrap().1, [[10., 7.], [15., 7.]]);
    assert!([[5., 5.], [10., 7.], [15., 7.], [20., 5.], [12., 7.], [12., 12.]].iter().all(|p| ends_at(&a, *p)), "{a:?}");
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == was);
    // A selected track that fixed vias hold goes sideways, beside a via that moves.
    let ids = [doc.find(&id(3)).unwrap(), doc.find(&id(6)).unwrap()];
    let held = doc.hold_block(&ids, [10., 5.]).unwrap().unwrap();
    let Grip::Block(b) = &held.grip else { panic!() };
    assert_eq!(b.goes.iter().filter(|g| **g == Goes::Side).count(), 1, "{held:?}");
    // Drawings are not dragged this way.
    let edge = doc.find("33333333-3333-4333-8333-333333333333").unwrap();
    assert!(doc.hold_block(&[edge, ids[0]], [0., 0.]).unwrap().is_none());
}

#[test]
#[ignore = "requires the real Blood library"]
fn pieces_of_grouped_tracks_stay_in_the_group() {
    let items = [
        track(1, "A", [17., 20.], [10., 20.]), track(4, "B", [19., 20.], [19., 30.]),
        track(8, "D", [30., 5.], [40., 5.]), track(9, "D", [40., 5.], [40., 12.]),
        format!(r#"(group "inner" (uuid "{}") (members "{}" "{}"))"#, id(20), id(8), id(9)),
        format!(r#"(group "outer" (uuid "{}") (members "{}" "{}"))"#, id(21), id(1), id(20)),
    ].concat();
    let mut doc = open("grouped", &items);
    let was = doc.text().unwrap();
    // The members of a group by its name; each of them has to be there.
    let members = |doc: &mut Document, name: &str| -> Vec<String> {
        let text = doc.text().unwrap();
        let tree = sexpr::parse(&text).unwrap();
        let Some(group) = tree.all("group").find(|g| g.arg(0) == name) else { return vec![] };
        let all = group.get("members").unwrap();
        let all: Vec<String> = (1..all.items().len()).map(|j| all.arg(j - 1)).collect();
        assert!(all.iter().all(|m| tree.items().iter().any(|n| n.get("uuid").is_some_and(|u| u.arg(0) == *m))), "{all:?}");
        all
    };
    let part = doc.find(&id(50)).unwrap();
    assert_eq!(doc.apply(&Edit::Drag { ids: vec![part], delta: [1., 3.] }).unwrap(), [part]);
    // Net A is all in the outer group, net B is in none.
    let a: Vec<String> = tracks(&mut doc, "A").into_iter().map(|t| t.0).collect();
    let mut want = [a.clone(), vec![id(20)]].concat();
    want.sort();
    assert!(a.len() > 1 && tracks(&mut doc, "B").len() > 1);
    assert_eq!(members(&mut doc, "outer"), want);
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == was);
    // The two halves of one that is broken.
    let one = doc.find(&id(8)).unwrap();
    doc.apply(&Edit::BreakTrack { id: one, at: [34., 5.], grid: None }).unwrap();
    assert_eq!(members(&mut doc, "inner").len(), 3);
    doc.undo().unwrap();
    // A rounded corner.
    let two = [8, 9].map(|n| doc.find(&id(n)).unwrap()).to_vec();
    doc.apply(&Edit::CutCorners { ids: two.clone(), how: crate::editors::tools::Corner::Fillet { radius: 1. } }).unwrap();
    assert_eq!(members(&mut doc, "inner").len(), 3);
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == was);
    // One of them deleted, then the other: the group goes with its last.
    doc.apply(&Edit::Delete { ids: vec![one] }).unwrap();
    assert_eq!(members(&mut doc, "inner"), [id(9)]);
    let last = doc.find(&id(9)).unwrap();
    assert!(doc.parent_group(&[last], false).unwrap().is_some());
    doc.apply(&Edit::Delete { ids: vec![last] }).unwrap();
    assert_eq!((members(&mut doc, "inner").len(), members(&mut doc, "outer")), (0, vec![id(1)]));
    doc.undo().unwrap();
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == was);
}

/// A via and a track push one that is in a group inside of another, and its pieces stay in it.
#[test]
#[ignore = "requires the real Blood library with groups in route.drag"]
fn grouped_tracks_are_pushed() {
    let items = [
        format!(r#"(via (at 6 10) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net "A") (uuid "{}"))"#, id(3)),
        track(1, "A", [6., 10.], [2., 10.]), track(2, "A", [2., 30.], [8., 30.]), track(5, "A", [8., 30.], [8., 36.]),
        track(8, "D", [10., 2.], [10., 26.]), track(9, "D", [10., 26.], [10., 38.]),
        format!(r#"(group "inner" (uuid "{}") (members "{}" "{}"))"#, id(20), id(8), id(9)),
        format!(r#"(group "outer" (uuid "{}") (members "{}"))"#, id(21), id(20)),
    ].concat();
    let mut doc = open("pushed", &items);
    let was = doc.text().unwrap();
    for (n, from, to) in [(3, [6., 10.], [9.8, 10.]), (5, [8., 33.], [9.8, 33.])] {
        let one = doc.find(&id(n)).unwrap();
        let held = doc.hold_track(&[one], from, false, false).unwrap().unwrap();
        let lead = doc.drag_lead(&held, to, Way::Shove).unwrap();
        println!("note: {n} {lead:?}");
        assert!(lead.clear && !lead.round && away(lead.to, to) < 1e-6, "{n}: {lead:?}");
        doc.apply(&Edit::DragTrack { ids: vec![one], from, to, way: Way::Shove, free: false, alone: false }).unwrap();
        let mut pieces: Vec<String> = tracks(&mut doc, "D").into_iter().map(|t| t.0).collect();
        pieces.sort();
        let tree = sexpr::parse(&doc.text().unwrap()).unwrap();
        let of = |name: &str| {
            let m = tree.all("group").find(|g| g.arg(0) == name).unwrap().get("members").unwrap();
            (1..m.items().len()).map(|j| m.arg(j - 1)).collect::<Vec<_>>()
        };
        assert!(pieces.len() > 2, "{n} pushed nothing");
        assert_eq!((of("inner"), of("outer")), (pieces, vec![id(20)]), "{n}");
        if let Some(out) = std::env::var_os("KICAD_TEST_OUT") {
            doc.save_as(&PathBuf::from(out).join(format!("pushed-{n}.kicad_pcb"))).unwrap();
        }
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == was);
    }
}

#[test]
#[ignore = "requires the real Blood library"]
fn groups_hear_of_what_a_batch_does() {
    let items = [
        track(8, "D", [30., 5.], [40., 5.]), track(9, "D", [40., 5.], [40., 12.]), track(1, "E", [30., 9.], [35., 9.]),
        format!(r#"(group "inner" (uuid "{}") (members "{}" "{}"))"#, id(20), id(8), id(9)),
        format!(r#"(group "outer" (uuid "{}") (members "{}" "{}"))"#, id(21), id(1), id(20)),
    ].concat();
    let text = open("batches", &items).text().unwrap();
    let path = std::env::temp_dir().join(format!("batches-{}.kicad_pcb", std::process::id()));
    std::fs::write(&path, &text).unwrap();
    // Members of the inner and the outer group after both tracks of the inner one went.
    let after = |pieces: usize, dropped: bool| {
        let mut doc = super::super::super::open_doc(&path).unwrap();
        let ids = [8, 9].map(|n| doc.stable[&uuid_words(&id(n)).unwrap()]);
        let mut batch = Batch { gone: ids.map(|i| doc.get(i).unwrap()).to_vec(), ..Batch::default() };
        for n in 0..pieces {
            let mut piece = doc.expression(doc.get(ids[0]).unwrap()).unwrap();
            piece.set(sexpr::list("uuid", [sexpr::quote(&id(30 + n as u32))]));
            batch.put.push(piece);
            batch.born.push((id(30 + n as u32), ids[0]));
        }
        if dropped {
            batch.born.push((id(39), ids[1]));
        }
        doc.commit_batch("", "Test", batch).unwrap();
        let text = decode_snapshot(doc.render().unwrap()).unwrap();
        let tree = sexpr::parse(&text).unwrap();
        ["inner", "outer"].map(|name| tree.all("group").find(|g| g.arg(0) == name).map(|g| {
            let m = g.get("members").unwrap();
            (1..m.items().len()).map(|j| m.arg(j - 1)).collect::<Vec<_>>()
        }))
    };
    // The outer one hears that the inner one is gone, also when a piece of it was dropped again.
    assert_eq!(after(0, false), [None, Some(vec![id(1)])]);
    assert_eq!(after(0, true), [None, Some(vec![id(1)])]);
    // A piece keeps the inner one.
    assert_eq!(after(1, true), [Some(vec![id(30)]), Some(vec![id(1), id(20)])]);
    std::fs::remove_file(&path).unwrap();
}

#[test]
#[ignore = "requires the real Blood library with route.moved_hits"]
fn pads_keep_to_custom_rules_and_keepouts() {
    let area = |pads: &str| format!(r#"(zone (net "") (layer "F.Cu") (uuid "{}") (hatch edge 0.5) (keepout (tracks allowed) (vias allowed) (pads {pads}) (copperpour allowed) (footprints allowed)) (polygon (pts (xy 42 17) (xy 46 17) (xy 46 23) (xy 42 23))))"#, id(40));
    let ask = |rule: &str, pads: &str, y: f64, to: XY| {
        let text = open("ruled", &[track(1, "A", [17., 20.], [12., 20.]), track(8, "D", [14., y], [18., y]), area(pads)].concat()).text().unwrap();
        let folder = std::env::temp_dir().join(format!("ruled-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let at = folder.join("ruled.kicad_pcb");
        std::fs::write(&at, text).unwrap();
        // The tracks are thinner than the project allows, which must not switch its rules off.
        std::fs::write(at.with_extension("kicad_pro"), r#"{"board":{"design_settings":{"rules":{"min_track_width":0.3}}},"meta":{"filename":"ruled.kicad_pro","version":3},"net_settings":{"classes":[{"name":"Default","clearance":0.2,"track_width":0.2,"via_diameter":0.6,"via_drill":0.3}]}}"#).unwrap();
        std::fs::write(at.with_extension("kicad_dru"), format!("(version 1)\n{rule}")).unwrap();
        let mut doc = Document::open(&at).unwrap();
        let part = doc.find(&id(50)).unwrap();
        let held = doc.hold_block(&[part], [20., 20.]).unwrap().unwrap();
        let Grip::Block(b) = &held.grip else { panic!() };
        let before = b.rigid.as_ref().expect("the engine was not asked").before.contains(&(id(52), id(8)));
        let clear = doc.drag_lead(&held, to, Way::Walk).unwrap().clear;
        std::fs::remove_dir_all(&folder).unwrap();
        (before, clear)
    };
    let clear = |rule: &str, pads: &str, to: XY| ask(rule, pads, 25., to).1;
    let far = r#"(rule "far" (condition "A.NetName == 'D'") (constraint clearance (min 1.5mm)))"#;
    // A gap of 2.2, then of 1 mm.
    assert_eq!([clear(far, "allowed", [20., 22.]), clear(far, "allowed", [20., 23.2]), clear("", "allowed", [20., 23.2])], [true, false, true]);
    // 0.6 mm where the rule wants 0.8: more is a step in the right direction, less is not, though the class only asks for 0.2.
    let near = r#"(rule "near" (condition "A.NetName == 'D'") (constraint clearance (min 0.8mm)))"#;
    assert_eq!([ask(near, "allowed", 21.4, [20., 19.9]), ask(near, "allowed", 21.4, [20., 20.2])], [(true, true), (true, false)]);
    assert_eq!([clear("", "allowed", [41., 20.]), clear("", "not_allowed", [41., 20.])], [true, false]);
}

/// The bore of pad 1 lies too close to that of a via of its own net, and its copper is off to the side.
#[test]
#[ignore = "requires the real Blood library with route.moved_hits"]
fn plated_bores_come_no_closer() {
    let via = format!(r#"(via (at 17 20.5) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net "A") (uuid "{}"))"#, id(9));
    let was = open("bores", &via).text().unwrap();
    let from = was.find("(pad \"1\"").unwrap();
    let to = from + was[from..].find("(pad \"2\"").unwrap();
    let pad = format!(r#"(pad "1" thru_hole circle (at -3 0) (size 0.8 0.8) (drill 0.3 (offset 0.2 0)) (layers "*.Cu" "*.Mask") (net "A") (uuid "{}")) "#, id(52));
    let folder = std::env::temp_dir().join(format!("bores-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let at = folder.join("bores.kicad_pcb");
    std::fs::write(&at, [&was[..from], &pad, &was[to..]].concat()).unwrap();
    std::fs::write(at.with_extension("kicad_pro"), r#"{"board":{"design_settings":{"rules":{"min_hole_to_hole":0.25}}},"meta":{"filename":"bores.kicad_pro","version":3},"net_settings":{"classes":[{"name":"Default","clearance":0.2,"track_width":0.2,"via_diameter":0.6,"via_drill":0.3}]}}"#).unwrap();
    let mut doc = Document::open(&at).unwrap();
    let part = doc.find(&id(50)).unwrap();
    let held = doc.hold_block(&[part], [20., 20.]).unwrap().unwrap();
    let Grip::Block(b) = &held.grip else { panic!() };
    let before = b.rigid.as_ref().expect("the engine was not asked").before.contains(&(id(52), id(9)));
    // Away with its copper but closer with its bore, then away with both.
    let clear = [[20.1, 20.025], [20.1, 19.975]].map(|to| doc.drag_lead(&held, to, Way::Walk).unwrap().clear);
    std::fs::remove_dir_all(&folder).unwrap();
    assert_eq!((before, clear), (true, [false, true]));
}

#[test]
#[ignore = "requires the real Blood library"]
fn a_curve_goes_round_what_is_in_its_way() {
    // A quarter circle of radius 6 between two straight tracks, and a via of another net inside of it.
    let k = 6. - 6. / 2f64.sqrt();
    let items = [
        track(1, "A", [45., 5.], [36., 5.]),
        format!(r#"(arc (start 36 5) (mid {:.6} {:.6}) (end 30 11) (width 0.2) (layer "F.Cu") (net "A") (uuid "{}"))"#, 30. + k, 5. + k, id(2)),
        track(3, "A", [30., 11.], [30., 16.]),
        format!(r#"(via (at 33.1 8.1) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net "B") (uuid "{}"))"#, id(4)),
    ].concat();
    let mut doc = open("round", &items);
    let was = doc.text().unwrap();
    let arc = doc.find(&id(2)).unwrap();
    let from = [30. + k, 5. + k];
    let held = doc.hold_track(&[arc], from, false, false).unwrap().unwrap();
    let to = [33.1, 8.1];
    let lead = doc.drag_lead(&held, to, Way::Walk).unwrap();
    assert!(lead.clear && lead.round, "{lead:?}");
    doc.apply(&Edit::DragTrack { ids: vec![arc], from, to, way: Way::Walk, free: false, alone: false }).unwrap();
    let all = tracks(&mut doc, "A");
    println!("note: {all:?}");
    // From one far end to the other without a gap, and still partly a curve.
    let mut at = [45., 5.];
    let mut left = all.clone();
    while let Some(i) = left.iter().position(|t| [t.1[0], t.1[t.1.len() - 1]].iter().any(|p| away(*p, at) < 1e-6)) {
        let t = left.remove(i).1;
        at = if away(t[0], at) < 1e-6 { t[t.len() - 1] } else { t[0] };
    }
    assert!(left.is_empty() && away(at, [30., 16.]) < 1e-6, "{left:?} {at:?}");
    assert!(all.iter().any(|t| t.1.len() == 3 && t.0 == id(2)), "nothing is left of the curve");
    if let Some(out) = std::env::var_os("KICAD_TEST_OUT") {
        doc.save_as(&PathBuf::from(out).join("round.kicad_pcb")).unwrap();
    }
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == was);
}

/// Grouped tracks of a real board broken and deleted; KiCad has to find the same groups in what is saved.
#[test]
#[ignore = "requires KICAD_TEST_GROUP_BOARD, KICAD_TEST_OUT and the real Blood library"]
fn grouped_tracks_on_a_real_board() {
    let mut doc = Document::open(&PathBuf::from(std::env::var_os("KICAD_TEST_GROUP_BOARD").unwrap())).unwrap();
    let was = doc.text().unwrap();
    let tree = sexpr::parse(&was).unwrap();
    let all: HashSet<String> = tree.all("group").flat_map(|g| { let m = g.get("members").unwrap().clone(); (1..m.items().len()).map(move |j| m.arg(j - 1)) }).collect();
    let some: Vec<(String, [XY; 2])> = tree.all("segment").filter_map(|n| Some((n.get("uuid")?.arg(0), [n.xy("start")?, n.xy("end")?])))
        .filter(|t| all.contains(&t.0) && away(t.1[0], t.1[1]) > 1.).step_by(7).take(60).collect();
    let (mut broken, mut gone) = (0, 0);
    for (i, (uuid, [a, b])) in some.iter().enumerate() {
        let id = doc.find(uuid).unwrap();
        if i % 3 == 2 {
            doc.apply(&Edit::Delete { ids: vec![id] }).unwrap();
            gone += 1;
        } else {
            doc.apply(&Edit::BreakTrack { id, at: [(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.], grid: None }).unwrap();
            broken += 1;
        }
    }
    let after = sexpr::parse(&doc.text().unwrap()).unwrap();
    let count = |t: &Sexpr| t.all("group").map(|g| g.get("members").unwrap().items().len() - 1).sum::<usize>();
    println!("note: {broken} broken, {gone} deleted; {} members, then {}", count(&tree), count(&after));
    assert_eq!(count(&after), count(&tree) + broken - gone);
    let out = PathBuf::from(std::env::var_os("KICAD_TEST_OUT").unwrap()).join("groups.kicad_pcb");
    doc.save_as(&out).unwrap();
    for _ in 0..broken + gone { doc.undo().unwrap(); }
    assert!(doc.text().unwrap() == was);
}

/// How long the largest parts of a real board take to pick up and to move.
#[test]
#[ignore = "requires KICAD_TEST_BOARD and the real Blood library"]
fn largest_parts_take_so_long() {
    let mut doc = Document::open(&PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap())).unwrap();
    let tree = sexpr::parse(&doc.text().unwrap()).unwrap();
    let mut parts: Vec<(usize, String)> = tree.all("footprint").filter_map(|n| Some((n.all("pad").count(), n.get("uuid")?.arg(0)))).collect();
    parts.sort_by_key(|p| std::cmp::Reverse(p.0));
    for (pads, uuid) in &parts[..parts.len().min(6)] {
        let part = doc.find(uuid).unwrap();
        let ms = |c: std::time::Instant| c.elapsed().as_secs_f64() * 1e3;
        let clock = std::time::Instant::now();
        let held = doc.hold_block(&[part], [0.; 2]).unwrap().unwrap();
        let hold = ms(clock);
        let before = held_before(&held);
        let mut all: Vec<(f64, bool)> = (0..24).map(|i| {
            let (s, c) = (f64::from(i) * 0.7).sin_cos();
            let far = 0.02 * f64::from(i % 8 + 1);
            let clock = std::time::Instant::now();
            let clear = doc.drag_lead(&held, [far * c, far * s], Way::Walk).unwrap().clear;
            (ms(clock), clear)
        }).collect();
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        // Back where it was nothing new is in the way, so all of it has to be asked about.
        let clock = std::time::Instant::now();
        let clear = doc.drag_lead(&held, [0.; 2], Way::Walk).unwrap().clear;
        println!("time: {pads} pads, {before} pairs too close before; hold {hold:.0} ms, back where it was {:.1} ms ({clear}), moves {:.1} middle, {:.1} most, {} clear", ms(clock), all[12].0, all[23].0, all.iter().filter(|a| a.1).count());
    }
}
fn held_before(held: &Held) -> usize {
    let Grip::Block(b) = &held.grip else { return 0 };
    b.rigid.as_ref().map_or(0, |r| r.before.len())
}

/// Parts of a real board, each a little aside where it has room.
#[test]
#[ignore = "requires KICAD_TEST_BOARD and the real Blood library; KICAD_TEST_OUT gets the board after"]
fn parts_on_a_real_board() {
    let board = PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap());
    let most: usize = std::env::var("KICAD_TEST_DRAGS").ok().and_then(|n| n.parse().ok()).unwrap_or(40);
    let mut doc = Document::open(&board).unwrap();
    let tree = sexpr::parse(&doc.text().unwrap()).unwrap();
    let mut parts: Vec<(usize, String, String)> = tree.all("footprint").filter_map(|n| {
        let name = n.items().iter().find(|p| p.key() == "property" && p.arg(0) == "Reference").map(|p| p.arg(1)).unwrap_or_default();
        Some((n.all("pad").count(), n.get("uuid")?.arg(0), name))
    }).collect();
    parts.sort_by_key(|p| std::cmp::Reverse(p.0));
    // The largest ones, and some of all the others.
    let step = (parts.len() / most).max(1);
    let some: Vec<_> = parts.iter().enumerate().filter(|(i, _)| *i < 6 || i % step == 0).map(|p| p.1.clone()).collect();
    let lines = |doc: &mut Document| doc.unrouted().unwrap().iter().map(|u| u.lines.len()).sum::<usize>();
    let before = lines(&mut doc);
    let mut forced = vec![];
    let (mut torn, mut clear, mut blocked, mut holds, mut firsts, mut moves) = (0, 0, 0, vec![], vec![], vec![]);
    for (i, (pads, uuid, name)) in some.iter().enumerate() {
        let part = doc.find(uuid).unwrap();
        let clock = std::time::Instant::now();
        let held = doc.hold_block(&[part], [0.; 2]).unwrap().unwrap();
        let hold = clock.elapsed().as_secs_f64() * 1e3;
        let d = [[0.05, 0.05], [-0.1, 0.05], [0.05, -0.2], [-0.05, -0.05]][i % 4];
        let clock = std::time::Instant::now();
        let mut lead = doc.drag_lead(&held, d, Way::Walk).unwrap();
        let first = clock.elapsed().as_secs_f64() * 1e3;
        let clock = std::time::Instant::now();
        lead.clear &= doc.drag_lead(&held, [d[0] + 0.001, d[1]], Way::Walk).unwrap().clear;
        let each = clock.elapsed().as_secs_f64() * 1e3;
        if *pads > 60 {
            println!("{name}: {pads} pads, {} runs, {} along, hold {hold:.0} ms, first {first:.0}, each {each:.1}, clear {}", held.runs.len(), held.block().unwrap().len() - 1, lead.clear);
        }
        holds.push(hold);
        firsts.push(first);
        moves.push(each);
        let edit = Edit::Drag { ids: vec![part], delta: d };
        if i % 8 == 0 || !lead.clear {
            // Also where it has no room, all stays joined.
            doc.apply(&edit).unwrap();
            let now = lines(&mut doc);
            if now > before {
                let after = doc.unrouted().unwrap();
                doc.undo().unwrap();
                let was = doc.unrouted().unwrap();
                for a in &after {
                    let old = was.iter().find(|w| w.net == a.net).map_or(0, |w| w.lines.len());
                    if a.lines.len() > old {
                        println!("{name} {d:?} {}: {old} then {}: {:?}", a.net, a.lines.len(), a.lines.iter().filter(|l| !was.iter().any(|w| w.lines.contains(l))).take(3).collect::<Vec<_>>());
                    }
                }
                torn += now - before;
                doc.apply(&edit).unwrap();
            }
            doc.undo().unwrap();
        }
        if lead.clear {
            clear += 1;
            doc.apply(&edit).unwrap();
        } else {
            blocked += 1;
            forced.push((name.clone(), edit));
        }
        if each > 40. {
            println!("slow: {name} {pads} pads, {} runs, {each:.0} ms", held.runs.len());
        }
    }
    for v in [&mut holds, &mut firsts, &mut moves] { v.sort_by(f64::total_cmp) }
    let of = |v: &[f64]| (v[v.len() / 2], v[v.len() - 1]);
    println!("note: {clear} with room, {blocked} without; open lines {before} then {}; ms middle and most: hold {:.1?}, first {:.1?}, each {:.1?}", lines(&mut doc), of(&holds), of(&firsts), of(&moves));
    println!("note: torn {torn}");
    if let Some(out) = std::env::var_os("KICAD_TEST_OUT") {
        std::fs::write(PathBuf::from(out).join("parts.kicad_pcb"), doc.text().unwrap()).unwrap();
        for (_, edit) in &forced {
            doc.apply(edit).unwrap();
        }
        println!("forced: {:?}", forced.iter().map(|f| &f.0).collect::<Vec<_>>());
        std::fs::write(PathBuf::from(std::env::var_os("KICAD_TEST_OUT").unwrap()).join("forced.kicad_pcb"), doc.text().unwrap()).unwrap();
    }
}
