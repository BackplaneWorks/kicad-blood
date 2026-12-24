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
    // Not on its head at 330 degrees: upright, and aligned the other way. KiCad's file has the same.
    assert_eq!(field.get("at").unwrap().compact(), "(at 1 2 150)");
    assert_eq!(field.at(&["effects", "justify"]).unwrap().compact(), "(justify right mirror)");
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

/// The same joining without any index, looking at every edge for every hole.
fn plain_fracture(rings: Vec<Vec<[i64; 2]>>) -> Vec<Vec<[i64; 2]>> {
    let area = |r: &[[i64; 2]]| -> i128 {
        (0..r.len())
            .map(|i| {
                let (a, b) = (r[i], r[(i + 1) % r.len()]);
                a[0] as i128 * b[1] as i128 - b[0] as i128 * a[1] as i128
            })
            .sum()
    };
    let rings: Vec<_> = rings.into_iter().filter(|r| r.len() > 2).map(|r| (area(&r), r)).collect();
    // The biggest ring of all cannot be a hole.
    let Some(sign) = rings.iter().max_by_key(|r| r.0.abs()).map(|r| r.0.signum()) else { return vec![] };
    let (mut outer, holes): (Vec<_>, Vec<_>) = rings.into_iter().partition(|r| r.0.signum() == sign);
    // Smallest first, so that a hole goes to the innermost outline around it.
    outer.sort_by_key(|r| r.0.abs());
    let mut out: Vec<Vec<[i64; 2]>> = outer.into_iter().map(|r| r.1).collect();
    let shells = out.clone();
    let mut grouped: BTreeMap<usize, Vec<Vec<[i64; 2]>>> = BTreeMap::new();
    for (_, hole) in holes {
        if let Some(i) = shells.iter().position(|s| holds(s, &hole)) {
            grouped.entry(i).or_default().push(hole);
        }
    }
    for (i, mut holes) in grouped {
        for h in &mut holes {
            let left = (0..h.len()).min_by_key(|&k| (h[k][0], h[k][1])).unwrap_or(0);
            h.rotate_left(left);
        }
        // Left to right: whatever lies left of a hole is then already part of the contour.
        holes.sort_by_key(|h| h[0]);
        let ring = &mut out[i];
        for h in holes {
            let [x, y] = h[0];
            let mut best: Option<(f64, usize)> = None;
            for k in 0..ring.len() {
                let (a, b) = (ring[k], ring[(k + 1) % ring.len()]);
                if (a[1] > y) == (b[1] > y) && a[1] != y {
                    continue;
                }
                let at = if a[1] == b[1] {
                    a[0].max(b[0]) as f64
                } else if (a[1] - y).signum() * (b[1] - y).signum() > 0 {
                    continue;
                } else {
                    a[0] as f64 + (y - a[1]) as f64 * (b[0] - a[0]) as f64 / (b[1] - a[1]) as f64
                };
                if at <= x as f64 && best.is_none_or(|b| at > b.0) {
                    best = Some((at, k));
                }
            }
            let Some((at, k)) = best else { continue };
            let join = [at.round() as i64, y];
            let mut path = vec![join];
            path.extend(&h);
            path.extend([h[0], join]);
            ring.splice(k + 1..k + 1, path);
        }
        ring.dedup();
    }
    out
}
fn holds(shell: &[[i64; 2]], hole: &[[i64; 2]]) -> bool {
    // A hole may touch its outline, so let most of its corners decide.
    let inside = |p: [i64; 2]| {
        let mut odd = false;
        for i in 0..shell.len() {
            let (a, b) = (shell[i], shell[(i + 1) % shell.len()]);
            if (a[1] > p[1]) != (b[1] > p[1]) {
                let x = a[0] as f64 + (p[1] - a[1]) as f64 * (b[0] - a[0]) as f64 / (b[1] - a[1]) as f64;
                odd ^= (p[0] as f64) < x;
            }
        }
        odd
    };
    hole.iter().filter(|p| inside(**p)).count() * 2 > hole.len()
}

#[test]
fn an_indexed_contour_joins_holes_like_a_plain_one() {
    let mut seed = 7u64;
    let mut roll = |n: i64| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((seed >> 33) as i64) % n
    };
    for round in 0..60 {
        // Outlines beside and within each other, with holes on a coarse grid, so that many line up.
        let mut rings = vec![];
        for shell in 0..3 {
            let (x, size) = (shell * 5000, 4000);
            rings.push(vec![[x, 0], [x + size, 0], [x + size + 300, size / 2], [x + size, size], [x, size]]);
            for i in 0..12 {
                for j in 0..12 {
                    if roll(3) > 0 {
                        let (x, y) = (x + 100 + i * 320 + roll(4) * 10, 100 + j * 320 + roll(4) * 10);
                        let (w, h) = (40 + roll(8) * 20, 40 + roll(8) * 20);
                        rings.push(vec![[x, y], [x, y + h], [x + w / 2, y + h + 20], [x + w, y + h], [x + w, y]]);
                    }
                }
            }
            if round % 2 == 0 {
                rings.push(vec![[x + 105, 102], [x + 125, 102], [x + 125, 122], [x + 105, 122]]);
            }
        }
        assert_eq!(fracture(rings.clone()), plain_fracture(rings));
    }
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
            edits.push(Edit::Duplicate { ids: some, delta: [5., 5.], numbers: None });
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
        Graphic::Ellipse(crate::editors::corners::Oval { center: [5., 5.], long: 3., short: 1., turn: 30., part: None }),
        Graphic::Ellipse(crate::editors::corners::Oval { center: [5., 5.], long: 3., short: 1., turn: 0., part: Some([10., 200.]) }),
        Graphic::Curve([[0., 0.], [1., 1.], [2., -1.], [3., 0.]]),
        Graphic::Poly(vec![[0., 0.], [1., 0.], [1., 1.]]),
    ] {
        edits.push(Edit::Graphic { layer: "F.SilkS".into(), width: 0.1, shape });
    }
    edits.push(Edit::Text { layer: "B.SilkS".into(), at: [1., 1.], text: "±5 Ω".into(), height: 1., pen: None });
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

/// Every item is locked, for KiCad to read from KICAD_TEST_OUT: it refuses a lock in the wrong place.
#[test]
#[ignore = "requires KICAD_TEST_BOARD, KICAD_TEST_OUT and the real Blood library"]
fn locks_on_a_real_board() {
    let env = |k: &str| PathBuf::from(std::env::var_os(k).unwrap());
    let mut doc = Document::open(&env("KICAD_TEST_BOARD")).unwrap();
    let before = doc.text().unwrap();
    let free: Vec<u64> = doc.lines().unwrap().iter().filter(|l| !l.locked).map(|l| l.id).collect();
    let changes = |value: &str| free.iter().map(|id| (*id, "Locked".to_owned(), value.to_owned())).collect();
    doc.apply(&Edit::SetProperties { changes: changes("yes") }).unwrap();
    assert!(doc.lines().unwrap().iter().all(|l| l.locked));
    println!("result: {} items locked", free.len());
    std::fs::write(env("KICAD_TEST_OUT").join("locked.kicad_pcb"), doc.text().unwrap()).unwrap();
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == before);
}
