use super::*;

#[test]
fn units_are_counted() {
    let def = sexpr::parse(r#"(symbol "a:OP_1" (symbol "OP_1_0_1") (symbol "OP_1_1_1") (symbol "OP_1_3_2"))"#).unwrap();
    assert_eq!((count(&def), styles(&def)), (3, 2));
    let sheet = sexpr::parse(r#"(kicad_sch
        (symbol (lib_id "a:X") (unit 1) (property "Reference" "U1") (instances (project "p" (path "/a" (reference "U1") (unit 2)) (path "/b" (reference "U2") (unit 1)))))
        (symbol (lib_id "a:X") (unit 3) (property "Reference" "U?"))
        (symbol (lib_id "a:Y") (unit 4) (property "Reference" "U?")))"#).unwrap();
    let part = |reference: &str| Unit { reference: reference.into(), lib_id: "a:X".into(), unit: 1, count: 4, angle: 0. };
    assert_eq!(placed_units([&sheet].into_iter(), &part("U1")), [2].into());
    assert_eq!(placed_units([&sheet].into_iter(), &part("U2")), [1].into());
    assert_eq!(placed_units([&sheet].into_iter(), &part("U?")), [3].into());
}

/// A dual op amp placed unit by unit, for KiCad to read, then undone.
#[test]
#[ignore = "requires the real Blood library, KiCad's libraries and KICAD_TEST_OUT"]
fn a_part_placed_unit_by_unit() {
    let file = PathBuf::from(std::env::var_os("KICAD_TEST_OUT").unwrap()).join("units.kicad_sch");
    fs::write(&file, r#"(kicad_sch (version 20260306) (generator "eeschema") (generator_version "10.0") (uuid "11111111-1111-4111-8111-111111111111") (paper "A4") (lib_symbols) (sheet_instances (path "/" (page "1"))) (embedded_fonts no))"#).unwrap();
    let mut doc = Document::open(&file).unwrap();
    let was = doc.text().unwrap();
    let numbers = crate::editors::tools::Numbers { copies: vec![("/11111111-1111-4111-8111-111111111111".into(), 0)], ..Default::default() };
    let part = crate::editors::tools::Part { unit: 1, footprint: "Package_SO:SOIC-8_3.9x4.9mm_P1.27mm".into() };
    let first = Edit::PlaceSymbol { lib_id: "Amplifier_Operational:LM358".into(), at: [101.6, 76.2], angle: 0., numbers: Some(numbers), part };
    let ghost = doc.ghost(&first).unwrap();
    assert!(ghost.len() > 5);
    let says = |what: &str| ghost.iter().any(|i| matches!(&i.shape, crate::canvas::Shape::Strokes(.., t) if t.contains(what)));
    assert!(says("U1") && !says("U?"), "the number is shown before it is placed");
    assert!(doc.text().unwrap() == was, "looking changes nothing");
    let mut id = doc.apply(&first).unwrap()[0];
    let whole = sexpr::parse(&doc.text().unwrap()).unwrap();
    assert_eq!(whole.all("symbol").next().unwrap().all("pin").count(), 8);
    for (unit, angle) in [(2, 90.), (3, 0.)] {
        let one = doc.unit_of(id).unwrap();
        assert_eq!((one.reference.as_str(), one.unit, one.count), ("U1", unit - 1, 3));
        let next = Edit::PlaceUnit { like: id, unit, at: [101.6 + 25.4 * (unit - 1) as f64, 76.2], angle };
        assert!(doc.ghost(&next).unwrap().len() > 2);
        id = doc.apply(&next).unwrap()[0];
    }
    assert!(doc.apply(&Edit::PlaceUnit { like: id, unit: 4, at: [0.; 2], angle: 0. }).is_err());
    let text = doc.text().unwrap();
    fs::write(&file, &text).unwrap();
    let whole = sexpr::parse(&text).unwrap();
    assert_eq!(placed_units([&whole].into_iter(), &doc.unit_of(id).unwrap()), [1, 2, 3].into());
    assert_eq!(text.matches("SOIC-8_3.9x4.9mm").count(), 3);
    // A copy of the part hangs on the cursor with the number it gets, all units with the same one.
    let ids: Vec<u64> = whole.all("symbol").map(|s| doc.find(&s.get("uuid").unwrap().arg(0)).unwrap()).collect();
    let clip = doc.copy_out(&ids, [0.; 2]).unwrap();
    let numbers = crate::editors::tools::Numbers { copies: vec![("/11111111-1111-4111-8111-111111111111".into(), 0)], ..Default::default() };
    let paste = Edit::Paste { text: clip, from: [0.; 2], to: [0., 50.8], numbers: Some(numbers) };
    let names = |items: &[crate::canvas::Item]| {
        let mut all: Vec<String> = items.iter().filter_map(|i| match &i.shape { crate::canvas::Shape::Strokes(.., t) if t.starts_with('U') => Some(t.clone()), _ => None }).collect();
        all.sort();
        all
    };
    assert_eq!(names(&doc.ghost(&paste).unwrap()), ["U2A", "U2B", "U2C"]);
    assert!(doc.text().unwrap() == text, "looking changes nothing");
    let id = doc.apply(&paste).unwrap()[0];
    assert_eq!(doc.unit_of(id).unwrap().reference, "U2");
    doc.undo().unwrap();
    for _ in 0..3 {
        doc.undo().unwrap();
    }
    assert!(doc.text().unwrap() == was);
}
