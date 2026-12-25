use super::*;
use crate::editors::{corners::Oval, tools::LabelKind};

#[test]
fn a_polygon_is_closed_once_and_filled_in_its_own_color() {
    let corners = vec![[1., 2.], [5., 2.], [3., 4.]];
    let mut closed = corners.clone();
    closed.push(corners[0]);
    for (g, fill) in [
        (Graphic::Poly(corners.clone()), "none"),
        (Graphic::FilledPoly(corners), "outline"),
        (Graphic::FilledPoly(closed), "outline"),
    ] {
        let n = shape(&g, 0.15).unwrap();
        assert_eq!(n.key(), "polyline");
        assert_eq!(n.get("pts").unwrap().compact(), "(pts (xy 1 2) (xy 5 2) (xy 3 4) (xy 1 2))");
        assert_eq!(n.at(&["fill", "type"]).unwrap().arg(0), fill);
        assert_eq!(n.at(&["stroke", "width"]).unwrap().num(0), Some(0.15));
    }
}

#[test]
fn a_pin_goes_to_the_nearest_edge() {
    let (at, size) = ([10., 20.], [30., 10.]);
    assert_eq!(on_edge(at, size, [11., 25.]), ([10., 25.], 180.));
    assert_eq!(on_edge(at, size, [41., 25.]), ([40., 25.], 0.));
    assert_eq!(on_edge(at, size, [25., 19.]), ([25., 20.], 90.));
    assert_eq!(on_edge(at, size, [25., 29.]), ([25., 30.], 270.));
}

#[test]
fn labels_inside_get_their_pins() {
    let mut s = sexpr::parse(r#"(sheet (at 10 20) (size 30 5) (property "Sheetname" "N" (at 0 0 0)) (pin "A" input (at 10 22.86 180)) (instances))"#).unwrap();
    let labels = [("OUT", "output"), ("B", "input"), ("A", "input"), ("AA", "bidirectional")].map(|(a, b)| (a.to_string(), b.to_string()));
    line_up(&mut s, &labels, 1.27, &autoplace::labels::Ratios::of(&Value::Null)).unwrap();
    let pins: Vec<_> = s.all("pin").map(|p| (p.arg(0), p.arg(1), p.get("at").unwrap().compact())).collect();
    let pins: Vec<_> = pins.iter().map(|p| (p.0.as_str(), p.1.as_str(), p.2.as_str())).collect();
    assert_eq!(pins, [("A", "input", "(at 10 22.86 180)"), ("AA", "bidirectional", "(at 10 25.4 180)"), ("B", "input", "(at 10 27.94 180)"), ("OUT", "output", "(at 40 22.86 0)")]);
    assert_eq!(s.get("size").unwrap().compact(), "(size 30 10.48)");
    assert_eq!(s.items().last().unwrap().key(), "instances");
}

/// Everything drawn on a new sheet, written for KiCad to read, then undone.
#[test]
#[ignore = "requires the real Blood library and KICAD_TEST_OUT"]
fn a_sheet_with_everything_drawn() {
    let out = PathBuf::from(std::env::var_os("KICAD_TEST_OUT").unwrap());
    let root = out.join("drawn.kicad_sch");
    let blank = |uuid: &str, more: &str| format!(r#"(kicad_sch (version 20260306) (generator "eeschema") (generator_version "10.0") (uuid "{uuid}") (paper "A4") (lib_symbols) {more} (sheet_instances (path "/" (page "1"))) (embedded_fonts no))"#);
    fs::write(&root, blank("11111111-1111-4111-8111-111111111111", "")).unwrap();
    let label = |name: &str, shape: &str, y: f64| format!(r#"(hierarchical_label "{name}" (shape {shape}) (at 50.8 {y} 180) (effects (font (size 1.27 1.27)) (justify right)) (uuid "22222222-2222-4222-8222-2222222222{:02}"))"#, y as u32);
    fs::write(out.join("power.kicad_sch"), blank("33333333-3333-4333-8333-333333333333", &(label("VIN", "input", 50.8) + &label("VOUT", "output", 60.96)))).unwrap();
    let mut doc = Document::open(&root).unwrap();
    let was = doc.text().unwrap();
    let sheet = |name: &str, file: &str, y| Edit::Sheet { at: [50.8, y], size: [38.1, 5.08], name: name.into(), file: file.into(), pages: vec!["1".into(), "3".into()] };
    let id = doc.apply(&sheet("Power", "power.kicad_sch", 50.8)).unwrap()[0];
    doc.apply(&sheet("Power", "power.kicad_sch", 88.9)).unwrap();
    assert!(doc.apply(&sheet("Loop", "drawn.kicad_sch", 120.)).is_err());
    let text = doc.text().unwrap();
    for said in [r#""Sheetname" "Power""#, r#""Sheetname" "Power_1""#, r#"(page "2")"#, r#"(page "4")"#] {
        assert!(text.contains(said), "{said}");
    }
    doc.apply(&Edit::SheetPins { id, labels: vec![("VIN".into(), "input".into()), ("VOUT".into(), "output".into())] }).unwrap();
    assert!(doc.apply(&Edit::SheetPin { at: [51., 53.34], name: "VIN".into(), shape: "input".into() }).is_err());
    assert!(doc.apply(&Edit::SheetPin { at: [150., 53.34], name: "X".into(), shape: "input".into() }).is_err());
    doc.apply(&Edit::SheetPin { at: [50.8, 91.44], name: "VIN".into(), shape: "input".into() }).unwrap();
    doc.apply(&Edit::SheetPin { at: [88.9, 91.44], name: "VOUT".into(), shape: "output".into() }).unwrap();
    doc.apply(&Edit::Wire { points: vec![[88.9, 53.34], [101.6, 53.34], [101.6, 91.44], [88.9, 91.44]], bus: false }).unwrap();
    doc.apply(&Edit::Wire { points: vec![[50.8, 53.34], [38.1, 53.34], [38.1, 91.44], [50.8, 91.44]], bus: false }).unwrap();
    doc.apply(&Edit::Label { at: [38.1, 60.96], text: "IN".into(), kind: LabelKind::Local, turn: 0., shape: String::new() }).unwrap();
    doc.apply(&Edit::Label { at: [101.6, 60.96], text: "HV".into(), kind: LabelKind::Flag, turn: 0., shape: String::new() }).unwrap();
    for (i, g) in [
        Graphic::Line([120., 50.], [150., 60.]),
        Graphic::Rect([120., 70.], [150., 80.]),
        Graphic::Circle([135., 95.], 6.),
        Graphic::Arc([120., 110.], [135., 104.], [150., 110.]),
        Graphic::Ellipse(Oval { center: [135., 160.], long: 15., short: 5., turn: 30., part: None }),
        Graphic::Ellipse(Oval { center: [135., 175.], long: 15., short: 5., turn: 0., part: Some([10., 200.]) }),
        Graphic::Curve([[120., 140.], [130., 130.], [140., 150.], [150., 140.]]),
        Graphic::Poly(vec![[120., 120.], [150., 120.], [135., 130.]]),
    ].into_iter().enumerate() {
        assert_eq!(doc.apply(&Edit::Graphic { layer: String::new(), width: 0., shape: g }).unwrap().len(), 1, "{i}");
    }
    doc.check().unwrap();
    doc.save().unwrap();
    while doc.history().last().is_some() {
        doc.undo().unwrap();
    }
    assert!(doc.text().unwrap() == was);
}
