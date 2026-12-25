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

/// Points, height, and where the text is, how it is turned and whether it is mirrored.
fn dimension(n: &Sexpr) -> (Vec<f64>, Option<f64>, Option<(f64, f64, f64)>, bool, String) {
    let pts = n.get("pts").unwrap().all("xy").flat_map(|p| [p.num(0).unwrap(), p.num(1).unwrap()]).collect();
    let text = n.get("gr_text");
    let at = text.and_then(|t| t.get("at")).map(|a| (a.num(0).unwrap(), a.num(1).unwrap(), a.num(2).unwrap_or(0.)));
    let mirrored = text.and_then(|t| t.at(&["effects", "justify"])).is_some_and(|j| j.items().iter().any(|w| w.text() == "mirror"));
    (pts, n.get("height").and_then(|h| h.num(0)), at, mirrored, n.get("layer").unwrap().arg(0))
}
fn a_dimension(kind: &str, more: &str, pts: [f64; 4], text: &str) -> String {
    let [a, b, c, d] = pts;
    let text = if text.is_empty() { String::new() } else { format!(r#"(gr_text "7" (at {text}) (layer "F.Fab") (uuid "9") (effects (font (size 1 1) (thickness 0.15))))"#) };
    // The text of one with a height of -2 was put there by hand.
    let (place, turns) = if more == "(height -2)" { (2, "no") } else { (0, "yes") };
    let style = if kind == "leader" || kind == "center" { String::new() } else { format!("(style (thickness 0.1) (arrow_length 0.5) (text_position_mode {place}) (extension_offset 0.2) (keep_text_aligned {turns}))") };
    format!(r#"(dimension (type {kind}) (layer "F.Fab") (uuid "9") (pts (xy {a} {b}) (xy {c} {d})) {more} {style} {text})"#)
}

/// What KiCad 17.4's own FlipItems, left to right, wrote for these. Text it places itself it works out again.
#[test]
fn free_dimensions_flip_as_in_kicad() {
    for (kind, more, from, text, to, height, there) in [
        ("aligned", "(height -2)", [10., 30., 17., 32.], "11 25 20", [10., 30., 3., 32.], Some(2.), Some((9., 25., 340.))),
        ("orthogonal", "(height 3) (orientation 0)", [10., 51., 17., 52.], "13.5 52.85 0", [10., 51., 3., 52.], Some(3.), Some((6.5, 52.85, 0.))),
        ("orthogonal", "(height 3) (orientation 1)", [10., 71., 17., 72.], "11.85 71.5 90", [10., 71., 3., 72.], Some(-3.), Some((5.85, 71.5, 90.))),
        ("leader", "", [10., 91., 17., 92.], "19 92 30", [10., 91., 3., 92.], None, Some((1., 92., 330.))),
        ("center", "", [10., 100., 11., 101.], "", [10., 100., 9., 101.], None, None),
        ("radial", "(leader_length 2)", [10., 110., 12., 111.], "16 112 357", [10., 110., 8., 111.], None, Some((4., 112., 3.))),
    ] {
        let first = parse(&a_dimension(kind, more, from, text));
        let mut n = first.clone();
        flip_item(&mut n, 10., 2).unwrap();
        let (pts, h, at, mirrored, layer) = dimension(&n);
        assert_eq!((pts, h, mirrored, layer.as_str()), (to.to_vec(), height, !text.is_empty(), "B.Fab"), "{kind} {more}");
        assert!(there.is_none() || at == there, "{kind}: {at:?}");
        flip_item(&mut n, 10., 2).unwrap();
        assert_eq!(dimension(&n), dimension(&first), "{kind} {more}");
    }
}

/// As above for footprints. A dimension in one is in board coordinates and goes along when the footprint moves.
#[test]
fn dimensions_in_a_footprint_go_along_and_flip() {
    for (kind, more, from, text, to, height, there) in [
        ("aligned", "(height -2)", [-3., 0., 4., 2.], "88.366025 45.169873 50", [183., 0., 176., 2.], Some(2.), Some((91.633975, 45.169873, 130.))),
        ("leader", "", [-3., 1., 4., 2.], "96.196152 48.732051 30", [183., 1., 176., 2.], None, Some((83.803848, 48.732051, 150.))),
        ("center", "", [0., 0., 1., 1.], "", [180., 0., 179., 1.], None, None),
        // Its line stays above what it measures, unlike KiCad's.
        ("orthogonal", "(height 3) (orientation 0)", [-3., 1., 4., 2.], "0.5 2.85 0", [183., 1., 176., 2.], Some(3.), None),
        ("orthogonal", "(height 3) (orientation 1)", [-3., 1., 4., 2.], "-1.15 1.5 90", [183., 1., 176., 2.], Some(-3.), None),
    ] {
        let one = a_dimension(kind, more, from, text);
        let fp = parse(&format!(r#"(footprint "L:P" (layer "F.Cu") (uuid "0") (transform (translate 90 50) (rotate 30) (scale 1 1)) {one})"#));
        let mut over = fp.clone();
        flip_footprint(&mut over, 90., 2).unwrap();
        let (pts, h, at, mirrored, layer) = dimension(over.get("dimension").unwrap());
        assert_eq!((pts, h, mirrored, layer.as_str()), (to.to_vec(), height, !text.is_empty(), "B.Fab"), "{kind} {more}");
        let near = |a: (f64, f64, f64), b: (f64, f64, f64)| (a.0 - b.0).abs() < 2e-6 && (a.1 - b.1).abs() < 2e-6 && (a.2 - b.2).abs() < 1e-6;
        assert!(there.is_none_or(|t| near(at.unwrap(), t)), "{kind}: {at:?}");
        flip_footprint(&mut over, 90., 2).unwrap();
        assert_eq!(dimension(over.get("dimension").unwrap()), dimension(fp.get("dimension").unwrap()), "{kind} {more}");
        let mut moved = fp.clone();
        shift(&mut moved, [10., 5.]);
        let (pts, ..) = dimension(moved.get("dimension").unwrap());
        assert_eq!(pts, [from[0] + 10., from[1] + 5., from[2] + 10., from[3] + 5.]);
    }
}

/// What KiCad 17.4 wrote when the part at 150, 50 turned from 30 to 90 degrees.
#[test]
fn dimensions_in_a_footprint_turn_as_in_kicad() {
    for (kind, more, from, text, to, there) in [
        ("aligned", "(height -2)", [-3., 0., 4., 2.], "148.366025 45.169873 50", [30.19873, 157.501887, 35.430781, 152.439709], Some((145., 49., 110.))),
        ("aligned", "(height 3)", [-3., 0., 4., 2.], "-0.008234 2.778819 344.0546041", [30.19873, 157.501887, 35.430781, 152.439709], Some((34.101142, 156.300351, 44.05459855))),
        ("leader", "", [-3., 1., 4., 2.], "156.196152 48.732051 30", [31.064755, 158.001887, 35.430781, 152.439709], Some((152., 44., 90.))),
        ("center", "", [0., 0., 1., 1.], "", [31.69873, 154.903811, 33.064755, 154.537785], None),
        ("orthogonal", "(height 3) (orientation 1)", [-3., 1., 4., 2.], "-1.15 1.5 90", [31.064755, 158.001887, 35.430781, 152.439709], Some((32.914755, 155.220798, 90.))),
        ("orthogonal", "(height 3) (orientation 0)", [-3., 1., 4., 2.], "0.5 2.85 0", [31.064755, 158.001887, 35.430781, 152.439709], Some((33.247768, 159.851887, 0.))),
    ] {
        let fp = parse(&format!(r#"(footprint "L:P" (layer "F.Cu") (uuid "0") (transform (translate 150 50) (rotate 30) (scale 1 1)) {})"#, a_dimension(kind, more, from, text)));
        let mut over = fp.clone();
        set_footprint_angle(&mut over, 90.).unwrap();
        let (pts, h, at, ..) = dimension(over.get("dimension").unwrap());
        assert!(pts.iter().zip(to).all(|(a, b)| (a - b).abs() < 2.1e-6), "{kind} {more}: {pts:?}");
        assert_eq!(h, dimension(fp.get("dimension").unwrap()).1);
        let near = |a: (f64, f64, f64), b: (f64, f64, f64)| (a.0 - b.0).abs() < 2.1e-6 && (a.1 - b.1).abs() < 2.1e-6 && (a.2 - b.2).abs() < 2e-5;
        assert_eq!(at.is_some(), there.is_some());
        assert!(there.is_none_or(|t| near(at.unwrap(), t)), "{kind} {more}: {at:?}");
        if kind == "orthogonal" {
            // It measured 1 and 7 before.
            let says: f64 = over.at(&["dimension", "gr_text"]).unwrap().arg(0).trim_end_matches(|c: char| !c.is_ascii_digit()).parse().unwrap();
            let there = if more.ends_with("1)") { 5.5622 } else { 4.366 };
            assert!((says - there).abs() < 1e-4 || (says * 25.4 - there).abs() < 1e-2, "{says}");
        }
    }
}

/// A footprint file with dimensions is put in eight places, turned over in half of them, and saved. With
/// KICAD_TEST_BY_HAND it is placed elsewhere, then moved, dragged and turned there. KiCad reads the board afterwards.
#[test]
#[ignore = "requires KICAD_TEST_BOARD, KICAD_TEST_PART (a .kicad_mod with dimensions) and the real Blood library"]
fn a_part_with_dimensions_on_a_real_board() {
    let env = |k: &str| std::path::PathBuf::from(std::env::var_os(k).unwrap());
    let mut doc = Document::open(&env("KICAD_TEST_BOARD")).unwrap();
    let lib_id = env("KICAD_TEST_PART").to_str().unwrap().to_owned();
    let by_hand = std::env::var_os("KICAD_TEST_BY_HAND").is_some();
    for (i, angle) in [0., 30., 90., 200.].into_iter().enumerate() {
        for back in [false, true] {
            let at = [50. + 40. * i as f64, if back { 120. } else { 60. }];
            let ids = if by_hand {
                let pivot = [100., 90.];
                let ids = doc.apply(&Edit::PlaceFootprint { lib_id: lib_id.clone(), at: [20., 30.], angle: 0. }).unwrap();
                let from = rotate_ccw(pivot, -angle)(at);
                let before = doc.text().unwrap();
                doc.apply(&Edit::Move { ids: ids.clone(), delta: [from[0] - 21., from[1] - 32.] }).unwrap();
                doc.apply(&Edit::Drag { ids: ids.clone(), delta: [1., 2.] }).unwrap();
                let steps = if angle == 0. { 2 } else { 3 };
                if angle != 0. {
                    doc.apply(&Edit::Rotate { ids: ids.clone(), center: pivot, degrees: angle }).unwrap();
                }
                let after = doc.text().unwrap();
                (0..steps).for_each(|_| _ = doc.undo().unwrap());
                assert!(doc.text().unwrap() == before);
                (0..steps).for_each(|_| _ = doc.redo().unwrap());
                assert!(doc.text().unwrap() == after);
                ids
            } else {
                doc.apply(&Edit::PlaceFootprint { lib_id: lib_id.clone(), at, angle }).unwrap()
            };
            if back {
                doc.apply(&Edit::Flip { ids, center: at, mirror: Mirror::Horizontal }).unwrap();
            }
        }
    }
    doc.save().unwrap();
}

/// Everything on a board is turned about the points and by the angles of KICAD_TEST_TURNS, `x,y,degrees;...`, and
/// saved. With KICAD_TEST_EXACTLY that goes through Move exactly.
#[test]
#[ignore = "requires KICAD_TEST_BOARD, KICAD_TEST_TURNS and the real Blood library"]
fn all_items_of_a_real_board_turn() {
    let mut doc = Document::open(&std::path::PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap())).unwrap();
    for turn in std::env::var("KICAD_TEST_TURNS").unwrap().split(';') {
        let [x, y, degrees] = turn.split(',').map(|v| v.parse().unwrap()).collect::<Vec<f64>>()[..] else { panic!() };
        let mut ids: Vec<u64> = doc.scene().unwrap().items().iter().map(|i| i.id).collect();
        ids.sort_unstable();
        ids.dedup();
        ids.retain(|&id| doc.uuid(id).is_ok());
        let before = doc.text().unwrap();
        let edit = if std::env::var_os("KICAD_TEST_EXACTLY").is_some() {
            let place = crate::editors::tools::Place { about: Some([x, y]), degrees, ..Default::default() };
            let copies = ids.iter().map(|&id| (id, place)).collect();
            assert_eq!(doc.apply(&Edit::Arrange { moves: vec![], copies, renumber: false }).unwrap().len(), 2 * ids.len());
            doc.undo().unwrap();
            Edit::Arrange { moves: ids.iter().map(|&id| (id, place)).collect(), copies: vec![], renumber: false }
        } else {
            Edit::Rotate { ids, center: [x, y], degrees }
        };
        doc.apply(&edit).unwrap();
        let after = doc.text().unwrap();
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == before);
        doc.redo().unwrap();
        assert!(doc.text().unwrap() == after);
    }
    doc.save().unwrap();
}

/// Everything on KICAD_TEST_BOARD that has a place of its own is flipped from top to bottom about KICAD_TEST_TURNS, `x,y`, and
/// saved to compare with KiCad; with KICAD_TEST_ACROSS from left to right. Down is the same as across and half a turn, in one step.
#[test]
#[ignore = "requires KICAD_TEST_BOARD, KICAD_TEST_TURNS and the real Blood library"]
fn a_real_board_flips_from_top_to_bottom() {
    let mut doc = Document::open(&std::path::PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap())).unwrap();
    let [x, y] = std::env::var("KICAD_TEST_TURNS").unwrap().split(',').map(|v| v.parse().unwrap()).collect::<Vec<f64>>()[..] else { panic!() };
    let mut ids: Vec<u64> = doc.scene().unwrap().items().iter().map(|i| i.id).collect();
    ids.sort_unstable();
    ids.dedup();
    ids.retain(|&id| doc.uuid(id).is_ok());
    let before = doc.text().unwrap();
    let flip = |mirror| Edit::Flip { ids: ids.clone(), center: [x, y], mirror };
    doc.apply(&flip(Mirror::Horizontal)).unwrap();
    doc.apply(&Edit::Rotate { ids: ids.clone(), center: [x, y], degrees: 180. }).unwrap();
    // But for the text of dimensions, which KiCad does not put upside down.
    let plain = |doc: &mut Document| {
        let mut tree = crate::editors::sexpr::parse(&doc.text().unwrap()).unwrap();
        tree.items_mut().iter_mut().filter(|n| n.key() == "dimension").for_each(|n| n.items_mut().retain(|c| c.key() != "gr_text"));
        tree.compact()
    };
    let both = plain(&mut doc);
    doc.undo().unwrap();
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == before);
    doc.apply(&flip(Mirror::Vertical)).unwrap();
    assert!(plain(&mut doc) == both);
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == before);
    doc.redo().unwrap();
    if std::env::var_os("KICAD_TEST_ACROSS").is_some() {
        doc.undo().unwrap();
        doc.apply(&flip(Mirror::Horizontal)).unwrap();
    }
    doc.save().unwrap();
}

/// A name that no item has yet makes a net, on every kind of copper, and undo takes it away.
#[test]
#[ignore = "requires the real Blood library"]
fn a_new_net_comes_with_the_first_item_on_it() {
    let folder = std::env::temp_dir().join(format!("kb-newnet-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let file = folder.join("n.kicad_pcb");
    let id = |n: u8| format!(r#"(uuid "11111111-0000-4000-8000-00000000000{n}")"#);
    let board = |version: u32, net: &str, copper: bool| {
        let pad = format!(r#"(footprint "a:b" (layer "F.Cu") {} (at 40 50) (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net {}) {}))"#, id(1), if net == "1" { r#"1 "A""# } else { net }, id(2));
        let rest = format!(r#"(segment (start 10 10) (end 20 10) (width 0.2) (layer "F.Cu") (net {net}) {}) (via (at 30 10) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net {net}) {})
            (zone (net {net}) {} (layer "F.Cu") {} (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.25) (fill (thermal_gap 0.5) (thermal_bridge_width 0.5)) (polygon (pts (xy 50 10) (xy 60 10) (xy 60 20))))"#,
            id(3), id(4), if net == "1" { r#"(net_name "A")"# } else { "" }, id(5));
        let table = if net == "1" { r#"(net 0 "") (net 1 "A")"# } else { "" };
        format!(r#"(kicad_pcb (version {version}) (generator "pcbnew") (general (thickness 1.6)) (paper "A4") (layers (0 "F.Cu" signal) (2 "B.Cu" signal)) (setup (pad_to_mask_clearance 0)) {table} {pad} {})"#, if copper { &rest } else { "" })
    };
    let ids = |doc: &mut Document| {
        let scene = doc.scene().unwrap();
        let all: BTreeSet<u64> = scene.items().iter().map(|i| i.id).chain(scene.pieces.iter().map(|p| p.1)).collect();
        (2..=5u8).filter_map(|n| all.iter().copied().find(|i| doc.uuid(*i).is_ok_and(|u| u.ends_with(&format!("00000000000{n}"))))).collect::<Vec<u64>>()
    };
    let net = |doc: &mut Document, id: u64| doc.properties(id).unwrap().into_iter().find(|p| p.0 == "Net").unwrap().1;
    let set = |id: u64, key: &str, value: &str| Edit::SetProperty { id, key: key.into(), value: value.into() };

    fs::write(&file, board(20260206, r#""A""#, true)).unwrap();
    let mut doc = Document::open(&file).unwrap();
    let before = doc.text().unwrap();
    let all = ids(&mut doc);
    assert_eq!(all.len(), 4);
    for &id in &all {
        assert!(doc.apply(&set(id, "Net", "B/C")).unwrap_err().contains("no net B/C"));
        assert!(doc.apply(&set(id, NEW_NET, " ")).is_err());
        // The form that tries it first shows the new one, and leaves the board alone. Pads have their own.
        if !pieces::is_pad(id) {
            let tried = doc.tried(id, &[(NEW_NET.into(), "B/C".into())]).unwrap();
            assert!(doc.text().unwrap() == before && tried.iter().any(|p| p.0 == "Net" && p.1 == "B/C"), "{tried:?}");
        }
        doc.apply(&set(id, NEW_NET, " B/C ")).unwrap();
        assert_eq!(net(&mut doc, id), "B/C");
        assert!(doc.nets().unwrap().iter().any(|n| n.0 == "B/C"));
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == before && doc.nets().unwrap().iter().all(|n| n.0 != "B/C"));
    }
    // All at once is one step.
    doc.apply(&Edit::SetProperties { changes: all.iter().map(|id| (*id, NEW_NET.into(), "NEW".into())).collect() }).unwrap();
    assert!(all.iter().all(|id| net(&mut doc, *id) == "NEW") && doc.nets().unwrap().iter().all(|n| n.0 != "A"));
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == before);
    drop(doc);

    // Older boards number their nets, also one with nothing but pads. They are left as they are.
    for copper in [true, false] {
        fs::write(&file, board(20241229, "1", copper)).unwrap();
        let mut doc = Document::open(&file).unwrap();
        let before = doc.text().unwrap();
        for id in ids(&mut doc) {
            assert!(doc.apply(&set(id, NEW_NET, "NEW")).unwrap_err().contains("older format"));
        }
        assert!(doc.text().unwrap() == before);
    }
    fs::remove_dir_all(&folder).unwrap();
}
