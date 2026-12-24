use super::*;

fn parse(s: &str) -> Sexpr {
    sexpr::parse(s).unwrap()
}

#[test]
fn layers_change_sides_and_inner_copper_mirrors_in_the_stack() {
    for (from, copper, to) in [
        ("F.Cu", 2, "B.Cu"),
        ("B.SilkS", 4, "F.SilkS"),
        ("In1.Cu", 4, "In2.Cu"),
        ("In1.Cu", 6, "In4.Cu"),
        ("Edge.Cuts", 4, "Edge.Cuts"),
        ("*.Cu", 4, "*.Cu"),
    ] {
        assert_eq!(other_side(from, copper), to);
    }
}

#[test]
fn flipping_a_footprint_twice_gives_it_back() {
    let fp = parse(
        r#"(footprint "L:P" (layer "F.Cu") (uuid "0") (transform (translate 10 5) (rotate 30) (scale 1 1))
        (property "Reference" "U1" (at 1 -2 30) (layer "F.SilkS") (uuid "1") (effects (font (size 1 1)) (justify left)))
        (fp_arc (start 0 1) (mid 1 0) (end 0 -1) (stroke (width 0.1) (type solid)) (layer "F.SilkS") (uuid "2"))
        (pad "1" smd custom (at 1 2 75) (size 1 1) (rect_delta 0.1 0.2) (drill (offset 0.1 0.3)) (chamfer_ratio 0.2)
          (chamfer top_left bottom_right) (layers "F.Cu" "F.Mask") (primitives (gr_poly (pts (xy 0 1) (xy 1 2)))) (uuid "3")))"#,
    );
    let mut once = fp.clone();
    flip_footprint(&mut once, 20., 2).unwrap();
    assert_eq!(once.at(&["transform", "translate"]).unwrap().compact(), "(translate 30 5)");
    assert_eq!(once.at(&["transform", "rotate"]).unwrap().compact(), "(rotate 150)");
    let pad = once.get("pad").unwrap();
    // Within the footprint the pad was at 45 degrees and is now at -45.
    assert_eq!(pad.get("at").unwrap().compact(), "(at 1 -2 105)");
    assert_eq!(pad.get("chamfer").unwrap().compact(), "(chamfer top_right bottom_left)");
    assert_eq!(pad.get("layers").unwrap().compact(), r#"(layers "B.Cu" "B.Mask")"#);
    let field = once.get("property").unwrap();
    assert_eq!(field.get("at").unwrap().compact(), "(at 1 2 330)");
    assert_eq!(field.at(&["effects", "justify"]).unwrap().compact(), "(justify left mirror)");
    flip_footprint(&mut once, 20., 2).unwrap();
    assert_eq!(once.compact(), fp.compact());
}

#[test]
fn a_symbol_mirrored_both_ways_is_turned_half_round() {
    let mut s = parse(r#"(symbol (lib_id "D:R") (at 10 10 90) (unit 1) (uuid "0") (property "Reference" "R1" (at 12 8 0)))"#);
    mirror_symbolic(&mut s, [10., 10.], Mirror::Horizontal).unwrap();
    assert_eq!(s.get("mirror").unwrap().arg(0), "y");
    mirror_symbolic(&mut s, [10., 10.], Mirror::Vertical).unwrap();
    assert!(s.get("mirror").is_none());
    assert_eq!(s.get("at").unwrap().compact(), "(at 10 10 270)");
}

#[test]
fn a_hole_is_joined_into_one_contour_of_the_same_area() {
    let outer = vec![[0, 0], [100, 0], [100, 100], [0, 100]];
    let holes = [vec![[20, 20], [20, 40], [40, 40], [40, 20]], vec![[60, 25], [60, 35], [80, 35], [80, 25]]];
    let whole = fracture([vec![outer], holes.to_vec()].concat());
    assert_eq!(whole.len(), 1);
    let r = &whole[0];
    let twice: i64 = (0..r.len()).map(|i| (r[i], r[(i + 1) % r.len()])).map(|(a, b)| a[0] * b[1] - b[0] * a[1]).sum();
    assert_eq!(twice / 2, 10_000 - 400 - 200);
}

#[test]
fn a_bend_keeps_the_way_the_track_left() {
    // A horizontal track whose right end moved down and right stays horizontal at its left end.
    let path = bend([0., 0.], [10., 0.], [12., 3.], true);
    assert_eq!(path, [[0., 0.], [9., 0.], [12., 3.]]);
    assert_eq!(bend([0., 0.], [10., 0.], [15., 0.], true).len(), 2);
}

/// `KICAD_TEST_BOARD` flipped, dragged, copied, drawn on and poured, then undone to the byte.
#[test]
#[ignore = "requires KICAD_TEST_BOARD and the real Blood library"]
fn every_board_edit_on_a_real_board_undoes_to_the_byte() {
    let path = PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap());
    let mut doc = Document::open(&path).unwrap();
    let before = doc.text().unwrap();
    let scene = doc.scene().unwrap();
    let mut ids: Vec<u64> = scene.items().iter().map(|i| i.id).collect();
    ids.sort_unstable();
    ids.dedup();
    let mut kinds: BTreeMap<String, Vec<u64>> = BTreeMap::new();
    for id in ids {
        if doc.uuid(id).is_ok() {
            kinds.entry(doc.kind(id).unwrap().0).or_default().push(id);
        }
    }
    let first = |k: &str, n: usize| kinds.get(k).map(|v| v[..v.len().min(n)].to_vec()).unwrap_or_default();
    let nets = doc.nets().unwrap();
    let net = nets.iter().max_by_key(|n| n.1).unwrap().0.clone();
    let mut edits = vec![];
    for kind in ["footprint", "track", "via", "zone", "text", "graphic"] {
        let some = first(kind, 40);
        if !some.is_empty() {
            edits.push(Edit::Flip { ids: some.clone(), center: [100., 100.], mirror: Mirror::Horizontal });
            edits.push(Edit::Duplicate { ids: some, delta: [5., 5.] });
        }
    }
    for id in first("footprint", 60) {
        edits.push(Edit::Drag { ids: vec![id], delta: [0.7, 0.3] });
    }
    edits.push(Edit::Zone {
        layer: "F.Cu".into(),
        points: vec![[0., 0.], [5., 0.], [5., 5.]],
        spec: ZoneSpec { net, ..Default::default() },
    });
    edits.push(Edit::Zone {
        layer: "F.Cu".into(),
        points: vec![[0., 0.], [5., 0.], [5., 5.]],
        spec: ZoneSpec { keepout: Some(Default::default()), layers: vec!["B.Cu".into()], ..Default::default() },
    });
    for shape in [
        Graphic::Line([0., 0.], [1., 1.]),
        Graphic::Rect([0., 0.], [1., 1.]),
        Graphic::Circle([0., 0.], 1.),
        Graphic::Arc([1., 0.], [0., 1.], [-1., 0.]),
        Graphic::Poly(vec![[0., 0.], [1., 0.], [1., 1.]]),
    ] {
        edits.push(Edit::Graphic { layer: "F.SilkS".into(), width: 0.1, shape });
    }
    edits.push(Edit::Text { layer: "B.SilkS".into(), at: [1., 1.], text: "±5 Ω".into(), height: 1. });
    let mut done = 0;
    for edit in &edits {
        match doc.apply(edit) {
            Ok(_) => done += 1,
            Err(e) => {
                let name = format!("{edit:?}");
                println!("refused: {} {e}", &name[..name.len().min(60)]);
            }
        }
        // Something KiCad can read back, unsaved boards included.
        if let Some(out) = std::env::var_os("KICAD_TEST_OUT") {
            let name = format!("{edit:?}").split_whitespace().next().unwrap().to_string();
            std::fs::write(PathBuf::from(out).join(format!("{done:03}-{name}.kicad_pcb")), doc.text().unwrap()).unwrap();
        }
        if std::env::var_os("KICAD_TEST_ALONE").is_some() {
            doc.undo().unwrap();
            done -= 1;
        }
    }
    println!("{done} of {} edits", edits.len());
    for _ in 0..done {
        doc.undo().unwrap();
    }
    assert!(doc.text().unwrap() == before);
}

/// Pouring a real board, timed, written for KiCad to compare, then undone.
#[test]
#[ignore = "requires KICAD_TEST_BOARD and the real Blood library"]
fn a_real_board_is_poured_in_one_step() {
    let mut doc = Document::open(&PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap())).unwrap();
    let before = doc.text().unwrap();
    let began = std::time::Instant::now();
    let filled = doc.start_fill().unwrap().run().unwrap();
    let ran = began.elapsed();
    let zones = doc.finish_fill(None, filled).unwrap().len();
    println!("fill: {zones} zones, {ran:?} apart and {:?} here", began.elapsed() - ran);
    if let Some(out) = std::env::var_os("KICAD_TEST_OUT") {
        std::fs::write(PathBuf::from(out).join("filled.kicad_pcb"), doc.text().unwrap()).unwrap();
    }
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == before);
}

/// The whole board turned over, for KiCad's plots of one side to be compared with the other.
#[test]
#[ignore = "requires KICAD_TEST_BOARD, KICAD_TEST_OUT and the real Blood library"]
fn a_whole_board_is_turned_over() {
    let mut doc = Document::open(&PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap())).unwrap();
    let before = doc.text().unwrap();
    let mut ids: Vec<u64> = doc.scene().unwrap().items().iter().map(|i| i.id).collect();
    ids.sort_unstable();
    ids.dedup();
    ids.retain(|&id| doc.uuid(id).is_ok());
    doc.apply(&Edit::Flip { ids, center: [100., 100.], mirror: Mirror::Horizontal }).unwrap();
    std::fs::write(PathBuf::from(std::env::var_os("KICAD_TEST_OUT").unwrap()).join("over.kicad_pcb"), doc.text().unwrap()).unwrap();
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == before);
}
