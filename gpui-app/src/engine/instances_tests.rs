use crate::engine::{Document, Edit};
use std::{collections::HashMap, path::PathBuf};
use crate::{canvas::Shape, editors::schematic_hierarchy::HierarchyTree};

/// Every copy of every sheet of the schematic KICAD_TEST_ROOT, which may be written, as lines of
/// `sheet uuid reference` for a comparison with KiCad's netlist. Then KICAD_TEST_RENAME
/// (`old new`) is renamed in the one copy that has it, undone, done again and saved.
#[test]
#[ignore = "requires KICAD_TEST_ROOT and the real Blood library"]
fn references_of_each_copy() {
    let root = PathBuf::from(std::env::var_os("KICAD_TEST_ROOT").unwrap());
    let rename = std::env::var("KICAD_TEST_RENAME").unwrap_or_default();
    let mut rename = rename.split_once(' ');
    let project = root.file_stem().unwrap().to_string_lossy().into_owned();
    let tree = HierarchyTree::from_root(&root).unwrap();
    for node in &tree.nodes {
        let mut doc = Document::open(&node.file).unwrap();
        let here = tree.kicad_instance_path(node);
        let now = std::time::Instant::now();
        assert!(doc.show_copy(&project, &here).unwrap());
        let took = now.elapsed();
        assert!(!doc.show_copy(&project, &here).unwrap());
        let scene = doc.scene().unwrap();
        let mut drawn: HashMap<u64, Vec<String>> = HashMap::new();
        for item in scene.items() {
            if let Shape::Strokes(.., text) = &item.shape {
                drawn.entry(item.id).or_default().push(text.clone());
            }
        }
        let mut ids: Vec<u64> = scene.items().iter().map(|i| i.id).collect();
        ids.sort_unstable();
        ids.dedup();
        ids.retain(|&id| doc.kind(id).is_ok_and(|k| k.0 == "symbol"));
        eprintln!("{} {here}: {} symbols, {took:?}", node.file.display(), ids.len());
        for &id in &ids {
            let named = doc.properties(id).unwrap().into_iter().find(|p| p.0 == "Reference").unwrap().1;
            if named.starts_with('#') {
                continue;
            }
            let seen = drawn.get(&id).is_some_and(|all| all.iter().any(|t| t.starts_with(&named)));
            println!("REF {here} {} {named} {}", doc.uuid(id).unwrap(), if seen { "drawn" } else { "hidden" });
        }
        let Some((old, new)) = rename else { continue };
        let Ok(id) = doc.find(old) else { continue };
        let before = doc.text().unwrap();
        doc.apply(&Edit::SetProperty { id, key: "Reference".into(), value: new.into() }).unwrap();
        assert_eq!(doc.find(new).unwrap(), id);
        assert!(doc.find(old).is_err());
        let after = doc.text().unwrap();
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == before, "undo leaves the file as it was");
        assert_eq!(doc.find(old).unwrap(), id);
        doc.redo().unwrap();
        assert!(doc.text().unwrap() == after);
        doc.save().unwrap();
        println!("RENAMED {here} {}", doc.uuid(id).unwrap());
        rename = None;
    }
    assert!(rename.is_none(), "{rename:?} was not found");
}

/// The first symbol on a sheet that KICAD_TEST_ROOT uses has the place of that sheet, not of its file.
#[test]
#[ignore = "requires KICAD_TEST_ROOT and the real Blood library"]
fn the_first_symbol_of_a_sheet() {
    let root = PathBuf::from(std::env::var_os("KICAD_TEST_ROOT").unwrap());
    let project = root.file_stem().unwrap().to_string_lossy().into_owned();
    let tree = HierarchyTree::from_root(&root).unwrap();
    let node = tree.nodes.iter().find(|n| n.instance_path != "/").unwrap();
    let mut doc = Document::open(&node.file).unwrap();
    doc.show_copy(&project, &tree.kicad_instance_path(node)).unwrap();
    let id = doc.apply(&Edit::PlaceSymbol { lib_id: "Device:R".into(), at: [50.8, 50.8], angle: 0., numbers: None, part: Default::default() }).unwrap()[0];
    doc.apply(&Edit::SetProperty { id, key: "Reference".into(), value: "R5".into() }).unwrap();
    doc.save().unwrap();
}
