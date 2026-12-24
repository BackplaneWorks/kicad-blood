use super::{changed, definition_filed, outdated};
use crate::{editors::{sexpr::parse, tools::Edit}, engine::Document};

const PLACED: &str = r##"(symbol (lib_id "A:R") (lib_name "R_1") (at 1 2 90) (unit 1) (uuid "u")
    (property "Reference" "R7" (at 0 0 0)) (property "Value" "10k") (property "Footprint" "S:0402") (property "Note" "mine")
    (property "Description" "old") (pin "1" (uuid "p1")) (pin "3" (uuid "p3")) (instances (project "p")))"##;

#[test]
fn what_the_person_gave_it_stays() {
    let def = parse(
        r#"(symbol "B:C" (property "Reference" "C") (property "Value" "C") (property "Footprint" "") (property "Description" "new")
            (property "ki_keywords" "cap") (property "Maker" "M") (symbol "C_0_1") (symbol "C_1_1" (pin passive line (number "1")) (pin passive line (number "2"))))"#,
    )
    .unwrap();
    let out = changed(&parse(PLACED).unwrap(), &def, "B:C", false).unwrap();
    let fields: Vec<_> = out.all("property").map(|p| format!("{}={}", p.arg(0), p.arg(1))).collect();
    assert_eq!(fields, ["Reference=R7", "Value=10k", "Footprint=S:0402", "Note=mine", "Description=new", "Maker=M"]);
    assert_eq!(out.get("lib_id").unwrap().arg(0), "B:C");
    assert!(out.get("lib_name").is_none());
    let pins: Vec<_> = out.all("pin").map(|p| (p.arg(0), p.get("uuid").unwrap().arg(0) == "p1")).collect();
    assert_eq!(pins, [("1".into(), true), ("2".into(), false)]);
    assert_eq!(out.items().last().unwrap().key(), "instances");
}

#[test]
fn a_part_does_not_become_power_or_lose_its_unit() {
    let power = parse(r#"(symbol "power:X" (power) (property "Reference" "\#PWR") (property "Value" "X") (symbol "X_1_1"))"#).unwrap();
    assert!(changed(&parse(PLACED).unwrap(), &power, "power:X", false).unwrap_err().contains("is a power symbol"));
    let one = parse(r#"(symbol "B:C" (symbol "C_1_1"))"#).unwrap();
    let second = parse(&PLACED.replace("(unit 1)", "(unit 2)")).unwrap();
    assert_eq!(changed(&second, &one, "B:C", false).unwrap_err(), "R7 is unit 2, and B:C has only 1");
}

#[test]
fn a_definition_is_laid_out_two_deep() {
    let text = definition_filed(&parse(r#"(symbol "A:R" (power global) (symbol "R_1_1" (x 1)))"#).unwrap());
    assert_eq!(text, "(symbol \"A:R\"\n\t\t\t(power global)\n\t\t\t(symbol \"R_1_1\"\n\t\t\t\t(x 1)\n\t\t\t)\n\t\t)");
}

/// KICAD_TEST_CHANGE is `sheet.kicad_sch|UUID|library:symbol|project|copy`. Changes and saves it.
#[test]
#[ignore = "requires KICAD_TEST_CHANGE and the real Blood library"]
fn change_and_undo() {
    let case = std::env::var("KICAD_TEST_CHANGE").unwrap();
    let [file, uuid, lib, project, copy]: [&str; 5] = case.split('|').collect::<Vec<_>>().try_into().unwrap();
    let before = std::fs::read(file).unwrap();
    let mut doc = Document::open(file.as_ref()).unwrap();
    doc.show_copy(project, copy).unwrap();
    let id = doc.find(uuid).unwrap();
    let edit = Edit::ChangeSymbol { ids: vec![id], lib_id: lib.into() };
    doc.apply(&edit).unwrap();
    assert!(doc.apply(&edit).unwrap_err().contains("Already"));
    doc.undo().unwrap();
    doc.save().unwrap();
    assert!(std::fs::read(file).unwrap() == before, "undo differs");
    doc.apply(&edit).unwrap();
    doc.save().unwrap();
}

#[test]
fn an_update_keeps_every_text() {
    let def = parse(r#"(symbol "A:R" (property "Footprint" "S:0603") (property "Value" "R") (property "Maker" "M") (symbol "R_1_1" (pin a b (number "9"))))"#).unwrap();
    let out = changed(&parse(PLACED).unwrap(), &def, "A:R", true).unwrap();
    let fields: Vec<_> = out.all("property").map(|p| format!("{}={}", p.arg(0), p.arg(1))).collect();
    assert_eq!(fields, ["Reference=R7", "Value=10k", "Footprint=S:0402", "Note=mine", "Description=old", "Maker=M"]);
    assert_eq!(out.all("pin").map(|p| p.arg(0)).collect::<Vec<_>>(), ["9"]);
}

#[test]
fn only_another_drawing_or_pin_is_out_of_date() {
    let sheet = |def: &str| parse(&format!(r#"(kicad_sch (lib_symbols {def}) (symbol (lib_id "A:R")))"#)).unwrap();
    let theirs = |def: &str| [("A:R".to_owned(), Ok(parse(def).unwrap()))].into();
    let now = r#"(symbol "A:R" (property "Value" "x") (symbol "R_0_1") (symbol "R_1_1" (circle (center 0 0.50)) (pin a b (at 1 2) hide (number "1" (id 2)))))"#;
    let same = r#"(symbol "A:R" (in_bom yes) (symbol "R_1_1" (pin a b (at 1.0 2) (hide yes) (number "1")) (circle (center 0 0.5))))"#;
    assert!(outdated(&sheet(now), &theirs(same)).is_empty());
    assert_eq!(outdated(&sheet(now), &theirs(&same.replace("1.0 2", "1 3"))).len(), 1);
    assert_eq!(outdated(&sheet(now), &theirs(&same.replace("(hide yes)", ""))).len(), 1);
    assert!(outdated(&sheet(now), &[("A:R".to_owned(), Err("no library".to_owned()))].into()).is_empty());
}

/// Prints which symbols of the sheets in KICAD_TEST_SHEETS (with commas) differ from the library.
#[test]
#[ignore = "requires KICAD_TEST_SHEETS and KiCad's libraries"]
fn outdated_in_real_sheets() {
    for file in std::env::var("KICAD_TEST_SHEETS").unwrap().split(',') {
        let tree = parse(&std::fs::read_to_string(file).unwrap()).unwrap();
        let ids = super::used(&tree);
        let library = super::placement::library_symbols(std::path::Path::new(file).parent().unwrap(), ids.iter().map(String::as_str));
        let missing: Vec<_> = library.iter().filter(|l| l.1.is_err()).map(|l| l.0).collect();
        println!("SHEET {file}: {} symbols, outdated {:?}, not in a library {missing:?}", ids.len(), outdated(&tree, &library));
    }
}
