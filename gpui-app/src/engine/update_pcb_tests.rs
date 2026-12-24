//! Real boards brought up to their schematics. KiCad's own parity check judges what is written.
use super::*;
use crate::editors::sexpr::parse;

#[test]
fn a_part_takes_over_what_its_symbol_says() {
    let netlist = parse(
        r#"(export (components (comp (ref "R7") (value "10k") (footprint "R:R_0402") (datasheet "") (description "Resistor")
            (property (name "dnp")) (property (name "Sheetname") (value "/")) (property (name "Sheetfile") (value "/p/sub/a.kicad_sch"))
            (fields (field (name "MPN") "ABC") (field (name "Footprint") "R:R_0402") (field (name "Datasheet"))) (sheetpath (names "/A/") (tstamps "/s")) (tstamps "/s/u")))
          (nets (net (name "N2") (node (ref "R7") (pin "1") (pinfunction "A_1") (pintype "passive")))))"#,
    )
    .unwrap();
    let (parts, nodes) = read_netlist(&netlist, Path::new("/p")).unwrap();
    let mut fp = parse(
        r#"(footprint "R:R_0402" (layer "B.Cu") (property "Reference" "R1") (property "Value" "10k") (path "/s/u") (attr smd)
            (pad "1" smd rect (net "N1")) (pad "2" smd rect (net "N3") (pintype "passive")) (pad "" np_thru_hole circle))"#,
    )
    .unwrap();
    let mut moved = vec![];
    let told = bring_up(&mut fp, &parts[0], &nodes, &mut |a, b| moved.push((a.to_owned(), b.to_owned())));
    assert_eq!(moved, [("N1".into(), "N2".into()), ("N3".into(), String::new())]);
    assert_eq!(said(&fp, "Reference"), "R7");
    assert_eq!(word(&fp, "sheetfile"), "sub/a.kicad_sch");
    assert!(has(&fp, "dnp") && has(&fp, "smd"));
    // A new field on the back reads from the back. KiCad wants the empty ones too.
    let mpn = property(&fp, "MPN").unwrap();
    assert_eq!((word(mpn, "layer").as_str(), mpn.at(&["effects", "justify"]).is_some()), ("B.Fab", true));
    assert_eq!(property(&fp, "Datasheet").unwrap().arg(1), "");
    let pads: Vec<_> = fp.all("pad").map(|p| word(p, "net")).collect();
    assert_eq!(pads, ["N2", "", ""]);
    assert!(told.iter().any(|t| t == "pad 1 N1 → N2"), "{told:?}");
    assert!(bring_up(&mut fp, &parts[0], &nodes, &mut |_, _| {}).is_empty());
}

#[test]
fn a_symbol_is_linked_by_its_sheet_and_every_unit() {
    let linked = |stamps: &str| {
        let netlist = format!(r#"(export (components (comp (ref "U1") {stamps})) (nets))"#);
        read_netlist(&parse(&netlist).unwrap(), Path::new("/p")).unwrap().0.remove(0).units
    };
    assert_eq!(linked(r#"(sheetpath (names "/A/") (tstamps "/s/")) (tstamps "u" "v")"#), ["/s/u", "/s/v"]);
    assert_eq!(linked(r#"(sheetpath (names "/") (tstamps "/")) (tstamps "u")"#), ["/u"]);
    assert_eq!(linked(r#"(sheetpath (names "/A/") (tstamps "/s/u")) (tstamps "/s/u")"#), ["/s/u"]);
}

fn real() -> (PathBuf, Document) {
    let board = PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap());
    (board.with_extension("kicad_sch"), Document::open(&board).unwrap())
}

#[test]
#[ignore = "requires KICAD_TEST_BOARD beside its whole schematic, and the real Blood library"]
fn a_board_that_matches_needs_nothing() {
    let (root, mut doc) = real();
    let began = std::time::Instant::now();
    let plan = doc.plan_update(&root, UpdateOptions { replace: true, ..Default::default() }).unwrap();
    println!("note: {} changes in {:?}", plan.lines.len(), began.elapsed());
    for l in plan.lines.iter().take(6) {
        println!("note: {l:?}");
    }
    for w in plan.warnings.iter().take(6) {
        println!("note: {w}");
    }
    assert!(plan.lines.is_empty());
    // The same with any sheet of the project on screen.
    for sheet in fs::read_dir(root.parent().unwrap()).unwrap().map(|f| f.unwrap().path()) {
        if sheet.extension().is_some_and(|e| e == "kicad_sch") {
            assert_eq!(doc.apply(&Edit::UpdateFromSchematic { path: sheet }).unwrap_err(), MATCHES);
        }
    }
}

/// The board beside a schematic whose references all changed. Some parts go missing and one is extra.
#[test]
#[ignore = "requires KICAD_TEST_BOARD beside a renumbered schematic, and the real Blood library"]
fn a_board_follows_its_schematic() {
    let (root, mut doc) = real();
    let ids: Vec<u64> = {
        let mut seen = vec![];
        for i in doc.scene().unwrap().items() {
            if !seen.contains(&i.id) && doc.kind(i.id).is_ok_and(|k| k.0 == "footprint") {
                seen.push(i.id);
                if seen.len() == 40 {
                    break;
                }
            }
        }
        seen
    };
    doc.apply(&Edit::Duplicate { ids: vec![ids[0]], delta: [0., -30.], numbers: None }).unwrap();
    doc.apply(&Edit::Delete { ids: ids[10..18].to_vec() }).unwrap();
    // Some symbols name another footprint now, and every other one's part is on the back.
    let board = parse(&doc.text().unwrap()).unwrap();
    let mut flips = 0;
    for file in fs::read_dir(root.parent().unwrap()).unwrap().map(|f| f.unwrap().path()) {
        if file.extension().is_none_or(|e| e != "kicad_sch") {
            continue;
        }
        let mut sheet = Document::open(&file).unwrap();
        let mut done = 0;
        let symbols = parse(&sheet.text().unwrap()).unwrap();
        for symbol in symbols.all("symbol").filter(|n| said(n, "Footprint").contains("0402")) {
            let uuid = word(symbol, "uuid");
            for fp in board.all("footprint").filter(|f| word(f, "path").ends_with(&uuid)) {
                if done % 2 == 0 {
                    let at = fp.at(&["transform", "translate"]).unwrap();
                    let center = [at.num(0).unwrap(), at.num(1).unwrap()];
                    if let Ok(id) = doc.find(&word(fp, "uuid")) {
                        doc.apply(&Edit::Flip { ids: vec![id], center, mirror: crate::editors::tools::Mirror::Horizontal }).unwrap();
                        flips += 1;
                    }
                }
            }
            let id = sheet.find(&uuid).unwrap();
            let value = "Resistor_SMD:R_0805_2012Metric".into();
            sheet.apply(&Edit::SetProperty { id, key: "Footprint".into(), value }).unwrap();
            done += 1;
            if done == 4 {
                break;
            }
        }
        if done > 0 {
            sheet.save().unwrap();
        }
    }
    println!("note: {flips} parts turned over");
    doc.save().unwrap();
    fs::copy(doc.path(), doc.path().with_extension("before")).unwrap();
    let before = doc.text().unwrap();
    let began = std::time::Instant::now();
    let options = UpdateOptions { replace: true, delete_extra: true, relink: false };
    let plan = doc.plan_update(&root, options).unwrap();
    let count = |k| plan.lines.iter().filter(|l| l.kind == k).count();
    println!(
        "note: {} added, {} removed, {} exchanged, {} changed, {} nets renamed, in {:?}",
        count(UpdateKind::Add), count(UpdateKind::Remove), count(UpdateKind::Replace), count(UpdateKind::Change),
        count(UpdateKind::Net), began.elapsed()
    );
    for w in plan.warnings.iter().take(8) {
        println!("note: {w}");
    }
    let began = std::time::Instant::now();
    let made = doc.update_board(plan).unwrap();
    println!("note: written in {:?}, {} new parts selected", began.elapsed(), made.len());
    let after = doc.text().unwrap();
    // KiCad's parity check does not look at the links, so look here.
    let drawn: BTreeSet<String> = read_sheets(&root).unwrap().into_values().flat_map(|d| d.units).collect();
    let on_board = parse(&after).unwrap();
    let links: Vec<_> = on_board.all("footprint").filter(|f| !has(f, "board_only")).map(|f| word(f, "path")).filter(|p| !p.is_empty()).collect();
    let lost: Vec<_> = links.iter().filter(|p| !drawn.contains(*p)).collect();
    println!("note: {} of {} links lead to a symbol", links.len() - lost.len(), links.len());
    assert!(lost.is_empty(), "{:?}", &lost[..lost.len().min(4)]);
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == before, "undo gives the board back");
    doc.redo().unwrap();
    assert!(doc.text().unwrap() == after);
    assert!(doc.plan_update(&root, options).unwrap().lines.is_empty(), "a second update finds nothing");
    // The same through the edit agents and F8 use, which leaves extra parts alone.
    doc.undo().unwrap();
    doc.apply(&Edit::UpdateFromSchematic { path: root.clone() }).unwrap();
    assert!(doc.plan_update(&root, UpdateOptions { replace: true, ..Default::default() }).unwrap().lines.is_empty());
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == before);
    let plan = doc.plan_update(&root, options).unwrap();
    doc.update_board(plan).unwrap();
    doc.save().unwrap();
    println!("edits: saved");
}
