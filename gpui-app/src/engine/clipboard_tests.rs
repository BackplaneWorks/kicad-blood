use super::*;
use crate::editors::schematic_hierarchy::HierarchyTree;
use crate::engine::{Document, Edit};
use std::path::PathBuf;

const BOARD: &str = r#"(kicad_pcb (version 20240108) (generator "pcbnew") (layers (0 "F.Cu" signal))
  (net 0 "") (net 3 "GND")
  (footprint "L:P" (version 1) (layer "F.Cu") (uuid "a") (pad "1" smd rect (at 0 0) (net 3 "GND") (uuid "b")) (pad "2" smd rect (at 1 0) (net 0 "") (uuid "c")))
  (segment (start 0 0) (end 1 0) (width 0.2) (layer "F.Cu") (net 3) (uuid "d"))
  (group "" (uuid "e") (members "a" "d" "gone")))"#;

#[test]
fn numbered_nets_become_names() {
    let clip = Clip::parse(BOARD).unwrap();
    assert!(clip.board && clip.items.len() == 3);
    let nets: Vec<_> = clip.items[0].all("pad").map(|p| p.get("net").map(|n| n.compact())).collect();
    assert_eq!(nets, [Some(r#"(net "GND")"#.into()), None]);
    assert_eq!(clip.items[1].get("net").unwrap().compact(), r#"(net "GND")"#);
}

#[test]
fn a_group_keeps_the_members_that_came_with_it() {
    let mut items = Clip::parse(BOARD).unwrap().items;
    renew(&mut items);
    let id = |i: usize| items[i].get("uuid").unwrap().arg(0);
    let members = items[2].get("members").unwrap();
    assert_eq!((members.items().len(), members.arg(0), members.arg(1)), (3, id(0), id(1)));
    assert!(id(0) != "a" && id(0).len() == 36);
}

#[test]
fn a_taken_number_gives_the_first_free_one() {
    let used = ["R1", "R2", "R4", "#PWR001"].map(String::from).into();
    let now = |name: &str| numbered(name, &used);
    assert_eq!([now("R1"), now("R9"), now("R?"), now("#PWR001"), now("TP")], ["R3", "R9", "R?", "#PWR002", "TP"]);
}

#[test]
fn a_footprint_goes_between_old_and_new_boards() {
    for (old, new) in [("(at 1.5 -2 90)", "(translate 1.5 -2) (rotate 90)"), ("(at 1 2)", "(translate 1 2) (rotate 0)")] {
        let [old, new] = [old.to_owned(), format!("(transform {new} (scale 1 1))")].map(|p| sexpr::parse(&format!("(footprint \"L:P\" {p} (attr smd))")).unwrap());
        for (from, to, newer) in [(&old, &new, true), (&new, &old, false), (&new, &new, true), (&old, &old, false)] {
            let mut n = from.clone();
            placed_as(&mut n, newer).unwrap();
            assert_eq!(n.compact(), to.compact());
        }
    }
    let mut scaled = sexpr::parse("(footprint \"L:P\" (transform (translate 1 2) (scale 2 1)))").unwrap();
    assert!(placed_as(&mut scaled, false).is_err());
}

#[test]
fn a_definition_takes_its_drawings_along_to_another_name() {
    let def = sexpr::parse(r#"(symbol "Device:C_Small" (symbol "C_Small_0_1") (symbol "C_Small_1_1"))"#).unwrap();
    assert_eq!(renamed(&def, "C_Small_1").compact(), r#"(symbol "C_Small_1" (symbol "C_Small_1_0_1") (symbol "C_Small_1_1_1"))"#);
}

#[test]
fn other_text_is_refused() {
    for text in ["", "hello", "(hello", "(a) (b)", "(kicad_pcb (version 1))"] {
        assert!(Clip::parse(text).unwrap_err().starts_with("There is nothing"), "{text}");
    }
    assert_eq!(Clip::parse(r#"(lib_symbols) (sheet (uuid "a"))"#).unwrap_err(), "Sheets cannot be pasted yet");
}

fn top(doc: &mut Document) -> Vec<u64> {
    let mut ids: Vec<u64> = doc.scene().unwrap().items().iter().map(|i| i.id).collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}
/// A part of the board is cut and put back in its place, for a comparison with KiCad's own check
/// of the board as it was. Then it is pasted once more beside the board.
#[test]
#[ignore = "requires KICAD_TEST_BOARD, KICAD_TEST_OUT and the real Blood library"]
fn cut_and_pasted_copper_is_as_before() {
    let mut doc = Document::open(&PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap())).unwrap();
    let before = doc.text().unwrap();
    let mut ids = top(&mut doc);
    ids.retain(|&id| doc.kind(id).is_ok_and(|k| ["footprint", "track", "via", "text"].contains(&k.0.as_str())));
    let ids: Vec<u64> = ids.into_iter().step_by(3).collect();
    let text = doc.copy_out(&ids, [10., 20.]).unwrap();
    let now = std::time::Instant::now();
    let seen = glimpse(&text, true).unwrap();
    eprintln!("result: {} of {} bytes, {} shapes drawn in {:?}", ids.len(), text.len(), seen.shapes.len(), now.elapsed());
    doc.apply(&Edit::Delete { ids: ids.clone() }).unwrap();
    let put = |to| Edit::Paste { text: text.clone(), from: [0., 0.], to, taken: None };
    let made = doc.apply(&put([10., 20.])).unwrap();
    assert_eq!(made.len(), ids.len());
    let out = PathBuf::from(std::env::var_os("KICAD_TEST_OUT").unwrap());
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("pasted.kicad_pcb"), doc.text().unwrap()).unwrap();
    let linked = |doc: &mut Document| doc.text().unwrap().matches("(sheetfile ").count();
    let links = linked(&mut doc);
    assert_eq!(links, before.matches("(sheetfile ").count());
    assert_eq!(doc.apply(&put([510., 20.])).unwrap().len(), ids.len());
    assert_eq!(linked(&mut doc), links, "a second copy is no part of the schematic");
    (0..3).for_each(|_| doc.undo().unwrap());
    assert!(doc.text().unwrap() == before, "undo leaves the board as it was");
}

/// On every sheet of the schematic KICAD_TEST_ROOT, which is written: all is cut and put back, so
/// that KiCad's netlist stays, or with KICAD_TEST_TWICE pasted a second time beside it.
#[test]
#[ignore = "requires KICAD_TEST_ROOT and the real Blood library"]
fn cut_and_pasted_sheets_are_as_before() {
    let root = PathBuf::from(std::env::var_os("KICAD_TEST_ROOT").unwrap());
    let twice = std::env::var_os("KICAD_TEST_TWICE").is_some();
    let project = root.file_stem().unwrap().to_string_lossy().into_owned();
    let tree = HierarchyTree::from_root(&root).unwrap();
    for file in tree.unique_files() {
        let nodes = tree.find_by_file(&file);
        if nodes.len() > 1 && !twice {
            continue;
        }
        let read = |f: &PathBuf| sexpr::parse(&std::fs::read_to_string(f).unwrap()).unwrap();
        let mut taken: Vec<String> = tree.unique_files().iter().filter(|f| **f != file).flat_map(|f| references(&read(f))).collect();
        taken.sort();
        let mut doc = Document::open(&file).unwrap();
        doc.show_copy(&project, &tree.kicad_instance_path(nodes[0])).unwrap();
        let before = doc.text().unwrap();
        let mut ids = top(&mut doc);
        ids.retain(|&id| doc.uuid(id).is_ok() && doc.kind(id).is_ok_and(|k| k.0 != "sheet"));
        let text = doc.copy_out(&ids, [0.; 2]).unwrap();
        let seen = glimpse(&text, false).unwrap();
        if !twice {
            doc.apply(&Edit::Delete { ids: ids.clone() }).unwrap();
        }
        let to = if twice { [1270., 0.] } else { [0.; 2] };
        let made = doc.apply(&Edit::Paste { text, from: [0.; 2], to, taken: Some(taken) }).unwrap();
        eprintln!("result: {}: {} items, {} shapes, {} copies", file.display(), made.len(), seen.shapes.len(), nodes.len());
        assert_eq!(made.len(), ids.len());
        let after = doc.text().unwrap();
        (0..if twice { 1 } else { 2 }).for_each(|_| doc.undo().unwrap());
        assert!(doc.text().unwrap() == before, "undo leaves the sheet as it was");
        (0..if twice { 1 } else { 2 }).for_each(|_| doc.redo().unwrap());
        assert!(doc.text().unwrap() == after);
        doc.save().unwrap();
    }
}
