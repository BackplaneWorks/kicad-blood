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
    // The gap of a hull, in mm.
    let around = std::env::var("KICAD_TEST_GAP").ok().map(|g| g.parse::<f64>().unwrap());
    let ids: Vec<u64> = doc.scene().unwrap().items().iter().map(|i| i.id).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
    let to = match env("KICAD_TEST_HOW").as_str() {
        "poly" => Form::Polygon { line: false, width: None },
        "outline" => Form::Polygon { line: true, width: None },
        "hull" => Form::Polygon { line: true, width: Some(0.2) },
        "zone" => Form::Zone { spec: Default::default() },
        "rule" => Form::Zone { spec: crate::editors::tools::ZoneSpec { keepout: Some(Default::default()), ..Default::default() } },
        "lines" => Form::Lines,
        "tracks" => Form::Tracks,
        _ => Form::Arc,
    };
    // With `keep` all that was there still is, beside what was made.
    let made = doc.apply(&crate::editors::tools::Edit::Convert { ids: ids.clone(), to: to.clone(), layer: "F.Cu".into(), keep: true, around }).unwrap();
    let live: std::collections::BTreeSet<u64> = doc.scene().unwrap().items().iter().map(|i| i.id).collect();
    assert!(ids.iter().chain(&made).all(|i| live.contains(i)) && live.len() == ids.len() + made.len());
    doc.undo().unwrap();
    let made = doc.apply(&crate::editors::tools::Edit::Convert { ids, to, layer: "F.Cu".into(), keep: false, around }).unwrap();
    eprintln!("result: {} made", made.len());
    std::fs::write(env("KICAD_TEST_OUT"), doc.text().unwrap()).unwrap();
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == before);
}

/// Square mm that these polygons and zones cover, each with its holes cut open or apart.
fn covers(made: &[Sexpr]) -> f64 {
    made.iter().map(|n| {
        let rings: Vec<Ring> = if n.key() == "zone" { n.all("polygon").map(|p| ring(p).unwrap()).collect() } else { vec![ring(n).unwrap()] };
        let one = |r: &Ring| r.iter().map(|s| s.a[0] * s.b[1] - s.b[0] * s.a[1]).sum::<f64>().abs() / 2e12;
        one(&rings[0]) - rings[1..].iter().map(one).sum::<f64>()
    }).sum()
}
fn boxed(made: &[Sexpr]) -> [f64; 4] {
    let all = made.iter().flat_map(|n| if n.key() == "zone" { n.all("polygon").flat_map(|p| ring(p).unwrap()).collect() } else { ring(n).unwrap() });
    all.fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, s| [b[0].min(s.a[0] / 1e6), b[1].min(s.a[1] / 1e6), b[2].max(s.a[0] / 1e6), b[3].max(s.a[1] / 1e6)])
}
#[test]
#[ignore = "requires the real Blood library"]
fn letters_codes_and_ellipses_become_shapes() {
    let doc = |items: &str| {
        let mut d = Doc::drawn_from(format!(r#"(kicad_pcb (version 20260206) (generator "pcbnew") (generator_version "10.0") (general (thickness 1.6)) (paper "A4") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (7 "B.SilkS" user)) (setup (pad_to_mask_clearance 0)) {items})"#).as_bytes()).unwrap();
        d.refresh().unwrap();
        d
    };
    let poly = Form::Polygon { line: false, width: None };
    let zone = Form::Zone { spec: Default::default() };
    let all = |d: &Doc, to: &Form, around| {
        let ids: std::collections::BTreeSet<u64> = d.scene.as_ref().unwrap().items().iter().map(|i| i.id).collect();
        d.convert(&ids.into_iter().collect::<Vec<_>>(), to, "F.Cu", false, around).unwrap()
    };
    let near = |a: f64, b: f64, off: f64| assert!((a - b).abs() < off, "{a} is not {b}");
    let text = |more: &str| format!(r#"(gr_text "O8" (at 50 50 30) (layer "F.SilkS"{more}) (uuid "11111111-0000-4000-8000-000000000001") (effects (font (size 3 3) (thickness 0.4))))"#);
    let plain = doc(&text(""));
    // Two letters, one with one hole and one with two.
    let (p, z) = (all(&plain, &poly, None), all(&plain, &zone, None));
    assert_eq!((p.put.len(), z.put.len(), p.gone.len()), (2, 2, 1));
    let mut rings: Vec<usize> = z.put.iter().map(|n| n.all("polygon").count()).collect();
    rings.sort();
    assert_eq!(rings, [2, 3]);
    near(covers(&p.put), covers(&z.put), 1e-4);
    // What it covers and what is cut out of its plate are the whole plate.
    let plate = all(&doc(&text(" knockout")), &zone, None);
    let whole: f64 = plate.put.iter().map(|n| { let mut n = n.clone(); let first = n.get("polygon").unwrap().clone(); n.items_mut().retain(|c| c.key() != "polygon"); n.items_mut().push(first); covers(&[n]) }).fold(0., f64::max);
    near(covers(&plate.put) + covers(&z.put), whole, 1e-3);
    // The plate goes a ninth of the letters' height beyond them, or half the line where that is more.
    for (pen, more) in [(0.4, 3. / 9.), (0.8, 0.4)] {
        let flat = |cut: &str| boxed(&all(&doc(&text(cut).replace("50 50 30", "50 50 0").replace("0.4", &pen.to_string())), &poly, None).put);
        let (inside, plate) = (flat(""), flat(" knockout"));
        (0..4).for_each(|i| near((plate[i] - inside[i]).abs(), more, 1e-5));
    }
    // Wider all around, and narrower.
    let (b, wide, thin) = (boxed(&p.put), all(&plain, &poly, Some(0.5)), all(&plain, &poly, Some(-0.1)));
    let w = boxed(&wide.put);
    for i in 0..4 {
        near((w[i] - b[i]).abs(), 0.5, 0.006);
    }
    assert!(covers(&thin.put) < covers(&p.put) * 0.6 && !thin.put.is_empty());
    assert!(plain.convert(&plain.ids[..0], &poly, "F.Cu", false, None).is_err());

    let code = |more: &str| doc(&format!(r#"(barcode (at 80 60 30) (layer "F.SilkS") (size 10 10) (text "AB") (text_height 1.5) (type qr) (ecc_level L) {more} (uuid "11111111-0000-4000-8000-000000000002"))"#));
    let shown = code("(hide no) (knockout no)");
    let modules = all(&shown, &zone, None);
    assert!(covers(&modules.put) > 35. && covers(&modules.put) < 70., "{}", covers(&modules.put));
    // One box around the code and one around its words, turned with it.
    let boxes = all(&shown, &zone, Some(0.));
    assert_eq!(boxes.put.len(), 2);
    near(covers(&boxes.put[..1]).max(covers(&boxes.put[1..])), 100., 1e-3);
    assert_eq!(all(&code("(hide yes) (knockout no)"), &zone, Some(0.)).put.len(), 1);
    // The same from what is left of its plate.
    let turned = all(&code("(hide no) (knockout yes) (margins 1 1)"), &zone, Some(0.));
    assert_eq!(turned.put.len(), 2);
    near(covers(&turned.put), covers(&boxes.put), 0.05);

    let oval = doc(r#"(gr_ellipse (center 20 20) (major_radius 5) (minor_radius 2) (rotation_angle 30) (stroke (width 0.2) (type solid)) (fill no) (layer "F.SilkS") (uuid "11111111-0000-4000-8000-000000000003"))"#);
    near(covers(&all(&oval, &poly, None).put), std::f64::consts::PI * 10., 0.05);
    assert!(all(&oval, &Form::Lines, None).put.len() > 20);
    // Around the line of a drawing that is not filled: a ring.
    assert_eq!(all(&oval, &zone, Some(0.)).put[0].all("polygon").count(), 2);
    // A hull needs no closed shape.
    let open = doc(r#"(gr_line (start 10 10) (end 20 10) (stroke (width 1) (type solid)) (layer "F.SilkS") (uuid "11111111-0000-4000-8000-000000000004"))"#);
    let id = open.scene.as_ref().unwrap().items()[0].id;
    assert!(open.convert(&[id], &poly, "F.Cu", false, None).is_err());
    let line = Form::Polygon { line: true, width: Some(0.3) };
    let made = all(&open, &line, Some(1.));
    near(covers(&made.put), 30. + std::f64::consts::PI * 2.25, 0.05);
    assert_eq!(made.put[0].at(&["stroke", "width"]).unwrap().num(0), Some(0.3));
}

#[test]
#[ignore = "requires the real Blood library"]
fn letters_of_a_footprint_become_a_part_of_it() {
    let field = |n: u8, name: &str, words: &str, y: f64| format!(r#"(property "{name}" "{words}" (at 0 {y} 30) (layer "F.SilkS") (uuid "11111111-0000-4000-8000-00000000000{n}") (effects (font (size 1 1) (thickness 0.15))))"#);
    let board = |place: &str| format!(r#"(kicad_pcb (version 20260206) (generator "pcbnew") (generator_version "10.0") (general (thickness 1.6)) (paper "A4") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (7 "B.SilkS" user)) (setup (pad_to_mask_clearance 0))
        (footprint "a:b" (layer "F.Cu") (uuid "11111111-0000-4000-8000-000000000001") {place} {} {} {}
        (fp_text user "TL" (at 3 2 75) (layer "F.SilkS") (uuid "11111111-0000-4000-8000-000000000005") (effects (font (size 2 2) (thickness 0.3))))
        (pad "1" smd rect (at 0 0 30) (size 1 1) (layers "F.Cu") (uuid "11111111-0000-4000-8000-000000000006"))
        (group "g" (uuid "11111111-0000-4000-8000-000000000008") (members "11111111-0000-4000-8000-000000000005" "11111111-0000-4000-8000-000000000006")))
        (gr_text "I" (at 80 80) (layer "F.SilkS") (uuid "11111111-0000-4000-8000-000000000007") (effects (font (size 2 2) (thickness 0.3)))))"#,
        field(2, "Reference", "U1", -3.), field(3, "Value", "V1", 5.), field(4, "Note", "N1", 8.));
    let folder = std::env::temp_dir().join(format!("kb-into-part-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("p.kicad_pcb");
    let poly = Form::Polygon { line: false, width: None };
    let zone = Form::Zone { spec: Default::default() };
    for place in ["(at 40 50 30)", "(transform (translate 40 50) (rotate 30) (scale 1 1))"] {
        std::fs::write(&file, board(place)).unwrap();
        let mut doc = crate::engine::Document::open(&file).unwrap();
        let before = doc.text().unwrap();
        // The fields and the words by the last digit of their ids.
        let id = |doc: &mut crate::engine::Document, n: u8| {
            let scene = doc.scene().unwrap();
            let all: std::collections::BTreeSet<u64> = scene.items().iter().map(|i| i.id).chain(scene.pieces.iter().map(|p| p.1)).collect();
            let named: Vec<_> = all.iter().map(|i| (*i, doc.uuid(*i))).collect();
            named.iter().find(|i| i.1.as_ref().is_ok_and(|u| u.ends_with(&format!("00000000000{n}")))).unwrap_or_else(|| panic!("{n}: {named:?}")).0
        };
        let texts: Vec<u64> = [2, 3, 4, 5].map(|n| id(&mut doc, n)).to_vec();
        let free = id(&mut doc, 7);
        let was = doc.scene().unwrap().bounds_of(&texts).unwrap();
        let old = doc.scene().unwrap().items().len();
        let go = |doc: &mut crate::engine::Document, ids: &[u64], to: &Form, keep| doc.apply(&crate::editors::tools::Edit::Convert { ids: ids.to_vec(), to: to.clone(), layer: "F.SilkS".into(), keep, around: None });
        let part = |doc: &mut crate::engine::Document| crate::editors::sexpr::parse(&doc.text().unwrap()).unwrap().get("footprint").unwrap().clone();

        let made = go(&mut doc, &texts, &poly, false).unwrap();
        assert_eq!(made.len(), 1);
        assert_eq!(doc.kind(made[0]).unwrap().0, "footprint");
        let fp = part(&mut doc);
        assert_eq!(fp.all("fp_poly").count(), 8, "two letters of each");
        assert_eq!(fp.all("property").filter(|p| p.flag("hide")).map(|p| p.arg(0)).collect::<Vec<_>>(), ["Reference", "Value"]);
        assert!(fp.all("property").all(|p| p.arg(0) != "Note") && fp.get("fp_text").is_none());
        // The pad is left in its group.
        assert_eq!(fp.at(&["group", "members"]).unwrap().items().len(), 2);
        assert!(parsed(&doc.text().unwrap()).get("gr_poly").is_none());
        // They are where the letters were.
        let scene = doc.scene().unwrap();
        assert!(scene.items().len() < old + 8 && scene.pieces.iter().all(|p| crate::engine::is_pad(p.1)));
        let shapes = scene.items().iter().filter(|i| matches!(&i.shape, crate::canvas::Shape::Polygon(v, _) if v.len() > 8));
        let now = shapes.map(|i| i.bounds()).fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]);
        (0..4).for_each(|i| assert!((was[i] - now[i]).abs() < 0.01, "{place}: {was:?} {now:?}"));
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == before);

        // With the originals kept nothing else of the footprint is new.
        go(&mut doc, &texts[3..], &poly, true).unwrap();
        let fp = part(&mut doc);
        assert_eq!((fp.all("fp_poly").count(), fp.all("fp_text").count(), fp.all("group").count()), (2, 1, 1));
        doc.undo().unwrap();
        // Zones are on the board, and so is what comes from more than the footprint.
        go(&mut doc, &texts[3..], &Form::Zone { spec: crate::editors::tools::ZoneSpec { keepout: Some(Default::default()), ..Default::default() } }, false).unwrap();
        assert_eq!((parsed(&doc.text().unwrap()).all("zone").count(), part(&mut doc).all("fp_text").count(), part(&mut doc).all("zone").count()), (2, 0, 0));
        doc.undo().unwrap();
        // Silkscreen has zones too, without a net.
        go(&mut doc, &texts[3..], &zone, false).unwrap();
        let all = parsed(&doc.text().unwrap());
        assert_eq!((all.all("zone").count(), all.all("zone").filter(|z| z.get("net").is_some() || z.get("layer").unwrap().arg(0) != "F.SilkS").count(), part(&mut doc).all("fp_text").count()), (2, 0, 0));
        doc.undo().unwrap();
        assert_eq!(go(&mut doc, &[texts[3], free], &poly, false).unwrap().len(), 3);
        let all = parsed(&doc.text().unwrap());
        assert_eq!((all.all("gr_poly").count(), all.all("gr_text").count(), part(&mut doc).all("fp_text").count(), part(&mut doc).all("fp_poly").count()), (3, 0, 0, 0));
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == before);
    }
    std::fs::remove_dir_all(&folder).unwrap();
}
