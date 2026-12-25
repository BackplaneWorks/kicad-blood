use super::{COPPER, COVERS, CUT, DRILLED, Document, END, END_ANGLE, END_DEPTH, FOLLOWS, FROM, KEPT, MODES, Machining, PathBuf, STACK, TYPE, WIDE, choices, fs, properties, set, sexpr};
use crate::editors::tools::Edit;
use crate::engine::blood::board_edits::{flip_layers, flip_pad};

fn copper(n: usize) -> Vec<String> {
    (0..n).map(|i| if i == 0 { "F.Cu".into() } else if i + 1 == n { "B.Cu".into() } else { format!("In{i}.Cu") }).collect()
}
const PLAIN: &str = r#"(via (at 1 2) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net "A") (uuid "u"))"#;
/// The via after these changes, on a board of four layers.
fn after(text: &str, to: &[(&str, &str)]) -> Result<String, String> {
    let mut n = sexpr::parse(text).unwrap();
    for (key, value) in to {
        assert!(set(&mut n, key, value, &copper(4), true)?, "{key}");
        let shown = properties(&n).into_iter().find(|p| p.0 == *key);
        if let Some((_, now)) = shown {
            assert_eq!(now, *value, "{key}");
        }
    }
    Ok(n.compact())
}

#[test]
fn a_via_says_what_it_is() {
    let own = |t: &str| properties(&sexpr::parse(t).unwrap());
    let all = own(PLAIN);
    assert_eq!(all[0], (TYPE.into(), "through".into()));
    assert!(all.iter().all(|p| !FROM.contains(&p.0.as_str()) && !p.0.starts_with("Size, ")));
    let blind = own(r#"(via blind (at 0 0) (size 0.6) (drill 0.3) (layers "F.Cu" "In1.Cu") (tenting front) (padstack (mode custom) (layer "In1.Cu" (size 0.5)) (layer "In2.Cu" (size 0.4)) (layer "B.Cu" (size 0.4))) (free yes))"#);
    let of = |k: &str| blind.iter().find(|p| p.0 == k).map(|p| p.1.as_str());
    assert_eq!((of(TYPE), of(FROM[1]), of("Size, In1.Cu"), of("Size, In2.Cu")), (Some("blind"), Some("In1.Cu"), Some("0.5"), None));
    assert_eq!((of("Front tented"), of("Back tented"), of(FOLLOWS), of(DRILLED[0])), (Some("yes"), Some("no"), Some("no"), None));
    for (key, value) in blind.iter().chain(&all) {
        let list = choices(key, &copper(4));
        assert!(list.is_empty() || list.contains(value), "{key} {value}");
    }
}

#[test]
fn what_a_via_gets_is_written_where_kicad_writes_it() {
    let at = |s: &str| PLAIN.replace(r#"(net "A")"#, &format!(r#"{s} (net "A")"#));
    assert_eq!(after(PLAIN, &[(TYPE, "blind"), (FROM[1], "In1.Cu")]).unwrap(), PLAIN.replace("(via (", "(via blind (").replace("B.Cu", "In1.Cu"));
    assert_eq!(after(PLAIN, &[(TYPE, "micro"), (FROM[0], "In2.Cu"), (TYPE, "through")]).unwrap(), PLAIN);
    assert_eq!(after(PLAIN, &[(COPPER, KEPT[1])]).unwrap(), at("(remove_unused_layers yes) (keep_end_layers yes) (zone_layer_connections)"));
    assert_eq!(after(PLAIN, &[(COPPER, KEPT[2]), (COPPER, KEPT[3])]).unwrap(), at("(start_end_only yes) (zone_layer_connections)"));
    assert_eq!(after(PLAIN, &[(COPPER, KEPT[2]), (COPPER, KEPT[0])]).unwrap(), PLAIN);
    let covers = after(PLAIN, &[("Filled", "yes"), ("Back plugged", "no"), ("Front tented", "yes"), ("Capped", "no")]).unwrap();
    assert_eq!(covers, at("(tenting (front yes) (back none)) (capping no) (plugging (front none) (back no)) (filling yes)"));
    let stack = after(PLAIN, &[(STACK, MODES[1]), ("Size, inner layers", "0.5"), ("Filled", "yes")]).unwrap();
    assert_eq!(stack, at(r#"(filling yes) (padstack (mode front_inner_back) (layer "Inner" (size 0.5)) (layer "B.Cu" (size 0.6)))"#));
    let all = after(&stack, &[(STACK, MODES[2])]).unwrap();
    assert!(all.contains(r#"(mode custom) (layer "In1.Cu" (size 0.5)) (layer "In2.Cu" (size 0.5)) (layer "B.Cu" (size 0.6))"#), "{all}");
    assert_eq!(after(&all, &[(STACK, MODES[0]), ("Filled", "as the board has it")]).unwrap(), PLAIN);
    assert!(after(PLAIN, &[(FROM[1], "In1.Cu")]).is_err() && after(PLAIN, &[(TYPE, "blind"), (FROM[0], "B.Cu")]).is_err());
    assert!(after(&stack, &[("Size, inner layers", "0.3")]).is_err());
}

#[test]
fn a_backdrill_is_known_by_the_side_it_starts_from() {
    let holes = |s: &str| PLAIN.replace("(layers \"F.Cu\" \"B.Cu\")", &format!("{s} (layers \"F.Cu\" \"B.Cu\")"));
    let back = after(PLAIN, &[(DRILLED[1], "yes")]).unwrap();
    assert_eq!(back, holes(r#"(tertiary_drill (size 0.33) (layers "B.Cu" "B.Cu"))"#));
    let both = after(&back, &[(DRILLED[0], "yes"), (CUT[0], "In1.Cu"), (WIDE[1], "0.4")]).unwrap();
    assert_eq!(both, holes(r#"(backdrill (size 0.33) (layers "F.Cu" "In1.Cu")) (tertiary_drill (size 0.4) (layers "B.Cu" "B.Cu"))"#));
    // In the other place, as older boards have it.
    let odd = holes(r#"(backdrill (size 0.4) (layers "B.Cu" "In2.Cu"))"#);
    assert_eq!(after(&odd, &[(WIDE[1], "0.5")]).unwrap(), odd.replace("0.4", "0.5"));
    assert!(after(&odd, &[(DRILLED[0], "yes")]).unwrap().contains(r#"(tertiary_drill (size 0.33) (layers "F.Cu" "F.Cu"))"#));
    assert_eq!(after(&odd, &[(DRILLED[1], "no")]).unwrap(), PLAIN);
    assert!(after(&odd, &[(WIDE[1], "0.2")]).is_err() && after(&odd, &[(CUT[1], "In9.Cu")]).is_err() && after(PLAIN, &[(WIDE[0], "0.5")]).is_err());
    let ends = after(PLAIN, &[(END[1], "counterbore"), (END_DEPTH[1], "0.3"), (END[0], "countersink"), (END_ANGLE[0], "90°")]).unwrap();
    assert_eq!(ends, holes("(front_post_machining countersink (size 0.6) (angle 90)) (back_post_machining counterbore (size 0.6) (depth 0.3))"));
}

#[test]
fn turned_over_all_of_it_changes_sides() {
    let mut via = sexpr::parse(r#"(via (at 0 0) (size 0.6) (drill 0.3) (backdrill (size 0.4) (layers "F.Cu" "In1.Cu")) (front_post_machining countersink (size 1)) (back_post_machining counterbore (size 2)) (layers "F.Cu" "B.Cu") (padstack (mode custom) (layer "In1.Cu" (size 0.5)) (layer "In2.Cu" (size 0.4)) (layer "B.Cu" (size 0.7))))"#).unwrap();
    let first = via.clone();
    flip_layers(&mut via, 4);
    assert_eq!(via.compact(), r#"(via (at 0 0) (size 0.7) (drill 0.3) (backdrill (size 0.4) (layers "B.Cu" "In2.Cu")) (front_post_machining counterbore (size 2)) (back_post_machining countersink (size 1)) (layers "F.Cu" "B.Cu") (padstack (mode custom) (layer "In1.Cu" (size 0.4)) (layer "In2.Cu" (size 0.5)) (layer "B.Cu" (size 0.6))))"#);
    assert_eq!(Machining::read(&via).drills, [None, Some((0.4, "In2.Cu".into()))]);
    flip_layers(&mut via, 4);
    assert_eq!(via, first);
    let mut pad = sexpr::parse(r#"(pad "1" thru_hole rect (at 0 0) (size 2 3) (drill 1 (offset 0.1 0.2)) (layers "*.Cu") (thermal_gap 0.3) (uuid "a") (padstack (mode front_inner_back) (layer "Inner" (shape oval) (size 1 2)) (layer "B.Cu" (shape roundrect) (size 2 2) (roundrect_rratio 0.2) (clearance 0.4))))"#).unwrap();
    let first = pad.clone();
    flip_layers(&mut pad, 2);
    flip_pad(&mut pad);
    assert_eq!(pad.compact(), r#"(pad "1" thru_hole roundrect (at 0 0) (size 2 2) (drill 1) (layers "*.Cu") (roundrect_rratio 0.2) (clearance 0.4) (uuid "a") (padstack (mode front_inner_back) (layer "Inner" (shape oval) (size 1 2)) (layer "B.Cu" (shape rect) (size 2 3) (offset 0.1 -0.2) (thermal_gap 0.3))))"#);
    flip_layers(&mut pad, 2);
    flip_pad(&mut pad);
    assert_eq!(pad, first);
}

#[test]
fn flipping_an_inherited_back_keeps_inner_and_moves_front_to_back() {
    let mut pad = sexpr::parse(r#"(pad "1" thru_hole rect (at 0 0) (size 2 3) (drill 1) (layers "*.Cu") (padstack (mode front_inner_back) (layer "Inner" (shape oval) (size 1 2))))"#).unwrap();
    flip_layers(&mut pad, 4);
    assert_eq!(pad.arg(2), "oval");
    assert_eq!(pad.get("size").unwrap().compact(), "(size 1 2)");
    assert_eq!(pad.get("padstack").unwrap().compact(), r#"(padstack (mode front_inner_back) (layer "Inner" (shape oval) (size 1 2)) (layer "B.Cu" (shape rect) (size 2 3)))"#);
    flip_layers(&mut pad, 4);
    assert_eq!(pad.arg(2), "rect");
    assert_eq!(pad.get("size").unwrap().compact(), "(size 2 3)");

    for back in ["", r#"(layer "B.Cu")"#] {
        let mut via = sexpr::parse(&format!(r#"(via (at 0 0) (size 0.8) (drill 0.3) (layers "F.Cu" "B.Cu") (padstack (mode front_inner_back) (layer "Inner" (size 0.5)) {back}))"#)).unwrap();
        flip_layers(&mut via, 4);
        assert_eq!(via.get("size").unwrap().arg(0), "0.5");
        assert_eq!(via.get("padstack").unwrap().compact(), r#"(padstack (mode front_inner_back) (layer "Inner" (size 0.5)) (layer "B.Cu" (size 0.8)))"#);
        flip_layers(&mut via, 4);
        assert_eq!(via.get("size").unwrap().arg(0), "0.8");
    }
}

/// `KICAD_TEST_BOARDS`, `:` between them: each kind of change on vias all over the board, saved into
/// `KICAD_TEST_OUT` for `KiCad` to write again, and undone to the byte.
#[test]
#[ignore = "the Blood engine, KICAD_TEST_BOARDS and KICAD_TEST_OUT"]
fn vias_of_boards() {
    let out = PathBuf::from(std::env::var_os("KICAD_TEST_OUT").unwrap());
    for path in std::env::var("KICAD_TEST_BOARDS").unwrap().split(':').map(PathBuf::from) {
        let mut doc = Document::open(&path).unwrap();
        let before = doc.text().unwrap();
        let mut copper: Vec<String> = doc.layers().unwrap().into_iter().filter(|l| l.copper).map(|l| l.name).collect();
        copper.sort_by_key(|l| super::depth(l));
        let inner = copper[copper.len() / 2].as_str();
        let vias: Vec<u64> = doc.drop_sites().unwrap().into_iter().filter(|s| s.pad.is_none()).map(|s| s.id).collect();
        let on_inner = format!("Size, {}", if copper.len() > 2 { "inner layers" } else { "B.Cu" });
        let on_last = format!("Size, {}", copper[copper.len() - 1]);
        let changes: Vec<Vec<(&str, &str)>> = vec![
            vec![(STACK, MODES[1]), (&on_inner, "2.5"), (&on_last, "2.6")],
            vec![(STACK, MODES[2]), (&on_last, "2.7")],
            vec![(DRILLED[0], "yes"), (WIDE[0], "2.2"), (CUT[0], inner)],
            vec![(DRILLED[1], "yes"), (DRILLED[0], "yes"), (CUT[1], inner)],
            vec![(END[0], "countersink"), (END_ANGLE[0], "100.5"), (END[1], "counterbore"), (END_DEPTH[1], "0.25")],
            vec![(TYPE, "micro"), (FROM[1], inner)],
            vec![(TYPE, "blind"), (FROM[1], inner), ("Teardrops", "yes"), ("Teardrop best length", "40 %")],
            vec![(COPPER, KEPT[1]), ("Front tented", "yes"), ("Back covered", "no")],
            vec![(COPPER, KEPT[2]), ("Capped", "yes"), ("Filled", "no")],
            vec![(COPPER, KEPT[3]), ("Front plugged", "yes"), ("Back plugged", "yes"), ("Locked", "yes")],
            vec![(TYPE, "through"), (FOLLOWS, "no"), (COVERS[1].0, "no")],
            vec![(COPPER, KEPT[0]), (STACK, MODES[0]), (FOLLOWS, "yes"), (DRILLED[0], "no"), (DRILLED[1], "no"), (END[0], "none")],
        ];
        let (mut done, mut steps, mut refused) = (0, 0, vec![]);
        for (i, id) in vias.iter().step_by((vias.len() / 120).max(1)).enumerate() {
            let mut any = false;
            for (key, value) in &changes[i % changes.len()] {
                // Some are off where the via or the board has no such thing.
                let was = doc.text().unwrap();
                match doc.apply(&Edit::SetProperty { id: *id, key: key.to_string(), value: value.to_string() }) {
                    Ok(_) => {
                        let same = doc.text().unwrap() == was;
                        steps += usize::from(!same);
                        any |= !same;
                        let now = doc.properties(*id).unwrap().into_iter().find(|p| p.0 == *key).map(|p| p.1);
                        // An older format calls a buried one blind.
                        assert!(now.as_deref().is_none_or(|n| n.trim_end_matches('°') == *value), "{} {key}: {now:?}, not {value}", path.display());
                    }
                    Err(e) => refused.push(format!("{key}: {e}")),
                }
            }
            done += usize::from(any);
        }
        fs::write(out.join(path.file_name().unwrap()), doc.text().unwrap()).unwrap();
        for _ in 0..steps {
            doc.undo().unwrap();
        }
        assert!(doc.text().unwrap() == before, "{}: undoing does not bring the file back", path.display());
        refused.sort();
        refused.dedup();
        eprintln!("{}: {done} changed, refused {refused:?}", path.file_name().unwrap().to_string_lossy());
    }
}

/// `KICAD_TEST_BOARDS`: every footprint with pads and every via turned over about x = 100, into
/// `KICAD_TEST_OUT`, to compare what `KiCad` plots of both. Turned over again it is the same board.
#[test]
#[ignore = "the Blood engine, KICAD_TEST_BOARDS and KICAD_TEST_OUT"]
fn flipped_boards() {
    let out = PathBuf::from(std::env::var_os("KICAD_TEST_OUT").unwrap());
    for path in std::env::var("KICAD_TEST_BOARDS").unwrap().split(':').map(PathBuf::from) {
        let mut doc = Document::open(&path).unwrap();
        let mut ids: Vec<u64> = doc.drop_sites().unwrap().into_iter().map(|s| s.id).collect();
        ids.sort_unstable();
        ids.dedup();
        let flip = |ids: &[u64]| Edit::Flip { ids: ids.to_vec(), center: [100., 100.], mirror: crate::editors::tools::Mirror::Horizontal };
        let before = doc.text().unwrap();
        ids.retain(|id| doc.apply(&flip(&[*id])).is_ok());
        let turned = doc.text().unwrap();
        fs::write(out.join(path.file_name().unwrap()), &turned).unwrap();
        for _ in &ids {
            doc.undo().unwrap();
        }
        assert!(doc.text().unwrap() == before, "{}: undoing does not bring the file back", path.display());
        eprintln!("{}: {} turned over", path.file_name().unwrap().to_string_lossy(), ids.len());
    }
}
