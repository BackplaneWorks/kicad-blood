use super::*;

fn line(a: XY, b: XY) -> Vec<Side> {
    vec![Side { a, mid: None, b }]
}
fn parsed(s: &str) -> Sexpr {
    crate::editors::sexpr::parse(s).unwrap()
}
#[test]
fn lines_that_close_are_found_in_any_order_and_direction() {
    let mm = |x: f64, y: f64| [x * 1e6, y * 1e6];
    let (a, b, c, d) = (mm(0., 0.), mm(5., 0.), mm(5., 5.), mm(9., 9.));
    // A triangle whose ends miss each other by 90 nm, with a tail and a line apart.
    let lines = [line(c, d), line(a, b), line(c, [a[0] + 90., a[1]]), line(c, b), line(mm(20., 0.), mm(30., 0.))];
    let found = closed(&lines);
    assert_eq!(found.len(), 1);
    let (ring, mut used) = found[0].clone();
    used.sort();
    assert_eq!(used, [1, 2, 3]);
    assert_eq!(ring.len(), 3);
    assert!((0..3).all(|i| ring[i].b == ring[(i + 1) % 3].a));
    assert!(closed(&lines[..3]).is_empty());
}
#[test]
fn two_shapes_that_share_a_corner_both_close() {
    let v = [[0., 0.], [4e6, 0.], [4e6, 4e6], [8e6, 8e6], [8e6, 4e6]];
    let lines = [[0, 1], [1, 2], [2, 0], [2, 3], [3, 4], [4, 2]].map(|[i, j]| line(v[i], v[j]));
    let found = closed(&lines);
    assert_eq!(found.len(), 2);
    let mut all: Vec<usize> = found.into_iter().flat_map(|f| f.1).collect();
    all.sort();
    assert_eq!(all, [0, 1, 2, 3, 4, 5]);
}
#[test]
fn an_outline_keeps_its_arcs() {
    let n = parsed("(gr_poly (pts (xy 0 0) (arc (start 5 0) (mid 6 1) (end 5 2)) (xy 0 2)))");
    let r = ring(&n).unwrap();
    assert_eq!(r.len(), 4);
    assert_eq!(r[1].mid, Some([6e6, 1e6]));
    assert_eq!(ring(&list("gr_poly", [pts(&r)])).unwrap().len(), 4);
    assert_eq!(pts(&r), n.items()[1]);
    // A whole circle, as KiCad may write it, is two halves here.
    let round = ring(&parsed("(polygon (pts (arc (start 0 0) (mid 4 0) (end 0 0))))")).unwrap();
    assert_eq!(round, around([2e6, 0.], 2e6));
    assert_eq!(ring(&list("polygon", [pts(&round)])).unwrap(), round);
}
#[test]
fn a_rectangle_has_four_corners_or_round_ones() {
    let r = rectangle(&parsed("(gr_rect (start 10 0) (end 0 5))")).unwrap();
    assert_eq!(r.len(), 4);
    let r = rectangle(&parsed("(gr_rect (start 0 0) (end 10 5) (radius 1))")).unwrap();
    assert_eq!((r.len(), r.iter().filter(|s| s.mid.is_some()).count()), (8, 4));
    assert!((0..8).all(|i| r[i].b == r[(i + 1) % 8].a));
    // Not more than half of the shorter side.
    assert_eq!(rectangle(&parsed("(gr_rect (start 0 0) (end 10 4) (radius 9))")).unwrap().len(), 6);
}
/// KICAD_TEST_BOARD with everything on it converted as KICAD_TEST_HOW, for a comparison with KiCad.
#[test]
#[ignore = "requires KICAD_TEST_BOARD, KICAD_TEST_HOW, KICAD_TEST_OUT and the real Blood library"]
fn converted_like_kicad() {
    let env = |k: &str| std::env::var(k).unwrap();
    let mut doc = crate::engine::Document::open(std::path::Path::new(&env("KICAD_TEST_BOARD"))).unwrap();
    let before = doc.text().unwrap();
    let ids: Vec<u64> = doc.scene().unwrap().items().iter().map(|i| i.id).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
    let to = match env("KICAD_TEST_HOW").as_str() {
        "poly" => Form::Polygon { line: false },
        "outline" => Form::Polygon { line: true },
        "zone" => Form::Zone { spec: Default::default() },
        "rule" => Form::Zone { spec: crate::editors::tools::ZoneSpec { keepout: Some(Default::default()), ..Default::default() } },
        "lines" => Form::Lines,
        "tracks" => Form::Tracks,
        _ => Form::Arc,
    };
    // With `keep` all that was there still is, beside what was made.
    let made = doc.apply(&crate::editors::tools::Edit::Convert { ids: ids.clone(), to: to.clone(), layer: "F.Cu".into(), keep: true }).unwrap();
    let live: std::collections::BTreeSet<u64> = doc.scene().unwrap().items().iter().map(|i| i.id).collect();
    assert!(ids.iter().chain(&made).all(|i| live.contains(i)) && live.len() == ids.len() + made.len());
    doc.undo().unwrap();
    let made = doc.apply(&crate::editors::tools::Edit::Convert { ids, to, layer: "F.Cu".into(), keep: false }).unwrap();
    eprintln!("result: {} made", made.len());
    std::fs::write(env("KICAD_TEST_OUT"), doc.text().unwrap()).unwrap();
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == before);
}
