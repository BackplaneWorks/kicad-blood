//! Microvia stacks on a small board of six copper layers, which KiCad then reads.
use super::*;
use crate::editors::tools::{Edit, Leg};
use crate::engine::Document;

const BOARD: &str = r#"(kicad_pcb (version 20260206) (generator "pcbnew") (generator_version "10.0")
	(general (thickness 1.6)) (paper "A4")
	(layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (8 "In3.Cu" signal) (10 "In4.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
	(setup (pad_to_mask_clearance 0))
	(gr_rect (start 0 0) (end 60 40) (stroke (width 0.1) (type default)) (fill no) (layer "Edge.Cuts") (uuid "30000000-0000-4000-8000-000000000001"))
	(segment (start 5 10) (end 10 10) (width 0.2) (layer "F.Cu") (net "A") (uuid "30000000-0000-4000-8000-000000000002"))
	(segment (start 20 2) (end 20 38) (width 0.2) (layer "In2.Cu") (net "B") (uuid "30000000-0000-4000-8000-000000000003"))
	(via micro (at 30 10) (size 0.3) (drill 0.1) (layers "F.Cu" "In1.Cu") (capping yes) (filling yes) (net "C") (uuid "30000000-0000-4000-8000-000000000004"))
	(via micro (at 30.6 10) (size 0.3) (drill 0.1) (layers "In1.Cu" "In2.Cu") (net "C") (uuid "30000000-0000-4000-8000-000000000005"))
	(segment (start 30 10) (end 30.6 10) (width 0.2) (layer "In1.Cu") (net "C") (uuid "30000000-0000-4000-8000-000000000006"))
	(segment (start 30 10) (end 26 10) (width 0.2) (layer "F.Cu") (net "C") (uuid "30000000-0000-4000-8000-000000000007"))
	(zone (net "GND") (layer "In3.Cu") (uuid "30000000-0000-4000-8000-000000000008") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2) (filled_areas_thickness no) (fill yes (thermal_gap 0.3) (thermal_bridge_width 0.3))
		(polygon (pts (xy 40 5) (xy 55 5) (xy 55 35) (xy 40 35))) (filled_polygon (layer "In3.Cu") (pts (xy 40.1 5.1) (xy 54.9 5.1) (xy 54.9 34.9) (xy 40.1 34.9))))
)"#;

fn id(doc: &mut Document, last: u32) -> u64 {
    doc.find(&format!("30000000-0000-4000-8000-{last:012}")).unwrap()
}
fn generated(doc: &mut Document) -> Vec<Sexpr> {
    sexpr::parse(&doc.text().unwrap()).unwrap().all("generated").cloned().collect()
}
fn close(a: XY, b: XY) -> bool {
    (a[0] - b[0]).abs() < 2e-6 && (a[1] - b[1]).abs() < 2e-6
}

#[test]
#[ignore = "requires the real Blood library; KICAD_TEST_OUT is a folder for the boards"]
fn stacks_are_made_moved_changed_and_deleted() {
    let folder = PathBuf::from(std::env::var_os("KICAD_TEST_OUT").unwrap());
    let path = folder.join("stacks.kicad_pcb");
    std::fs::write(&path, BOARD).unwrap();
    let mut doc = Document::open(&path).unwrap();
    let blank = doc.text().unwrap();
    let upright = Stack { ends: ["F.Cu".into(), "In3.Cu".into()], size: 0.3, drill: 0.1, capped: true, preset: "Three".into(), ..Stack::default() };

    // It starts where the track ends, on its net.
    let start = doc.stack_footing(&upright, [10.02, 10.03], [10., 10.], 0.1).unwrap();
    assert_eq!((start.net.as_str(), start.at, start.steps), ("A", [10., 10.], 3));
    let first = Stack { hops: vec![start.at], ..upright.clone() };
    assert!(doc.stack_fits("A", &first, 3).unwrap());
    let made = doc.apply(&Edit::Stack { stack: first.clone(), net: "A".into(), was: None, ids: vec![] }).unwrap();
    assert_eq!(made.len(), 3);
    let text = sexpr::parse(&doc.text().unwrap()).unwrap();
    let own: Vec<_> = text.all("via").filter(|v| v.get("net").unwrap().arg(0) == "A").map(|v| ["capping", "filling"].map(|k| v.get(k).unwrap().arg(0))).collect();
    assert_eq!(own.iter().filter(|v| v[0] == "yes").count(), 1, "only the via at the front has a cap");
    assert!(own.iter().all(|v| v[1] == "yes"));
    assert_eq!(doc.whole_stacks(&made[..1]).unwrap().len(), 3);
    let placed = doc.stack_at(&made[1..2]).unwrap().unwrap();
    assert_eq!((&placed.stack, placed.net.as_str()), (&first, "A"));

    // Not over a track of another net on a layer that it reaches, though it passes on others.
    let over = Stack { hops: vec![[20., 20.]], ..upright.clone() };
    assert!(!doc.stack_fits("A", &over, 3).unwrap());
    let before = doc.text().unwrap();
    assert!(doc.apply(&Edit::Stack { stack: over.clone(), net: "A".into(), was: None, ids: vec![] }).is_err());
    assert!(doc.text().unwrap() == before);
    assert!(doc.stack_fits("A", &Stack { ends: ["In3.Cu".into(), "B.Cu".into()], ..over }, 9).unwrap());

    // Moved, turned and turned over, its item goes along.
    doc.apply(&Edit::Move { ids: made.clone(), delta: [1., 2.] }).unwrap();
    assert_eq!(doc.stack_at(&made).unwrap().unwrap().stack.hops, [[11., 12.]]);
    doc.apply(&Edit::Rotate { ids: made.clone(), center: [10., 12.], degrees: 90. }).unwrap();
    assert!(close(doc.stack_at(&made).unwrap().unwrap().stack.hops[0], [10., 11.]));
    doc.apply(&Edit::Flip { ids: made.clone(), center: [15., 11.], mirror: Default::default() }).unwrap();
    let over = doc.stack_at(&made).unwrap().unwrap().stack;
    assert!(close(over.hops[0], [20., 11.]));
    assert_eq!(over.ends, ["B.Cu", "In2.Cu"]);
    for _ in 0..4 {
        doc.undo().unwrap();
    }
    assert!(doc.text().unwrap() == blank);
    assert!(doc.stack_at(&made).is_err() || doc.stack_at(&made).unwrap().is_none());
    doc.redo().unwrap();
    assert!(doc.text().unwrap() == before);

    // On a fill it takes that net. A staggered one has a track on each layer between.
    let aside = Stack { ends: ["F.Cu".into(), "In4.Cu".into()], staggered: true, filled: false, capped: false, pitch: 0.5, preset: "Aside".into(), ..upright.clone() };
    let start = doc.stack_footing(&aside, [45., 20.], [45., 20.], 0.1).unwrap();
    assert_eq!((start.net.as_str(), start.at, start.steps), ("GND", [45., 20.], 4));
    let aside = Stack { hops: vec![[45., 20.], [45.5, 20.], [45.5, 20.5]], ..aside };
    let steps = doc.apply(&Edit::Stack { stack: aside.clone(), net: "GND".into(), was: None, ids: vec![] }).unwrap();
    assert_eq!(steps.len(), 7);
    let placed = doc.stack_at(&steps[..1]).unwrap().unwrap();
    assert_eq!(placed.stack.hops, [[45., 20.], [45.5, 20.], [45.5, 20.5], [45.5, 21.]]);
    assert_eq!(doc.whole_stacks(&steps[5..6]).unwrap().len(), 7);
    // A copy is a stack of its own.
    let copies = doc.apply(&Edit::Duplicate { ids: steps.clone(), delta: [0., 5.], numbers: None }).unwrap();
    let copy = doc.stack_at(&copies).unwrap().unwrap();
    assert_eq!((copies.len(), copy.stack.hops[0]), (7, [45., 25.]));
    assert_ne!(copy.uuid, placed.uuid);
    // Changed, the vias that stay keep their UUIDs.
    let names = |ids: &[u64]| -> BTreeSet<String> { ids.iter().map(|i| doc.uuid(*i).unwrap()).collect() };
    let was = names(&copies);
    let less = Stack { ends: ["F.Cu".into(), "In3.Cu".into()], hops: copy.stack.hops[..3].to_vec(), filled: true, ..copy.stack.clone() };
    let after = doc.apply(&Edit::Stack { stack: less, net: "GND".into(), was: Some(copy.uuid.clone()), ids: copies.clone() }).unwrap();
    let names = |ids: &[u64]| -> BTreeSet<String> { ids.iter().map(|i| doc.uuid(*i).unwrap()).collect() };
    let now = names(&after);
    assert!(now.len() == 5 && now.is_subset(&was));
    assert_eq!(generated(&mut doc).len(), 3);
    std::fs::write(folder.join("made.kicad_pcb"), doc.text().unwrap()).unwrap();
    // Deleting one via dissolves the stack.
    let left = doc.text().unwrap();
    doc.apply(&Edit::Delete { ids: after[..1].to_vec() }).unwrap();
    assert_eq!(generated(&mut doc).len(), 2);
    assert!(doc.stack_at(&after[1..]).unwrap().is_none());
    doc.undo().unwrap();
    // The engine puts what comes back behind the rest.
    let sorted = |text: &str| -> Vec<String> { let mut all: Vec<_> = text.lines().filter(|l| !l.trim().is_empty()).map(str::to_owned).collect(); all.sort(); all };
    assert_eq!(sorted(&doc.text().unwrap()), sorted(&left));
    assert!(doc.stack_at(&after).unwrap().is_some());

    // Read again from the file.
    let again = folder.join("made.kicad_pcb");
    let mut doc = Document::open(&again).unwrap();
    let all: Vec<_> = generated(&mut doc).iter().map(|n| doc.find(&n.get("members").unwrap().arg(0)).unwrap()).collect();
    assert_eq!(all.iter().map(|i| doc.whole_stacks(&[*i]).unwrap().len()).sum::<usize>(), 15);
}

#[test]
#[ignore = "requires the real Blood library; KICAD_TEST_OUT is a folder for the boards"]
fn a_stack_out_of_micro_vias_and_one_in_a_route() {
    let folder = PathBuf::from(std::env::var_os("KICAD_TEST_OUT").unwrap());
    let path = folder.join("from.kicad_pcb");
    std::fs::write(&path, BOARD).unwrap();
    let mut doc = Document::open(&path).unwrap();
    let ids = [4, 5, 6, 7].map(|i| id(&mut doc, i));
    assert!(doc.apply(&Edit::StackFrom { ids: ids[..1].to_vec() }).is_err());
    doc.apply(&Edit::StackFrom { ids: ids.to_vec() }).unwrap();
    // The track that leads there is not part of it.
    assert_eq!(doc.whole_stacks(&ids[..1]).unwrap().len(), 3);
    let made = doc.stack_at(&ids[..1]).unwrap().unwrap().stack;
    assert_eq!((made.staggered, made.capped, made.filled, made.pitch), (true, true, true, 0.6));
    assert_eq!((made.ends, made.hops), (["F.Cu".into(), "In2.Cu".into()], vec![[30., 10.], [30.6, 10.]]));
    assert!(doc.apply(&Edit::StackFrom { ids: ids.to_vec() }).is_err(), "it is one already");

    let before = doc.text().unwrap();
    let span = Stack { ends: ["F.Cu".into(), "In3.Cu".into()], size: 0.3, drill: 0.1, ..Stack::default() }.span();
    let leg = |layer: &str, points: &[XY]| Leg { layer: layer.into(), points: points.to_vec() };
    let legs = vec![leg("F.Cu", &[[10., 10.], [14., 10.]]), leg("In3.Cu", &[[14., 10.], [18., 10.]])];
    doc.apply(&Edit::Route { legs, vias: vec![[14., 10.]], spans: vec![Some(span)], width: 0.2, via_size: 0.6, via_drill: 0.3, keep_loops: false, shove: false }).unwrap();
    let n = generated(&mut doc);
    assert_eq!((n.len(), Stack::read(&n[1]).unwrap().hops), (2, vec![[14., 10.]]));
    std::fs::write(folder.join("routed.kicad_pcb"), doc.text().unwrap()).unwrap();
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == before);
}

/// A tuning pattern of a pair, in a group with a plain track.
const TUNED: &str = r#"
	(segment (start 5 5) (end 8 5) (width 0.2) (layer "F.Cu") (net "P") (uuid "30000000-0000-4000-8000-000000000021"))
	(segment (start 8 5) (end 9 6) (width 0.2) (layer "F.Cu") (net "P") (uuid "30000000-0000-4000-8000-000000000022"))
	(segment (start 5 5.5) (end 9 6.5) (width 0.2) (layer "F.Cu") (net "N") (uuid "30000000-0000-4000-8000-000000000023"))
	(segment (start 12 5) (end 14 5) (width 0.2) (layer "F.Cu") (net "Q") (uuid "30000000-0000-4000-8000-000000000024"))
	(generated (uuid "30000000-0000-4000-8000-000000000025") (type tuning_pattern) (name "Tuning Pattern") (layer "F.Cu")
		(base_line (pts (xy 5 5) (xy 8 5) (xy 9 6))) (base_line_coupled (pts (xy 5 5.5) (xy 9 6.5))) (corner_radius_percent 80)
		(end (xy 9 6)) (initial_side "left") (last_netname "P") (last_status "tuned") (max_amplitude 1) (min_amplitude 0.2) (min_spacing 0.6)
		(origin (xy 5 5)) (rounded yes) (single_sided no) (target_length 1000000) (tuning_mode "diff_pair")
		(members "30000000-0000-4000-8000-000000000021" "30000000-0000-4000-8000-000000000022" "30000000-0000-4000-8000-000000000023"))
	(group "Both" (uuid "30000000-0000-4000-8000-000000000026") (members "30000000-0000-4000-8000-000000000021" "30000000-0000-4000-8000-000000000024" "30000000-0000-4000-8000-000000000025"))
)"#;

#[test]
#[ignore = "requires the real Blood library; KICAD_TEST_OUT is a folder for the boards"]
fn tuning_patterns_go_with_their_tracks() {
    let path = PathBuf::from(std::env::var_os("KICAD_TEST_OUT").unwrap()).join("tuned.kicad_pcb");
    std::fs::write(&path, format!("{}{TUNED}", BOARD.strip_suffix(")").unwrap())).unwrap();
    let mut doc = Document::open(&path).unwrap();
    let blank = doc.text().unwrap();
    let tracks: Vec<u64> = (21..24).map(|n| id(&mut doc, n)).collect();
    let near = |a: &[XY], b: &[XY]| assert!(a.len() == b.len() && a.iter().zip(b).all(|(a, b)| close(*a, *b)), "{a:?} is not {b:?}");
    let line = |n: &Sexpr, key: &str| -> Vec<XY> { n.get(key).unwrap().get("pts").unwrap().all("xy").map(|p| [p.num(0).unwrap(), p.num(1).unwrap()]).collect() };
    // Its lines and ends say where its tracks are, and its layer theirs.
    let checked = |doc: &mut Document, how: &dyn Fn(XY) -> XY, layer: &str, side: &str| {
        let made = generated(doc);
        let n = made.iter().find(|n| n.get("uuid").unwrap().arg(0).ends_with("25")).unwrap().clone();
        near(&line(&n, "base_line"), &[[5., 5.], [8., 5.], [9., 6.]].map(how));
        near(&line(&n, "base_line_coupled"), &[[5., 5.5], [9., 6.5]].map(how));
        near(&["origin", "end"].map(|k| n.get(k).unwrap().xy("xy").unwrap()), &[[5., 5.], [9., 6.]].map(how));
        assert_eq!((n.get("layer").unwrap().arg(0), n.get("initial_side").unwrap().arg(0)), (layer.into(), side.into()));
        let whole = sexpr::parse(&doc.text().unwrap()).unwrap();
        let first = whole.all("segment").find(|s| s.get("uuid").unwrap().arg(0).ends_with("21")).unwrap();
        near(&["start", "end"].map(|k| first.xy(k).unwrap()), &[[5., 5.], [8., 5.]].map(how));
        assert_eq!(first.get("layer").unwrap().arg(0), layer);
    };
    checked(&mut doc, &|p| p, "F.Cu", "left");
    let ids = tracks.clone();
    let steps: [(Edit, &dyn Fn(XY) -> XY, &str, &str); 4] = [
        (Edit::Move { ids: ids.clone(), delta: [1., 20.] }, &|p| [p[0] + 1., p[1] + 20.], "F.Cu", "left"),
        (Edit::Rotate { ids: ids.clone(), center: [5., 5.], degrees: 90. }, &|p| [5. + p[1] - 5., 5. - (p[0] - 5.)], "F.Cu", "left"),
        (Edit::Flip { ids: ids.clone(), center: [10., 10.], mirror: Default::default() }, &|p| [20. - p[0], p[1]], "B.Cu", "right"),
        (Edit::Flip { ids, center: [10., 10.], mirror: crate::editors::tools::Mirror::Vertical }, &|p| [p[0], 20. - p[1]], "B.Cu", "right"),
    ];
    for (edit, how, layer, side) in steps {
        doc.apply(&edit).unwrap();
        checked(&mut doc, how, layer, side);
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == blank);
    }
    // Its ends come from its line when it is turned over, also when the file has them elsewhere.
    let stale = path.with_file_name("stale.kicad_pcb");
    std::fs::write(&stale, blank.replace("(origin\n\t\t\t(xy 5 5)", "(origin\n\t\t\t(xy 4 5)").replace("(origin (xy 5 5))", "(origin (xy 4 5))")).unwrap();
    let mut other = Document::open(&stale).unwrap();
    assert_eq!(generated(&mut other)[0].get("origin").unwrap().xy("xy"), Some([4., 5.]));
    let ids: Vec<u64> = (21..24).map(|n| id(&mut other, n)).collect();
    other.apply(&Edit::Flip { ids, center: [10., 10.], mirror: Default::default() }).unwrap();
    checked(&mut other, &|p| [20. - p[0], p[1]], "B.Cu", "right");

    // Also where the line starts or ends with a curve, or is one.
    let arc = "(arc (start 5 5) (mid 6 4) (end 7 5))";
    let back = "(arc (start 8 5) (mid 9 5) (end 9 6))";
    for (points, last) in [(format!("{arc} (xy 8 5) (xy 9 6)"), [9., 6.]), (format!("(xy 5 5) {back}"), [9., 6.]), (arc.to_owned(), [7., 5.])] {
        let mut n = sexpr::parse(&format!(r#"(generated (type tuning_pattern) (layer "F.Cu") (base_line (pts {points})) (origin (xy 1 1)) (end (xy 2 2)))"#)).unwrap();
        board_edits::move_to(&mut n, &|p| [20. - p[0], p[1]]);
        turn_over(&mut n, 6);
        near(&["origin", "end"].map(|k| n.get(k).unwrap().xy("xy").unwrap()), &[[15., 5.], [20. - last[0], last[1]]]);
    }

    // One of its tracks stands for all when it is clicked, and they are not pulled apart.
    let mut all = doc.whole_stacks(&tracks[1..2]).unwrap();
    all.sort();
    let mut own = tracks.clone();
    own.sort();
    assert_eq!(all, own);
    let plain = id(&mut doc, 24);
    assert_eq!(doc.whole_stacks(&[plain]).unwrap(), [plain]);
    assert!(doc.hold_track(&all, [8., 5.], false, false).unwrap().is_none());
    assert!(doc.hold_track(&[plain], [13., 5.], false, false).unwrap().is_some());
    doc.apply(&Edit::Drag { ids: all, delta: [1., 20.] }).unwrap();
    checked(&mut doc, &|p| [p[0] + 1., p[1] + 20.], "F.Cu", "left");
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == blank);

    // Dragged, it keeps its shape, also with a via on its end, and the track that leads to it follows.
    let joined = path.with_file_name("joined.kicad_pcb");
    let more = r#"(segment (start 2 5) (end 5 5) (width 0.2) (layer "F.Cu") (net "P") (uuid "30000000-0000-4000-8000-000000000027"))
	(via (at 9 6) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net "P") (uuid "30000000-0000-4000-8000-000000000028")))"#;
    std::fs::write(&joined, format!("{}{}\n{more}", BOARD.strip_suffix(")").unwrap(), TUNED.trim_end().strip_suffix(")").unwrap())).unwrap();
    let mut other = Document::open(&joined).unwrap();
    let ids: Vec<u64> = (21..24).map(|n| id(&mut other, n)).collect();
    other.apply(&Edit::Drag { ids, delta: [1., 2.] }).unwrap();
    checked(&mut other, &|p| [p[0] + 1., p[1] + 2.], "F.Cu", "left");
    let after = sexpr::parse(&other.text().unwrap()).unwrap();
    let ends: Vec<XY> = after.all("segment").filter(|s| s.get("net").unwrap().arg(0) == "P").flat_map(|s| ["start", "end"].map(|k| s.xy(k).unwrap())).collect();
    assert_eq!(ends.iter().filter(|p| close(**p, [6., 7.])).count(), 2, "it is still joined: {ends:?}");
    assert!(ends.iter().any(|p| close(*p, [2., 5.])));

    // One of its tracks alone does not take it along.
    doc.apply(&Edit::Move { ids: tracks[..1].to_vec(), delta: [0., 1.] }).unwrap();
    near(&line(&generated(&mut doc)[0], "base_line"), &[[5., 5.], [8., 5.], [9., 6.]]);
    doc.undo().unwrap();

    // A group given by its own id, with the pattern in it.
    let group = id(&mut doc, 26);
    doc.apply(&Edit::Flip { ids: vec![group], center: [10., 10.], mirror: Default::default() }).unwrap();
    checked(&mut doc, &|p| [20. - p[0], p[1]], "B.Cu", "right");
    let whole = sexpr::parse(&doc.text().unwrap()).unwrap();
    assert_eq!(whole.all("segment").find(|s| s.get("uuid").unwrap().arg(0).ends_with("24")).unwrap().get("layer").unwrap().arg(0), "B.Cu");
    assert_eq!(whole.get("group").unwrap().get("members").unwrap().items().len(), 4);
    doc.save().unwrap();
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == blank);

    // The pattern by its own id, and all of the group from one of its tracks.
    let own = id(&mut doc, 25);
    doc.apply(&Edit::Flip { ids: vec![own], center: [10., 10.], mirror: Default::default() }).unwrap();
    checked(&mut doc, &|p| [20. - p[0], p[1]], "B.Cu", "right");
    doc.undo().unwrap();
    let (_, mut within) = doc.parent_group(&tracks[..1], false).unwrap().unwrap();
    within.sort();
    let mut everything: Vec<u64> = (21..25).map(|n| id(&mut doc, n)).collect();
    everything.sort();
    assert_eq!(within, everything);

    // A copy is a pattern of its own.
    let made = doc.apply(&Edit::Duplicate { ids: tracks.clone(), delta: [0., 10.], numbers: None }).unwrap();
    let all = generated(&mut doc);
    let copy = all.iter().find(|n| !n.get("uuid").unwrap().arg(0).ends_with("25")).unwrap();
    near(&line(copy, "base_line"), &[[5., 15.], [8., 15.], [9., 16.]]);
    let own: Vec<String> = made.iter().map(|m| doc.uuid(*m).unwrap()).collect();
    assert_eq!((members(copy).len(), all.len()), (3, 2));
    assert!(members(copy).iter().all(|m| own.iter().any(|u| uuid_words(u) == Some(*m))));
    doc.undo().unwrap();

    // What is left of one is plain copper.
    doc.apply(&Edit::Delete { ids: tracks[..1].to_vec() }).unwrap();
    assert!(generated(&mut doc).is_empty());
    let left = sexpr::parse(&doc.text().unwrap()).unwrap();
    assert_eq!(left.get("group").unwrap().get("members").unwrap().items().len(), 2, "its group no longer names it");
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == blank);
    doc.apply(&Edit::Delete { ids: everything }).unwrap();
    let left = sexpr::parse(&doc.text().unwrap()).unwrap();
    assert!(left.get("group").is_none() && left.get("generated").is_none());
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == blank);
}

/// The group with the pattern lies in another one: cut, both go as one step, and the outer one keeps the rest.
#[test]
#[ignore = "requires the real Blood library; KICAD_TEST_OUT is a folder for the boards"]
fn a_group_with_a_tuning_pattern_is_cut_out_of_another() {
    let path = PathBuf::from(std::env::var_os("KICAD_TEST_OUT").unwrap()).join("inner.kicad_pcb");
    let more = r#"(segment (start 40 2) (end 44 2) (width 0.2) (layer "F.Cu") (net "Q") (uuid "30000000-0000-4000-8000-000000000031"))
	(group "Outer" (uuid "30000000-0000-4000-8000-000000000030") (members "30000000-0000-4000-8000-000000000026" "30000000-0000-4000-8000-000000000031")))"#;
    std::fs::write(&path, format!("{}{}\n{more}", BOARD.strip_suffix(")").unwrap(), TUNED.trim_end().strip_suffix(")").unwrap())).unwrap();
    let mut doc = Document::open(&path).unwrap();
    let blank = doc.text().unwrap();
    let groups = |doc: &mut Document| -> Vec<(String, usize)> {
        let all = sexpr::parse(&doc.text().unwrap()).unwrap();
        all.all("group").map(|g| (g.arg(0), g.get("members").unwrap().items().len() - 1)).collect()
    };
    let inner: Vec<u64> = (21..25).map(|n| id(&mut doc, n)).collect();
    // All of the inner group, then only its pattern.
    for (ids, whole) in [(inner.clone(), true), (inner[..3].to_vec(), false)] {
        let text = doc.copy_out(&ids, [0.; 2]).unwrap();
        let mut gone = doc.cut_ids(&text, &ids).unwrap();
        let many = gone.len();
        gone.sort();
        gone.dedup();
        assert_eq!((many, gone.len()), if whole { (6, 6) } else { (4, 4) });
        doc.apply(&Edit::Delete { ids: gone }).unwrap();
        assert!(generated(&mut doc).is_empty());
        assert_eq!(groups(&mut doc), if whole { vec![("Outer".to_owned(), 1)] } else { vec![("Both".to_owned(), 1), ("Outer".to_owned(), 2)] });
        let made = doc.apply(&Edit::Paste { text, from: [0.; 2], to: [0., 20.], numbers: None }).unwrap();
        let now = generated(&mut doc);
        assert_eq!((now.len(), members(&now[0]).len()), (1, 3));
        let own: BTreeSet<Key> = made.iter().map(|m| uuid_words(&doc.uuid(*m).unwrap()).unwrap()).collect();
        assert!(members(&now[0]).iter().all(|m| own.contains(m)));
        assert_eq!(groups(&mut doc).len(), 2);
        // The pattern that was pasted is known as one.
        let first = doc.whole_stacks(&made[..1]).unwrap().len();
        assert!(first == 3 || first == 1 && whole, "{first}");
        doc.undo().unwrap();
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == blank);
    }
}
