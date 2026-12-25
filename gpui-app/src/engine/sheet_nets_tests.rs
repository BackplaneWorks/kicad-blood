use super::{Project, members, only_this_copy};
use crate::{editors::{schematic_hierarchy::HierarchyTree, sexpr::parse}, engine::Document};
use std::{collections::HashMap, path::PathBuf};

#[test]
fn a_symbol_is_left_with_its_reference_in_one_copy() {
    let mut tree = parse(
        r#"(kicad_sch (symbol (property "Reference" "R1") (instances (project "p" (path "/r/a" (reference "R1") (unit 1)) (path "/r/b" (reference "R2") (unit 1))))))"#,
    )
    .unwrap();
    only_this_copy(&mut tree, "p", Some("/r/b"));
    assert_eq!(tree.compact(), r#"(kicad_sch (symbol (property "Reference" "R2")))"#);
}

#[test]
fn a_label_that_leads_to_no_part_has_the_projects_name() {
    let netlist = parse(
        r#"(export (components (comp (ref "R1") (sheetpath (names "/Power/") (tstamps "/aa/"))))
            (nets (net (code "1") (name "/CK")) (net (code "2") (name "/Power/CK")) (net (code "3") (name "GND"))))"#,
    )
    .unwrap();
    let meant = |here: &str, name: &str| Project::new(&netlist, &parse("(kicad_sch)").unwrap(), Some(here)).meant(name);
    assert_eq!(meant("/root", "CK").as_deref(), Some("/CK"));
    assert_eq!(meant("/root/aa", "CK").as_deref(), Some("/Power/CK"));
    assert_eq!(meant("/root/aa", "GND").as_deref(), Some("GND"));
    assert_eq!(meant("/root", "USB{D_P D_N}"), None);
}

#[test]
fn a_bus_has_its_nets() {
    let aliases = HashMap::from([
        ("I2C".to_owned(), vec!["SCL".to_owned(), "SDA".to_owned()]),
        ("PCIe".to_owned(), vec!["TX0+".to_owned(), "~{RST}".to_owned(), "~{CLKREQ}".to_owned()]),
    ]);
    let of = |bus: &str| members(bus, &aliases).join(" ");
    assert_eq!(of("D1_[0..2]"), "D1_0 D1_1 D1_2");
    assert_eq!(of("D[2..1]"), "D1 D2");
    assert_eq!(of("{CK D[0..1]}"), "CK D0 D1");
    assert_eq!(of("USB{DP DM}"), "USB.DP USB.DM");
    assert_eq!(of("{I2C INT}"), "SCL SDA INT");
    assert_eq!(of("PCIe_{C1x1}{PCIe}"), "PCIe_{C1x1}.TX0+ PCIe_{C1x1}.~{RST} PCIe_{C1x1}.~{CLKREQ}");
    assert_eq!(of("PCIe_{C1x1}{~{RST},~{CLKREQ}}"), "PCIe_{C1x1}.~{RST} PCIe_{C1x1}.~{CLKREQ}");
    assert_eq!(members(r#"{"CLK REQ" EN}"#, &aliases), ["CLK REQ", "EN"]);
    assert_eq!(members(r#"{A\ B,C}"#, &aliases), ["A B", "C"]);
    assert_eq!(of("D_{[1..2]}"), "D_{1} D_{2}");
    assert_eq!(of("{A {B C}}"), "");
    assert_eq!(of("I2C_{SYS}{I2C}"), "I2C_{SYS}.SCL I2C_{SYS}.SDA");
    assert_eq!(of("{SCL ~{RST}}"), "SCL ~{RST}");
    assert_eq!(of("PCIe_{C1x1}.~{CLKREQ}"), "");
    assert_eq!(of("~{RESET}"), "");
    assert_eq!(of("${NET}"), "");
    assert_eq!(of("D[0..4000000000]"), "");
}

#[test]
fn a_net_in_a_bus_may_have_the_name_of_the_sheet_it_goes_into() {
    let netlist = parse(r#"(export (nets (net (name "/ADC/IN1")) (net (name "/A/X")) (net (name "/B/X"))))"#).unwrap();
    let tree = parse(
        r#"(kicad_sch (sheet (property "Sheetname" "ADC") (pin "IN[1..2]" input))
            (sheet (property "Sheetname" "A") (pin "{X}" input)) (sheet (property "Sheetname" "B") (pin "{X}" input)))"#,
    )
    .unwrap();
    let project = Project::new(&netlist, &tree, Some("/root"));
    assert_eq!(project.meant("IN1").as_deref(), Some("/ADC/IN1"));
    assert_eq!(project.meant("IN2"), None);
    assert_eq!(project.meant("X"), None);
}

/// The net of every item of every copy of every sheet of KICAD_TEST_ROOT, with where it is, for a
/// comparison with KiCad.
#[test]
#[ignore = "requires KICAD_TEST_ROOT and the real Blood library"]
fn nets_of_each_copy() {
    let root = PathBuf::from(std::env::var_os("KICAD_TEST_ROOT").unwrap());
    let project = root.file_stem().unwrap().to_string_lossy().into_owned();
    let tree = HierarchyTree::from_root(&root).unwrap();
    for node in &tree.nodes {
        let mut doc = Document::open(&node.file).unwrap();
        let here = tree.kicad_instance_path(node);
        doc.show_copy(&project, &here).unwrap();
        let mut ids: Vec<u64> = doc.scene().unwrap().items().iter().map(|i| i.id).collect();
        ids.sort_unstable();
        ids.dedup();
        for id in ids {
            let kind = doc.kind(id).unwrap().0;
            if !matches!(kind.as_str(), "wire" | "label") {
                continue;
            }
            let net = doc.properties(id).unwrap().into_iter().find(|p| p.0 == "Net").unwrap().1;
            if !net.is_empty() {
                assert!(doc.net_items(&net).unwrap().contains(&id));
            }
            println!("NET\t{here}\t{kind}\t{}\t{net}", doc.uuid(id).unwrap());
        }
    }
}
