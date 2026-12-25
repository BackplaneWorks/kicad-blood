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
        let (_, nodes) = update_pcb::read_netlist(&update_pcb::schematic(&path).unwrap().0, &folder).unwrap();
        ["1", "2", "3", "4"].map(|p| nodes[&("U1".to_string(), p.to_string())].net.clone())
    };
    assert_eq!(nets(), ["/A", "B", "/C", "/D"]);
    let mut doc = Document::open(&path).unwrap();
    let was = doc.text().unwrap();
    let pins = doc.swappable().unwrap();
    assert_eq!(pins.iter().map(|p| format!("{} {} {}", p.reference, p.number, p.name)).collect::<Vec<_>>(), ["U1 1 P1", "U1 2 P2", "U1 3 P3", "U1 4 P4"]);
    let own = |p: &Swappable| p.label.clone().unwrap().0;
    let steps = [
        ("pins", Edit::SwapPins { id: pins[0].symbol, pins: ["1".into(), "2".into()] }, ["B", "/A", "/C", "/D"]),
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
        doc.apply(&Edit::SwapPins { id: pins[0].symbol, pins: ["1".into(), "2".into()] }).unwrap();
    }
    assert!(!doc.text().unwrap().contains("lib_name"));
    assert!(doc.apply(&Edit::SwapPins { id: pins[0].symbol, pins: ["1".into(), "3".into()] }).unwrap_err().contains("no such two pins"));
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
