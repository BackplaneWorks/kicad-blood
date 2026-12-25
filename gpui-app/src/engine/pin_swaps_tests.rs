use super::*;

const FONT: &str = "(effects (font (size 1.27 1.27)))";

fn uuid(n: u32) -> String {
    format!("40000000-0000-4000-8000-{n:012}")
}
fn pin(n: u32, y: f64, x: f64, turn: u32) -> String {
    format!(r#"(pin passive line (at {x} {y} {turn}) (length 1.27) (name "P{n}" {FONT}) (number "{n}" {FONT}))"#)
}
/// A part of two units with an input and an output each, U1 all over. Its symbols are ids 10 and 20.
pub(in crate::engine::blood) fn sheet(items: &str) -> String {
    let unit = |id: u32, y: u32, unit: u32| format!(
        r#"(symbol (lib_id "T:Q") (at 100 {y} 0) (unit {unit}) (body_style 1) (exclude_from_sim no) (in_bom yes) (on_board yes) (in_pos_files yes) (dnp no) (uuid "{}")
        (property "Reference" "U1" (at 100 {y} 0) {FONT}) (property "Value" "Q" (at 100 {y} 0) {FONT}) (property "Footprint" "" (at 100 {y} 0) {FONT})
        (instances (project "swap" (path "/{}" (reference "U1") (unit {unit})))))"#, uuid(id), uuid(1));
    let text = |k: &str, v: &str| format!(r#"(property "{k}" "{v}" (at 0 0 0) {FONT})"#);
    format!(
        r#"(kicad_sch (version 20260306) (generator "eeschema") (generator_version "10.0") (uuid "{}") (paper "A4")
        (lib_symbols (symbol "T:Q" (exclude_from_sim no) (in_bom yes) (on_board yes) (in_pos_files yes) (duplicate_pin_numbers_are_jumpers no) {} {}
            (symbol "Q_1_1" {} {}) (symbol "Q_2_1" {} {}) (embedded_fonts no)))
        {} {} {items} (sheet_instances (path "/" (page "1"))) (embedded_fonts no))"#,
        uuid(1), text("Reference", "U"), text("Value", "Q"), pin(1, 0., -5.08, 0), pin(2, 0., 5.08, 180), pin(3, 0., -5.08, 0), pin(4, 0., 5.08, 180), unit(10, 50, 1), unit(20, 80, 2))
}
pub(in crate::engine::blood) fn label(n: u32, kind: &str, t: &str, x: f64, y: f64) -> String {
    let shape = if kind == "label" { "" } else { "(shape input) " };
    format!(r#"({kind} "{t}" {shape}(at {x} {y} 0) (effects (font (size 1.27 1.27)) (justify left bottom)) (uuid "{}"))"#, uuid(n))
}
pub(in crate::engine::blood) fn wire(n: u32, x: [f64; 2], y: [f64; 2]) -> String {
    format!(r#"(wire (pts (xy {} {}) (xy {} {})) (stroke (width 0) (type default)) (uuid "{}"))"#, x[0], y[0], x[1], y[1], uuid(n))
}
/// A label on the pin itself, one at the end of its wire and one on the middle of it.
fn four() -> String {
    label(30, "label", "A", 94.92, 50.) + &wire(41, [105.08, 120.], [50.; 2]) + &label(31, "global_label", "B", 120., 50.)
        + &wire(42, [94.92, 80.], [80.; 2]) + &label(32, "label", "C", 87.63, 80.) + &label(33, "label", "D", 105.08, 80.)
}
fn unit(n: &Sexpr) -> u32 {
    word(n, "unit").parse().unwrap()
}
fn found(items: &str) -> Vec<Option<String>> {
    let sheet = sexpr::parse(&sheet(items)).unwrap();
    let all = drawn(&sheet, unit);
    labels(&sheet, &all).into_iter().map(|l| l.map(|l| sheet.items()[l].arg(0))).collect()
}

#[test]
fn a_pin_has_the_one_label_on_its_own_wire() {
    let some = |t: [&str; 4]| t.map(|t| (!t.is_empty()).then(|| t.to_string())).to_vec();
    assert_eq!(found(&four()), some(["A", "B", "C", "D"]));
    // A second label on the wire, or a second pin.
    assert_eq!(found(&(four() + &label(50, "label", "E", 110., 50.))), some(["A", "", "C", "D"]));
    assert_eq!(found(&(four() + &wire(51, [105.08; 2], [50., 80.]))), some(["A", "", "C", ""]));
    // A wire that only crosses is another one, until there is a junction.
    let cross = four() + &wire(52, [110.; 2], [40., 60.]) + &label(53, "label", "F", 110., 40.);
    assert_eq!(found(&cross), some(["A", "B", "C", "D"]));
    assert_eq!(found(&(cross + r#"(junction (at 110 50) (diameter 0) (uuid "j"))"#)), some(["A", "", "C", "D"]));
}

#[test]
fn units_need_a_label_on_every_pin() {
    let of = |items: &str, units: &[usize]| {
        let sheet = sexpr::parse(&sheet(items)).unwrap();
        let all = drawn(&sheet, unit);
        let at: Vec<usize> = units.iter().map(|&n| sheet.items().iter().position(|i| word(i, "uuid") == uuid(n as u32)).unwrap()).collect();
        rows(&sheet, &all, &at).map(|r| r.iter().map(|r| r.iter().map(|&l| sheet.items()[l].arg(0)).collect::<String>()).collect::<Vec<_>>())
    };
    assert_eq!(of(&four(), &[10, 20]).unwrap(), ["AC", "BD"]);
    assert_eq!(of(&four(), &[20, 10]).unwrap(), ["CA", "DB"]);
    assert!(of(&four(), &[10]).unwrap_err().contains("two or more"));
    assert!(of(&label(30, "label", "A", 94.92, 50.), &[10, 20]).unwrap_err().contains("one label"));
}

/// Swapped and saved, both editors find the same nets. KICAD_TEST_OUT keeps the sheets for KiCad.
#[test]
#[ignore = "requires the real Blood library; KICAD_TEST_OUT is a folder"]
fn pins_and_labels_swap_on_a_sheet() {
    let folder = PathBuf::from(std::env::var_os("KICAD_TEST_OUT").unwrap()).join("swap");
    fs::create_dir_all(&folder).unwrap();
    let path = folder.join("swap.kicad_sch");
    fs::write(&path, sheet(&four())).unwrap();
    fs::write(folder.join("swap.kicad_pro"), "{}").unwrap();
    let nets = || {
        let (_, nodes) = update_pcb::read_netlist(&update_pcb::schematic(&path).unwrap().netlist, &folder).unwrap();
        ["1", "2", "3", "4"].map(|p| nodes[&("U1".to_string(), p.to_string())].net.clone())
    };
    assert_eq!(nets(), ["/A", "B", "/C", "/D"]);
    let mut doc = Document::open(&path).unwrap();
    let was = doc.text().unwrap();
    let pins = doc.swappable().unwrap();
    assert_eq!(pins.iter().map(|p| format!("{} {} {}", p.reference, p.number, p.name)).collect::<Vec<_>>(), ["U1 1 P1", "U1 2 P2", "U1 3 P3", "U1 4 P4"]);
    let own = |p: &Swappable| p.label.clone().unwrap().0;
    let steps = [
        ("pins", Edit::SwapPins { id: pins[0].symbol, pins: vec!["1".into(), "2".into()] }, ["B", "/A", "/C", "/D"]),
        // A local label keeps its kind, so it is the names that change.
        ("labels", Edit::SwapLabels { rows: vec![vec![own(&pins[0]), own(&pins[1])]] }, ["/B", "A", "/C", "/D"]),
        ("units", Edit::SwapLabels { rows: doc.unit_labels(&[pins[0].symbol, own(&pins[0]), pins[2].symbol]).unwrap() }, ["/C", "D", "/A", "/B"]),
    ];
    for (name, edit, want) in steps {
        doc.apply(&edit).unwrap();
        doc.save().unwrap();
        assert_eq!(nets(), want, "{name}");
        fs::copy(&path, folder.join(format!("{name}.kicad_sch"))).unwrap();
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == was, "{name}");
    }
    // Swapped back, the symbol is the library's again.
    for _ in 0..2 {
        doc.apply(&Edit::SwapPins { id: pins[0].symbol, pins: vec!["1".into(), "2".into()] }).unwrap();
    }
    assert!(!doc.text().unwrap().contains("lib_name"));
    assert!(doc.apply(&Edit::SwapPins { id: pins[0].symbol, pins: vec!["1".into(), "3".into()] }).unwrap_err().contains("no such two pins"));
}

/// Swapped and turned in the hand, it is drawn as it will lie.
#[test]
#[ignore = "requires the real Blood library; KICAD_TEST_OUT is a folder"]
fn a_swap_in_the_hand_is_drawn_as_it_will_lie() {
    let path = PathBuf::from(std::env::var_os("KICAD_TEST_OUT").unwrap()).join("held.kicad_sch");
    fs::write(&path, sheet(&four())).unwrap();
    let mut doc = Document::open(&path).unwrap();
    let was = doc.text().unwrap();
    let pins = doc.swappable().unwrap();
    let own = |p: &Swappable| p.label.clone().unwrap().0;
    let swap = |ids: &[u64]| Edit::SwapPlaces { ids: ids.to_vec() };
    let turn = |ids: &[u64]| Edit::Rotate { ids: ids.to_vec(), center: [100., 65.], degrees: 90. };
    let look = |items: &[crate::canvas::Item]| {
        let mut all: Vec<String> = items.iter().map(|i| format!("{} {:?}", i.layer, i.shape)).collect();
        all.sort();
        all
    };
    // Three, not in the order of the sheet, so that the order counts.
    let (labels, units) = ([own(&pins[3]), own(&pins[0]), own(&pins[2])], [pins[2].symbol, pins[0].symbol]);
    let places = |doc: &mut Document, ids: &[u64]| ids.iter().map(|&id| {
        let of: HashMap<_, _> = doc.properties(id).unwrap().into_iter().map(|p| (p.0, p.1)).collect();
        [of["X"].clone(), of["Y"].clone()]
    }).collect::<Vec<_>>();
    for (ids, swaps, turned) in [(&labels[..], 1, false), (&labels, 2, true), (&units, 1, false), (&units, 1, true)] {
        let steps = |ids: &[u64]| (0..swaps).map(|_| swap(ids)).chain(turned.then(|| turn(ids))).collect::<Vec<_>>();
        let held = crate::engine::glimpse_after(&doc.copy_out(ids, [0.; 2]).unwrap(), false, &steps(&[])).unwrap();
        let mut from = places(&mut doc, ids);
        for e in steps(ids) {
            doc.apply(&e).unwrap();
        }
        if !turned {
            // Each went to the place of the next.
            from.rotate_left(1);
            assert_eq!(places(&mut doc, ids), from);
        }
        let lies: Vec<_> = doc.scene().unwrap().items().iter().filter(|i| ids.contains(&i.id)).cloned().collect();
        assert_eq!(look(&held.shapes), look(&lies), "{swaps} {turned}");
        for _ in steps(ids) {
            doc.undo().unwrap();
        }
        assert!(doc.text().unwrap() == was);
    }
}

/// Three in a row, as KiCad does it: two and two in the order chosen, each time by what is drawn by then.
#[test]
fn each_pin_takes_the_place_of_the_next() {
    let place = |sheet: &Sexpr, at: usize| {
        let mut all: Vec<_> = drawn(sheet, unit).into_iter().filter(|p| p.0 == at).map(|p| (p.1.number, p.1.at)).collect();
        all.sort_by(|a, b| a.0.cmp(&b.0));
        all
    };
    let text = sheet("").replace("(symbol \"Q_1_1\"", &format!("(symbol \"Q_1_1\" {}", pin(5, 2.54, 5.08, 180)));
    let tree = sexpr::parse(&text).unwrap();
    let at = tree.items().iter().position(|n| n.key() == "symbol").unwrap();
    let was = place(&tree, at);
    let mut sheets = Sheets::one(tree);
    exchange_pins(&mut sheets, (0, at), 1, &[["1", "2"], ["2", "5"]]).unwrap();
    let out = sheets.changed();
    let mut now = sexpr::parse(&text).unwrap();
    // The symbol and the drawing it has now, back in the sheet.
    let (symbol, drawing) = (out.iter().find(|n| n.get("lib_id").is_some()).unwrap(), out.iter().find(|n| n.get("lib_id").is_none()).unwrap());
    now.items_mut()[at] = symbol.clone();
    now.items_mut().iter_mut().find(|n| n.key() == "lib_symbols").unwrap().items_mut().push(drawing.clone());
    let now = place(&now, at);
    assert_eq!([now[0].1, now[1].1, now[2].1], [was[1].1, was[2].1, was[0].1]);
}

/// Each pin is an item to choose, and nothing else: an edit made for whole items leaves it alone.
#[test]
#[ignore = "requires the real Blood library"]
fn a_symbol_is_picked_by_its_body_not_beside_its_pins_and_fields() {
    let path = std::env::temp_dir().join(format!("kb-body-{}.kicad_sch", std::process::id()));
    let body = r#"(symbol "Q_1_1" (rectangle (start -2.54 2.54) (end 2.54 -2.54) (stroke (width 0.254) (type default)) (fill (type none)))"#;
    let text = sheet("").replace("(symbol \"Q_1_1\"", body).replace("\"U1\" (at 100 50 0)", "\"U1\" (at 100 40 0)");
    fs::write(&path, text).unwrap();
    let mut doc = Document::open(&path).unwrap();
    let scene = doc.scene().unwrap();
    let mut on = |at| doc.hit_seen(at, 0.01, &scene).unwrap();
    let symbol = on([98.2, 51.8]);
    assert!(symbol.is_some());
    assert_eq!([on([100., 40.]), on([105., 50.])], [symbol; 2], "what is drawn still counts");
    assert_eq!([on([104.5, 41.]), on([104.5, 52.]), on([98.2, 45.])], [None; 3]);
}

#[test]
#[ignore = "requires the real Blood library"]
fn pins_are_chosen_and_get_what_the_helpers_put_on_them() {
    use crate::editors::tools::{LabelKind, PutOn};
    use crate::engine::is_piece;
    let folder = std::env::temp_dir().join(format!("kb-pins-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let path = folder.join("swap.kicad_sch");
    let sub = format!(r#"(sheet (at 150 40) (size 20 20) (stroke (width 0) (type default)) (fill (color 0 0 0 0)) (uuid "{}") (property "Sheetname" "S" (at 150 39 0) {FONT}) (property "Sheetfile" "s.kicad_sch" (at 150 61 0) {FONT}) (pin "CLK" output (at 150 50 180) (uuid "{}") {FONT}))"#, uuid(70), uuid(71));
    fs::write(&path, sheet(&sub)).unwrap();
    fs::write(folder.join("swap.kicad_pro"), "{}").unwrap();
    let mut doc = Document::open(&path).unwrap();
    let was = doc.text().unwrap();
    let scene = doc.scene().unwrap();
    let pins = doc.swappable().unwrap();
    let ids: Vec<u64> = pins.iter().map(|p| p.id.unwrap()).collect();
    assert_eq!((ids.len(), ids.iter().collect::<std::collections::HashSet<_>>().len()), (4, 4));
    for (p, id) in pins.iter().zip(&ids) {
        // On the pin it comes first and its symbol after it, on the body there is only that.
        assert_eq!(doc.hits_seen(p.at, 0.5, &scene).unwrap()[..2], [*id, p.symbol]);
        assert_eq!((doc.owner(*id).unwrap(), doc.kind(*id).unwrap().0), (p.symbol, "pin".to_owned()));
        assert_eq!(doc.hit_seen(p.at, 0.5, &scene).unwrap(), Some(p.symbol));
        assert_eq!(doc.in_place_of_pins(&[*id]).unwrap(), [p.symbol]);
        let own = doc.properties(*id).unwrap();
        assert!(["Symbol", "Number"].iter().zip([&p.reference, &p.number]).all(|(k, v)| own.iter().any(|f| f.0 == *k && f.1 == *v)), "{own:?}");
    }
    assert!(doc.in_place_of_pins(&ids[..2]).unwrap().is_empty());
    for edit in [Edit::Move { ids: vec![ids[0]], delta: [1., 0.] }, Edit::Delete { ids: ids.clone() }, Edit::SetProperty { id: ids[0], key: "X".into(), value: "3".into() }] {
        assert!(doc.apply(&edit).unwrap_err().contains("one of its pins"), "{edit:?}");
    }
    // The pin of a sheet too.
    let sheets = doc.sheet_pin_spots().unwrap();
    let [(own, spot)] = &sheets[..] else { panic!("{sheets:?}") };
    assert!(is_piece(*own) && doc.hits_seen([150., 50.], 0.3, &scene).unwrap()[0] == *own);
    assert_eq!((spot.away, spot.name.as_str(), spot.shape.as_str(), doc.kind(*own).unwrap().0.as_str()), ([-1., 0.], "CLK", "output", "sheet_pin"));

    let spots: Vec<_> = pins[..2].iter().map(|p| p.spot.clone()).chain([spot.clone()]).collect();
    let kinds = |doc: &mut Document, key: &str| sexpr::parse(&doc.text().unwrap()).unwrap().all(key).map(|n| n.compact()).collect::<Vec<_>>();
    for (what, key) in [(PutOn::NoConnects, "no_connect"), (PutOn::Labels(LabelKind::Global), "global_label"), (PutOn::Labels(LabelKind::Hier), "hierarchical_label"), (PutOn::Labels(LabelKind::Local), "label"), (PutOn::Wires { delta: [0.; 2], step: 1.27 }, "wire")] {
        let made = doc.apply(&Edit::PutOn { spots: spots.clone(), what }).unwrap();
        let put = kinds(&mut doc, key);
        assert_eq!((made.len(), put.len()), (3, 3), "{key}");
        if key == "global_label" {
            assert!(put[0].contains("(shape input) (at 94.92 50 180)") && put[2].contains("\"CLK\" (shape output) (at 150 50 180)"), "{put:?}");
        }
        if let Some(out) = std::env::var_os("KICAD_TEST_OUT") {
            fs::write(PathBuf::from(out).join(format!("pins-{key}.kicad_sch")), doc.text().unwrap()).unwrap();
        }
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == was, "{key}: one step takes back all");
    }
    doc.apply(&Edit::DropPins { id: doc.owner(*own).unwrap(), names: vec![doc.pin_name(*own).unwrap()] }).unwrap();
    assert!(doc.sheet_pin_spots().unwrap().is_empty());
}
