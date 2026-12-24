use super::{HierarchyTree, Place, on_sheet, part, ranked};
use crate::editors::sexpr;

#[test]
fn the_part_of_that_name_comes_before_longer_ones() {
    let rows = ["C1   10u   R1_0402", "R1   10k", "R10   1k", "VR1   LDO", "X9   abc"].map(String::from);
    assert_eq!(ranked(&rows, " r1"), ["R1   10k", "R10   1k", "VR1   LDO", "C1   10u   R1_0402"]);
    assert_eq!(ranked(&rows, "10K"), ["R1   10k"]);
    assert_eq!(ranked(&rows, "").len(), 5);
}

#[test]
fn a_part_is_found_by_its_fields_but_not_by_links() {
    let fields = [("Reference", "R?"), ("Value", "10k"), ("Footprint", "Resistor_SMD:R_0402"), ("Datasheet", "https://x.y"), ("MPN", "RC-1"), ("Alt", "10k"), ("Sim.Pins", "1=+"), ("Note", "~")];
    assert_eq!(part("R7", "Power", fields.map(|(k, v)| (k.into(), v.into()))), "R7   10k   Power   R_0402   RC-1");
}

#[test]
fn each_copy_of_a_sheet_has_its_own_references_and_one_row_for_a_name() {
    let dir = tempfile::tempdir().unwrap();
    let sheet = |name: &str, id: &str| format!(r#"(sheet (uuid "{id}") (property "Sheetname" "{name}") (property "Sheetfile" "a.kicad_sch") (instances (project "top" (path "/r" (page "{}")))))"#, &id[1..]);
    std::fs::write(dir.path().join("top.kicad_sch"), format!(r#"(kicad_sch (uuid "r") {} {})"#, sheet("One", "s2"), sheet("Two", "s3"))).unwrap();
    let child = r#"(kicad_sch (uuid "c")
        (label "D{slash}C" (uuid "l1")) (label "D{slash}C" (uuid "l2"))
        (symbol (uuid "p") (property "Reference" "R1") (property "Value" "1k")
            (instances (project "top" (path "/r/s2" (reference "R1")) (path "/r/s3" (reference "R2"))))))"#;
    std::fs::write(dir.path().join("a.kicad_sch"), child).unwrap();
    let tree = HierarchyTree::from_root(&dir.path().join("top.kicad_sch")).unwrap();
    let mut out = vec![];
    for node in &tree.nodes {
        let text = std::fs::read_to_string(&node.file).unwrap();
        on_sheet(&tree, node, &sexpr::parse(&text).unwrap(), &mut out);
    }
    let rows: Vec<_> = out.iter().map(|h| h.row.as_str()).collect();
    assert_eq!(rows, ["One   sheet   top", "Two   sheet   top", "D/C   label   One", "R1   1k   One", "D/C   label   Two", "R2   1k   Two"]);
    let Place::Items(Some((_, copy)), uuids) = &out[4].place else { panic!() };
    assert_eq!((copy.as_str(), uuids.len()), ("/s3", 2));
}
