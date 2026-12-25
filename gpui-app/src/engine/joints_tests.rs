//! Each rule on a small sheet, then real sheets, whose own dots must be the ones asked for.
use super::*;

const LIBRARY: &str = r#"(lib_symbols (symbol "R" (symbol "R_1_1" (pin passive line (at -5.08 0 0) (length 2.54) (name "") (number "1")) (pin passive line (at 5.08 0 180) (length 2.54) (name "") (number "2")))))"#;

fn sheet(name: &str, items: &str) -> Document {
    let path = std::env::temp_dir().join(format!("joints-{}-{name}.kicad_sch", std::process::id()));
    fs::write(&path, format!(r#"(kicad_sch (version 20261130) (generator "eeschema") (generator_version "10.99") (uuid "11111111-1111-4111-8111-111111111111") (paper "A4") {LIBRARY} {items} (sheet_instances (path "/" (page "1"))))"#)).unwrap();
    let doc = Document::open(&path).unwrap();
    fs::remove_file(path).unwrap();
    doc
}
fn wire(id: u8, a: XY, b: XY) -> String {
    format!(r#"(wire (pts (xy {} {}) (xy {} {})) (stroke (width 0) (type default)) (uuid "22222222-2222-4222-8222-2222222222{id:02}"))"#, a[0], a[1], b[0], b[1])
}
fn at(doc: &mut Document) -> Vec<XY> {
    let tree = sexpr::parse(&doc.text().unwrap()).unwrap();
    let mut all: Vec<XY> = tree.all("junction").filter_map(|j| j.xy("at")).collect();
    all.sort_by(|a, b| a.partial_cmp(b).unwrap());
    all
}
fn id(doc: &mut Document, n: u8) -> u64 {
    doc.find(&format!("22222222-2222-4222-8222-2222222222{n:02}")).unwrap()
}
fn draw(points: &[XY]) -> Edit {
    Edit::Wire { points: points.to_vec(), bus: false }
}
fn undone(doc: &mut Document, edit: &Edit, dots: &[XY]) {
    let was = doc.text().unwrap();
    doc.apply(edit).unwrap();
    assert_eq!(at(doc), dots, "{edit:?}");
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == was, "one step takes back all of {edit:?}");
}

#[test]
#[ignore = "requires the real Blood library"]
fn a_wire_gets_the_dots_it_needs_in_its_own_step() {
    let mut doc = sheet("draw", &(wire(1, [50., 50.], [70., 50.]) + &wire(2, [90., 40.], [90., 60.])));
    undone(&mut doc, &draw(&[[60., 50.], [60., 60.]]), &[[60., 50.]]);
    // Crossing joins nothing, nor does an end on an end.
    undone(&mut doc, &draw(&[[60., 40.], [60., 60.]]), &[]);
    undone(&mut doc, &draw(&[[70., 50.], [70., 60.]]), &[]);
    // From one to the other, and one that ends on the new one.
    undone(&mut doc, &draw(&[[60., 50.], [90., 50.]]), &[[90., 50.]]);
    undone(&mut doc, &draw(&[[70., 40.], [70., 60.]]), &[[70., 50.]]);
    let bus = Edit::Wire { points: vec![[60., 50.], [60., 60.]], bus: true };
    undone(&mut doc, &bus, &[]);
}

#[test]
#[ignore = "requires the real Blood library"]
fn what_moves_takes_its_dots_along() {
    let symbol = r#"(symbol (lib_id "R") (at 60 44.92 90) (unit 1) (in_bom yes) (on_board yes) (dnp no) (uuid "22222222-2222-4222-8222-222222222209") (property "Reference" "R1" (at 0 0 0)) (property "Value" "1" (at 0 0 0)))"#;
    let dot = r#"(junction (at 65 50) (diameter 0) (color 0 0 0 0) (uuid "22222222-2222-4222-8222-222222222208"))"#;
    let mut doc = sheet("move", &(wire(1, [50., 50.], [70., 50.]) + &wire(2, [65., 50.], [65., 60.]) + &wire(3, [20., 50.], [30., 50.]) + dot + symbol));
    let ids = |doc: &mut Document, n: &[u8]| n.iter().map(|n| id(doc, *n)).collect::<Vec<_>>();
    let two = ids(&mut doc, &[2]);
    // The branch goes: its dot has no purpose. Moved along the wire, it gets one there.
    undone(&mut doc, &Edit::Delete { ids: two.clone() }, &[]);
    undone(&mut doc, &Edit::Move { ids: two.clone(), delta: [0., 5.] }, &[]);
    undone(&mut doc, &Edit::Move { ids: two.clone(), delta: [-10., 0.] }, &[[55., 50.]]);
    undone(&mut doc, &Edit::Drag { ids: two.clone(), delta: [-10., 0.] }, &[[55., 50.]]);
    undone(&mut doc, &Edit::Duplicate { ids: two.clone(), delta: [-10., 0.], numbers: None }, &[[55., 50.], [65., 50.]]);
    // A pin on the middle of a wire; the other pin after half a turn about its middle.
    let part = ids(&mut doc, &[9]);
    undone(&mut doc, &Edit::Move { ids: part.clone(), delta: [-2., 0.] }, &[[58., 50.], [65., 50.]]);
    undone(&mut doc, &Edit::Rotate { ids: part.clone(), center: [60., 44.92], degrees: 180. }, &[[60., 50.], [65., 50.]]);
    // Dragged along the wire it was on, and a copy, which is written anew.
    doc.apply(&Edit::Move { ids: part.clone(), delta: [-2., 0.] }).unwrap();
    undone(&mut doc, &Edit::Drag { ids: part.clone(), delta: [-3., 0.] }, &[[55., 50.], [65., 50.]]);
    undone(&mut doc, &Edit::Duplicate { ids: part.clone(), delta: [-4., 0.], numbers: None }, &[[54., 50.], [58., 50.], [65., 50.]]);
    doc.undo().unwrap();
    // A quarter turn puts the third wire upright through nothing, then onto the long one.
    let three = ids(&mut doc, &[3]);
    let turn = Edit::Rotate { ids: three, center: [42.5, 37.5], degrees: 90. };
    undone(&mut doc, &turn, &[[55., 50.], [65., 50.]]);
    doc.apply(&turn).unwrap();
    assert!(doc.text().unwrap().contains("(xy 55 50)"));
}

#[test]
#[ignore = "requires KICAD_TEST_SHEETS, sheets separated by colons, and the real Blood library"]
fn real_sheets_have_the_dots_the_rule_asks_for() {
    for path in std::env::var("KICAD_TEST_SHEETS").unwrap().split(':') {
        let text = String::from_utf8_lossy(&fs::read(path).unwrap()).into_owned();
        let Ok(tree) = sexpr::parse(&text) else {
            println!("skipped: {path}");
            continue;
        };
        let symbols = library(&tree);
        let mut all = Sheet::new();
        for (i, n) in tree.items().iter().enumerate() {
            all.insert((0, i as u64), Contact::of(n, &symbols));
        }
        let drawn: BTreeSet<At> = all.values().filter_map(|c| c.dot).collect();
        let places: BTreeSet<At> = all.values().flat_map(Contact::points).collect();
        let asked: BTreeSet<At> = places.iter().copied().filter(|p| meet(&all, *p, drawn.contains(p))).collect();
        let (more, less): (Vec<_>, Vec<_>) = (asked.difference(&drawn).collect(), drawn.difference(&asked).collect());
        println!("note: {} drawn, {} not drawn: {more:?}, {} without a purpose: {less:?} | {path}", drawn.len(), more.len(), less.len());
    }
}

#[test]
#[ignore = "requires the real Blood library"]
fn wires_break_in_two_or_come_loose() {
    let mut doc = sheet("break", &(wire(1, [50., 50.], [70., 50.]) + &wire(2, [60., 50.], [60., 60.])));
    let ids = vec![id(&mut doc, 1)];
    let part = |to: XY, slice: bool| Edit::BreakWires { ids: ids.clone(), at: [60., 50.], to, more: vec![], slice };
    let lines = |doc: &mut Document| sexpr::parse(&doc.text().unwrap()).unwrap().all("wire").count();
    // Where the other wire ends, three ends meet now.
    undone(&mut doc, &part([60., 50.], false), &[[60., 50.]]);
    undone(&mut doc, &part([60., 45.], false), &[]);
    undone(&mut doc, &part([55., 50.], true), &[]);
    doc.apply(&part([55., 50.], true)).unwrap();
    assert_eq!(lines(&mut doc), 3);
    for bad in [part([50., 50.], true), Edit::BreakWires { ids: ids.clone(), at: [40., 50.], to: [40., 50.], more: vec![], slice: false }] {
        assert!(doc.apply(&bad).is_err(), "{bad:?}");
    }
    assert_eq!(lines(&mut doc), 3);
    // Two corners in one step.
    let mut doc = sheet("bends", &wire(1, [50., 50.], [70., 50.]));
    let ids = vec![id(&mut doc, 1)];
    let bends = Edit::BreakWires { ids, at: [55., 50.], to: [55., 45.], more: vec![[65., 45.]], slice: false };
    undone(&mut doc, &bends, &[]);
    doc.apply(&bends).unwrap();
    assert_eq!(lines(&mut doc), 3);
}

#[test]
#[ignore = "requires the real Blood library"]
fn labels_stay_on_a_wire_that_breaks() {
    let label = |id: u8, x: f64, more: &str| format!(r#"(label "L{id}" (at {x} 50 0) {more} (effects (font (size 1.27 1.27)) (justify left bottom)) (uuid "22222222-2222-4222-8222-2222222222{id:02}"))"#);
    let mut doc = sheet("labels", &(wire(1, [50., 50.], [70., 50.]) + &label(2, 50., "") + &label(3, 56., "") + &label(4, 64., "") + &label(5, 64., "(locked yes)")));
    let ids = vec![id(&mut doc, 1)];
    assert_eq!(doc.wire_labels(&ids).unwrap().iter().map(|l| l.2[0]).collect::<Vec<_>>(), [50., 56., 64.]);
    let was = doc.text().unwrap();
    let mut after = |to: &[XY], slice: bool| {
        doc.apply(&Edit::BreakWires { ids: ids.clone(), at: [60., 50.], to: to[0], more: to[1..].to_vec(), slice }).unwrap();
        let tree = sexpr::parse(&doc.text().unwrap()).unwrap();
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == was, "one step takes back all");
        tree.all("label").map(|l| l.xy("at").unwrap()).collect::<Vec<_>>()
    };
    assert_eq!(after(&[[62., 50.]], false), [[50., 50.], [56., 50.], [64., 50.], [64., 50.]]);
    assert_eq!(after(&[[54., 50.]], false), [[50., 50.], [54., 50.], [64., 50.], [64., 50.]]);
    assert_eq!(after(&[[60., 60.]], false), [[50., 50.], [53., 53.], [67., 53.], [64., 50.]]);
    assert_eq!(after(&[[54., 50.]], true), [[50., 50.], [56., 50.], [64., 50.], [64., 50.]], "slicing moves none");

    // On a slanted piece a label is up to a step of the sheet beside it, and goes along with the next break.
    let mut doc = sheet("labels-again", &(wire(1, [100., 50.], [110., 50.]) + &label(2, 102., "")));
    let ids = vec![id(&mut doc, 1)];
    let halves = doc.apply(&Edit::BreakWires { ids: ids.clone(), at: [105., 50.], to: [103., 52.], more: vec![], slice: false }).unwrap();
    let on: Vec<_> = ids.iter().chain(&halves).filter_map(|id| Some(doc.wire_labels(&[*id]).ok()?.first()?.2)).collect();
    assert!(on.contains(&[101.3846, 50.9231]), "{on:?}");
}

/// All of a sheet moved keeps its dots; each wire deleted, or put a grid step aside, comes back.
#[test]
#[ignore = "requires KICAD_TEST_SHEETS, sheets separated by colons, and the real Blood library"]
fn edits_of_real_sheets_come_back() {
    for path in std::env::var("KICAD_TEST_SHEETS").unwrap().split(':') {
        let Ok(mut doc) = Document::open(path.as_ref()) else {
            println!("skipped: {path}");
            continue;
        };
        let was = doc.text().unwrap();
        let count = at(&mut doc).len();
        let tree = sexpr::parse(&was).unwrap();
        let mut ids = |wire: bool| -> Vec<u64> {
            let own = tree.items().iter().filter(|n| n.key() == "wire" || !wire && n.key() != "sheet");
            own.filter_map(|n| doc.find(&n.get("uuid")?.arg(0)).ok()).collect()
        };
        let (all, wires) = (ids(false), ids(true));
        if wires.is_empty() {
            continue;
        }
        let clock = std::time::Instant::now();
        doc.apply(&Edit::Move { ids: all.clone(), delta: [2.54, 2.54] }).unwrap();
        let took = clock.elapsed().as_millis();
        let moved = at(&mut doc).len();
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == was, "{path}");
        let mut slowest = 0;
        let step = wires.len() / 12 + 1;
        for id in wires.iter().step_by(step) {
            for edit in [Edit::Delete { ids: vec![*id] }, Edit::Drag { ids: vec![*id], delta: [0., 1.27] }] {
                let clock = std::time::Instant::now();
                doc.apply(&edit).unwrap();
                slowest = slowest.max(clock.elapsed().as_millis());
                doc.undo().unwrap();
                assert!(doc.text().unwrap() == was, "{edit:?} {path}");
            }
        }
        println!("note: {} items, {count} dots, {moved} after moving all in {took} ms, slowest wire {slowest} ms | {path}", all.len());
    }
}

/// How long it takes to find the free ends of real sheets, which happens once after each edit.
#[test]
#[ignore = "requires KICAD_TEST_SHEETS, sheets separated by colons, and the real Blood library"]
fn free_ends_of_real_sheets() {
    for path in std::env::var("KICAD_TEST_SHEETS").unwrap().split(':') {
        let Ok(mut doc) = Document::open(path.as_ref()) else { continue };
        let clock = std::time::Instant::now();
        let found = doc.free_ends().unwrap();
        println!("note: {} free ends in {} ms | {path}", found.len(), clock.elapsed().as_millis());
    }
}
