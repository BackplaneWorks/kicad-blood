use super::*;

fn parsed(s: &str) -> Sexpr {
    crate::editors::sexpr::parse(s).unwrap()
}
fn pad(s: &str) -> Source {
    Source::Pad(pads::copper_in_library(&parsed(s)))
}
fn how(by: f64, round: bool, layer: Option<&'static str>, grid: Option<f64>) -> How<'static> {
    How { by, round, layer, width: None, grid, usual: &|_| 0.05 }
}
fn corners(n: &Sexpr) -> Vec<XY> {
    n.get("pts").unwrap().items()[1..].iter().map(|p| [p.num(0).unwrap(), p.num(1).unwrap()]).collect()
}

#[test]
fn an_outline_goes_around() {
    let around = |s: &str, by, round| super::around(&parsed(s), by, round, None);
    let Some(Around::Ring(r)) = around("(gr_line (start 0 0) (end 10 0))", 1e6, true) else { panic!() };
    assert_eq!(r.iter().map(|s| s.mid).collect::<Vec<_>>(), [None, Some([11e6, 0.]), None, Some([-1e6, 0.])]);
    let Some(Around::Ring(r)) = around("(gr_arc (start 5 0) (mid 0 5) (end -5 0))", 1e6, true) else { panic!() };
    assert!((0..4).all(|i| r[i].b == r[(i + 1) % 4].a), "{r:?}");
    assert_eq!((r[0].mid, r[1].mid, r[2].mid, r[3].mid), (Some([0., 6e6]), Some([-5e6, -1e6]), Some([0., 4e6]), Some([5e6, -1e6])));
    // Inside it, until nothing is left.
    let inside = |by| around("(gr_rect (start 0 0) (end 10 4))", by, true);
    assert!(matches!(inside(-1e6), Some(Around::Rect([1e6, 1e6], [9e6, 3e6]))));
    assert!(inside(-2e6).is_none());
}
#[test]
fn rectangles_grow_out_to_the_grid() {
    let n = Source::Drawing(parsed("(fp_rect (start -1.003 -2) (end 1.001 2) (stroke (width 0.1) (type solid)) (layer \"F.Fab\"))"));
    let made = outset(&n, &how(0.25, false, Some("F.CrtYd"), Some(0.01)), "fp_");
    let [r] = &made[..] else { panic!() };
    assert_eq!((r.key(), r.xy("start"), r.xy("end"), r.get("layer").unwrap().arg(0)), ("fp_rect", Some([-1.26, -2.25]), Some([1.26, 2.25]), "F.CrtYd".into()));
    assert_eq!(r.at(&["stroke", "width"]).unwrap().num(0), Some(0.1));
}
#[test]
fn pads_get_one_each_way_they_are_shaped() {
    // Turned with the pad, its copper off the hole too. A board counts angles counterclockwise.
    let n = pad("(pad \"1\" thru_hole rect (at 10 0 90) (size 2 1) (drill 0.5 (offset 1 0)) (layers \"*.Cu\" \"*.Mask\"))");
    let made = outset(&n, &how(0.5, false, None, None), "gr_");
    assert_eq!(made.len(), 1);
    assert_eq!((made[0].key(), made[0].get("layer").unwrap().arg(0)), ("gr_poly", "F.Cu".into()));
    assert_eq!(corners(&made[0]), [[9., 0.5], [9., -2.5], [11., -2.5], [11., 0.5]]);
    // On the back, with round corners: four arcs and four lines.
    let n = pad("(pad \"1\" smd roundrect (at 0 0) (size 2 1) (layers \"B.Cu\" \"B.Mask\") (roundrect_rratio 0.25))");
    let made = outset(&n, &how(0.5, true, None, None), "fp_");
    assert_eq!(made.iter().filter(|n| n.key() == "fp_arc").count(), 4);
    assert!(made.len() == 8 && made.iter().all(|n| n.get("layer").unwrap().arg(0) == "B.Cu"));
    assert_eq!(made[0].xy("start"), Some([-1.5, -0.25]));
    // The ends of an oval are half circles, whichever way it lies.
    for size in ["2 1", "1 2"] {
        let made = outset(&pad(&format!("(pad \"1\" smd oval (at 0 0) (size {size}) (layers \"F.Cu\"))")), &how(0.5, true, None, None), "gr_");
        assert_eq!(made.iter().map(Sexpr::key).collect::<Vec<_>>().iter().filter(|k| **k == "gr_arc").count(), 2);
        let mut mids: Vec<XY> = made.iter().filter_map(|n| n.xy("mid")).collect();
        mids.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
        assert_eq!(mids, if size == "2 1" { [[-1.5, 0.], [1.5, 0.]] } else { [[0., -1.5], [0., 1.5]] });
    }
    // As wide as high an oval is a circle.
    for shape in ["circle", "oval"] {
        let made = outset(&pad(&format!("(pad \"1\" smd {shape} (at 3 4 30) (size 2 2) (layers \"F.Cu\"))")), &how(0.5, true, None, None), "gr_");
        assert_eq!((made.len(), made[0].key(), made[0].xy("center"), made[0].xy("end")), (1, "gr_circle", Some([3., 4.]), Some([4.5, 4.])), "{shape}");
    }
    // Out to the grid when it stands straight.
    let made = outset(&pad("(pad \"1\" smd rect (at 0.003 0 90) (size 2 1) (layers \"F.Cu\"))"), &how(0.25, false, None, Some(0.01)), "gr_");
    assert_eq!(corners(&made[0]), [[-0.75, -1.25], [0.76, -1.25], [0.76, 1.25], [-0.75, 1.25]]);
    // What KiCad cannot do either.
    assert!(outset(&pad("(pad \"1\" smd trapezoid (at 0 0) (size 2 1) (rect_delta 0 0.2) (layers \"F.Cu\"))"), &how(1., true, None, None), "gr_").is_empty());
    assert!(outset(&pad("(pad \"1\" smd rect (at 0 0) (size 2 1) (layers \"F.Cu\"))"), &how(-0.5, true, None, None), "gr_").is_empty());
}
#[test]
fn layers_that_differ_get_their_own() {
    let stack = |front: &str| pad(&format!(
        "(pad \"1\" thru_hole circle (at 0 0) (size {front} {front}) (drill 0.5) (layers \"*.Cu\") (padstack (mode front_inner_back) (layer \"Inner\" (shape circle) (size 2 2)) (layer \"B.Cu\" (shape circle) (size 2 2))))"
    ));
    let of = |front, layer| outset(&stack(front), &how(0.5, true, layer, None), "gr_").iter().map(|n| (n.get("layer").unwrap().arg(0), n.xy("end").unwrap()[0])).collect::<Vec<_>>();
    assert_eq!(of("3", None), [("F.Cu".to_owned(), 2.), ("B.Cu".to_owned(), 1.5)]);
    assert_eq!(of("3", Some("F.SilkS")).len(), 2);
    // Alike and onto one layer, it is there once.
    assert_eq!(of("2", Some("F.SilkS")).len(), 1);
}
/// KICAD_TEST_BOARD with an outset of 1 mm around every drawing and pad, for a comparison with KiCad.
#[test]
#[ignore = "requires KICAD_TEST_BOARD, KICAD_TEST_HOW, KICAD_TEST_OUT and the real Blood library"]
fn outset_like_kicad() {
    use crate::editors::tools::Edit;
    let env = |k: &str| std::env::var(k).unwrap();
    let mut doc = crate::engine::Document::open(std::path::Path::new(&env("KICAD_TEST_BOARD"))).unwrap();
    let before = doc.text().unwrap();
    let ids: std::collections::BTreeSet<u64> = doc.scene().unwrap().items().iter().map(|i| i.id).collect();
    let mode = env("KICAD_TEST_HOW");
    let has = |w: &str| mode.contains(w);
    let how = how(if has("in") { -0.1 } else { 1. }, has("round"), has("layer").then_some("Dwgs.User"), has("grid").then_some(0.25));
    let (mut made, mut left) = (vec![], 0);
    for &id in &ids {
        for (_, s) in doc.outset_sources(id).unwrap_or_default() {
            let new = outset(&s, &how, "gr_");
            left += usize::from(new.is_empty());
            made.extend(new.iter().map(Sexpr::compact));
        }
    }
    eprintln!("result: {} made, {left} left out", made.len());
    doc.apply(&Edit::Outset { ids: ids.into_iter().collect(), made, gone: vec![] }).unwrap();
    std::fs::write(env("KICAD_TEST_OUT"), doc.text().unwrap()).unwrap();
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == before);
}
