//! Micro vias on top of each other and beside each other, dragged as one, on a small board that
//! KiCad then checks.
use super::*;
use crate::editors::sexpr::{self, Sexpr};
use crate::editors::tools::Way;
use crate::engine::Document;

/// A loose column at 10, 10; a staggered stack that KiCad made at 10, 20; a track of another net at 14.
const BOARD: &str = r#"(kicad_pcb (version 20260206) (generator "pcbnew") (generator_version "10.0")
	(general (thickness 1.6)) (paper "A4")
	(layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
	(setup (pad_to_mask_clearance 0))
	(gr_rect (start 0 0) (end 30 30) (stroke (width 0.1) (type default)) (fill no) (layer "Edge.Cuts") (uuid "20000000-0000-4000-8000-000000000001"))
	(via micro (at 10 10) (size 0.5) (drill 0.2) (layers "F.Cu" "In1.Cu") (net "A") (uuid "20000000-0000-4000-8000-000000000002"))
	(via micro (at 10 10) (size 0.5) (drill 0.2) (layers "In1.Cu" "In2.Cu") (net "A") (uuid "20000000-0000-4000-8000-000000000003"))
	(segment (start 10 10) (end 5 10) (width 0.2) (layer "F.Cu") (net "A") (uuid "20000000-0000-4000-8000-000000000004"))
	(segment (start 10 10) (end 10 14) (width 0.2) (layer "In2.Cu") (net "A") (uuid "20000000-0000-4000-8000-000000000005"))
	(via micro (at 10 20) (size 0.5) (drill 0.2) (layers "F.Cu" "In1.Cu") (net "C") (uuid "20000000-0000-4000-8000-000000000012"))
	(segment (start 10 20) (end 10.75 20) (width 0.2) (layer "In1.Cu") (net "C") (uuid "20000000-0000-4000-8000-000000000014"))
	(via micro (at 10.75 20) (size 0.5) (drill 0.2) (layers "In1.Cu" "In2.Cu") (net "C") (uuid "20000000-0000-4000-8000-000000000013"))
	(segment (start 10 20) (end 5 20) (width 0.2) (layer "F.Cu") (net "C") (uuid "20000000-0000-4000-8000-000000000015"))
	(segment (start 10.75 20) (end 10.75 25) (width 0.2) (layer "In2.Cu") (net "C") (uuid "20000000-0000-4000-8000-000000000016"))
	(segment (start 14 2) (end 14 28) (width 0.2) (layer "In1.Cu") (net "B") (uuid "20000000-0000-4000-8000-000000000007"))
	(generated (uuid "20000000-0000-4000-8000-000000000020") (type via_stack) (name "Microvia Stack") (layer "F.Cu") (capped no) (end_layer "In2.Cu") (filled no)
		(hops (pts (xy 10 20) (xy 10.75 20))) (origin (xy 10 20)) (pitch 0.75) (preset "Staggered 0.75") (start_layer "F.Cu") (style "staggered") (use_netclass no) (via_drill 0.2) (via_size 0.5)
		(members "20000000-0000-4000-8000-000000000012" "20000000-0000-4000-8000-000000000014" "20000000-0000-4000-8000-000000000013"))
)"#;

#[test]
fn members_of_generated_stacks() {
    let id = |last: u64| uuid_words(&format!("20000000-0000-4000-8000-{last:012}")).unwrap();
    assert_eq!(stack_members(BOARD), HashSet::from([12, 14, 13].map(id)));
    // Another pattern has members of its own; a text only looks like one.
    assert!(stack_members(&BOARD.replace("(type via_stack)", "(type tuning_pattern)")).is_empty());
    let odd = BOARD.replace("(gr_rect", r#"(gr_text "a \" (generated (type via_stack) (" (at 1 1)) (gr_rect"#);
    assert_eq!(stack_members(&odd), stack_members(BOARD));
}

#[test]
#[ignore = "requires the real Blood library; KICAD_TEST_OUT is a folder for the boards"]
fn a_stack_of_vias_moves_as_one() {
    let folder = PathBuf::from(std::env::var_os("KICAD_TEST_OUT").unwrap());
    std::fs::write(folder.join("before.kicad_pcb"), BOARD).unwrap();
    for (name, way, d, clear) in [("walk", Way::Walk, [1.5, -1.], true), ("blocked", Way::Walk, [4., 0.], false), ("shove", Way::Shove, [4., 0.], true)] {
        let path = folder.join(format!("{name}.kicad_pcb"));
        std::fs::write(&path, BOARD).unwrap();
        let mut doc = Document::open(&path).unwrap();
        for (net, vias, far) in [("A", [(2, [10., 10.]), (3, [10., 10.])], [[5., 10.], [10., 14.]]), ("C", [(12, [10., 20.]), (13, [10.75, 20.])], [[5., 20.], [10.75, 25.]])] {
            for (last, from) in [vias[1], vias[0]] {
                let id = doc.find(&format!("20000000-0000-4000-8000-{last:012}")).unwrap();
                let held = doc.hold_track(&[id], from, false, false).unwrap().unwrap();
                assert!(held.stack);
                let to = [from[0] + d[0], from[1] + d[1]];
                let lead = doc.drag_lead(&held, to, way).unwrap();
                assert_eq!(lead.clear, clear, "{name} {net} by {last}: {lead:?}");
                let (edit, was) = (Edit::DragTrack { ids: vec![id], from, to, way, free: false, alone: false }, doc.text().unwrap());
                if !clear {
                    assert!(doc.apply(&edit).is_err() && doc.text().unwrap() == was);
                    continue;
                }
                assert_eq!(lead.vias.len(), 2, "{name} {net}: {lead:?}");
                assert_eq!(doc.apply(&edit).unwrap(), [id]);
                let now = sexpr::parse(&doc.text().unwrap()).unwrap();
                let own = |n: &&Sexpr| n.get("net").unwrap().arg(0) == net;
                let ends: Vec<XY> = now.all("segment").filter(own).flat_map(|s| [s.xy("start").unwrap(), s.xy("end").unwrap()]).collect();
                for (k, (_, at)) in vias.iter().enumerate() {
                    let new = [at[0] + d[0], at[1] + d[1]];
                    assert!(now.all("via").filter(own).any(|v| v.xy("at") == Some(new)), "{name} {net}: a via at {new:?}");
                    // The tracks still reach from where they ended to the vias.
                    assert!(ends.contains(&far[k]) && ends.contains(&new), "{name} {net}: {ends:?}");
                }
                // The last one stays, for KiCad.
                if (last, from) != vias[0] {
                    doc.undo().unwrap();
                    // Tracks made earlier in this session may come back in another order.
                    let sorted = |t: &str| { let mut l: Vec<String> = t.lines().filter(|l| !l.trim().is_empty()).map(str::to_owned).collect(); l.sort(); l };
                    assert_eq!(sorted(&doc.text().unwrap()), sorted(&was), "{name}: undo");
                }
            }
        }
        // The generated stack still owns its parts.
        let stacked = doc.text().map(|t| stack_members(&t)).unwrap();
        assert_eq!(stacked.len(), 3);
        std::fs::write(&path, doc.text().unwrap()).unwrap();
    }
}
