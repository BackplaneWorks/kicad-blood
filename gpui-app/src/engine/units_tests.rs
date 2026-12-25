use super::*;

#[test]
fn units_are_counted() {
    let def = sexpr::parse(r#"(symbol "a:OP_1" (symbol "OP_1_0_1") (symbol "OP_1_1_1") (symbol "OP_1_3_2"))"#).unwrap();
    assert_eq!((count(&def), styles(&def)), (3, 2));
    let sheet = sexpr::parse(r#"(kicad_sch
        (symbol (lib_id "a:X") (unit 1) (property "Reference" "U1") (instances (project "p" (path "/a" (reference "U1") (unit 2)) (path "/b" (reference "U2") (unit 1)))))
        (symbol (lib_id "a:X") (unit 3) (property "Reference" "U?"))
        (symbol (lib_id "a:Y") (unit 4) (property "Reference" "U?")))"#).unwrap();
    let part = |reference: &str| Unit { reference: reference.into(), lib_id: "a:X".into(), unit: 1, count: 4, angle: 0., over: false };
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
    let ghost = doc.ghost(std::slice::from_ref(&first)).unwrap();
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
        let next = Edit::PlaceUnit { like: id, unit, at: [101.6 + 25.4 * (unit - 1) as f64, 76.2], angle, over: false };
        assert!(doc.ghost(std::slice::from_ref(&next)).unwrap().len() > 2);
        id = doc.apply(&next).unwrap()[0];
    }
    assert!(doc.apply(&Edit::PlaceUnit { like: id, unit: 4, at: [0.; 2], angle: 0., over: false }).is_err());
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
    assert_eq!(names(&doc.ghost(std::slice::from_ref(&paste)).unwrap()), ["U2A", "U2B", "U2C"]);
    assert!(doc.text().unwrap() == text, "looking changes nothing");
    let id = doc.apply(&paste).unwrap()[0];
    assert_eq!(doc.unit_of(id).unwrap().reference, "U2");
    doc.undo().unwrap();
    for _ in 0..3 {
        doc.undo().unwrap();
    }
    assert!(doc.text().unwrap() == was);
}

/// What hangs on the cursor turned over is drawn as the click then puts it there, its letters too, and so are the next units.
#[test]
#[ignore = "requires the real Blood library, KiCad's libraries and KICAD_TEST_OUT"]
fn a_part_turned_over_is_drawn_as_it_is_placed() {
    use crate::{canvas::{Item, Shape}, editors::tools::{Mirror, Mode, Picker, Tools}};
    struct Nothing;
    impl Picker for Nothing {
        fn hit(&mut self, _: [f64; 2]) -> Option<u64> {
            None
        }
        fn within(&mut self, _: [f64; 4], _: bool) -> Vec<u64> {
            vec![]
        }
        fn connects(&mut self, _: [f64; 2]) -> bool {
            false
        }
    }
    let file = PathBuf::from(std::env::var_os("KICAD_TEST_OUT").unwrap()).join("over.kicad_sch");
    fs::write(&file, r#"(kicad_sch (version 20260306) (generator "eeschema") (generator_version "10.0") (uuid "11111111-1111-4111-8111-111111111111") (paper "A4") (lib_symbols) (sheet_instances (path "/" (page "1"))) (embedded_fonts no))"#).unwrap();
    let mut doc = Document::open(&file).unwrap();
    let drawn = |items: &[Item]| {
        let near = |p: &[f64; 2]| p.map(|v| (v * 1000.).round() as i64);
        let mut all: Vec<_> = items.iter().filter(|i| !matches!(&i.shape, Shape::Strokes(.., t) if t.starts_with('U'))).map(|i| (i.layer, match &i.shape {
            Shape::Strokes(lines, _, _, text) => (text.clone(), lines.iter().flatten().map(near).collect()),
            _ => (String::new(), { let [x, y, r, b] = i.bounds(); vec![near(&[x, y]), near(&[r, b])] }),
        })).collect();
        all.sort();
        all
    };
    for (n, (turns, mirror)) in [(1, Mirror::Horizontal), (0, Mirror::Vertical), (3, Mirror::Vertical), (2, Mirror::Horizontal)].into_iter().enumerate() {
        let mut t = Tools::default();
        t.set_mode(Mode::PlaceSymbol("Amplifier_Operational:LM358".into()));
        for _ in 0..turns {
            t.rotate(90., None, None, &mut Nothing);
        }
        t.flip(None, mirror, &mut Nothing);
        let mut like = 0;
        for unit in 1..=3 {
            let at = [50.8 * unit as f64, 38.1 * (n + 1) as f64];
            if unit > 1 {
                t.set_mode(Mode::PlaceUnit { like, unit, then: None });
            }
            let edits = t.placed(at);
            // The window draws it once, at the origin, and shifts that.
            let shifted: Vec<Item> = doc.ghost(&t.placed([0.; 2])).unwrap().into_iter().map(|i| Item { shape: crate::editors::tools::shifted(&i.shape, at), ..i }).collect();
            let ghost = drawn(&doc.ghost(&edits).unwrap());
            // The fields keep to the sheet's grid, so they may settle by a step of it when it is put down.
            let but_fields = |mut all: Vec<_>| {
                all.retain(|(_, (text, _)): &(i32, (String, Vec<[i64; 2]>))| text != "LM358");
                all
            };
            assert_eq!(but_fields(ghost.clone()), but_fields(drawn(&shifted)), "{turns} {mirror:?} unit {unit}");
            let (mut made, mut edits) = (0, edits);
            for (i, edit) in edits.iter_mut().enumerate() {
                if let Edit::Flip { ids, .. } | Edit::Rotate { ids, .. } = edit {
                    *ids = vec![made];
                }
                let new = doc.apply(edit).unwrap();
                made = if i == 0 { new[0] } else { made };
            }
            let real: Vec<Item> = doc.scene().unwrap().items().iter().filter(|i| i.id == made).cloned().collect();
            assert!(ghost.len() > 2 && ghost == drawn(&real), "{turns} {mirror:?} unit {unit}: {ghost:?}\n{:?}", drawn(&real));
            let (was, now) = (like, doc.unit_of(made).unwrap());
            if unit > 1 {
                let before = doc.unit_of(was).unwrap();
                assert_eq!((before.angle, before.over), (now.angle, now.over));
            }
            assert!(now.over);
            like = made;
        }
    }
    fs::write(&file, doc.text().unwrap()).unwrap();
}
