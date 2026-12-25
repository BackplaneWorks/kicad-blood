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
    let drawn: BTreeSet<String> = read_sheets(&schematic(&root).unwrap()).into_values().flat_map(|d| d.units).collect();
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

/// What a new part has in board coordinates comes along to its place beside the board.
#[test]
#[ignore = "requires the real Blood library"]
fn a_new_part_takes_its_dimensions_along() {
    let folder = std::env::temp_dir().join(format!("new-part-{}", std::process::id()));
    fs::create_dir_all(folder.join("T.pretty")).unwrap();
    fs::write(folder.join("fp-lib-table"), r#"(fp_lib_table (version 7) (lib (name "T")(type "KiCad")(uri "${KIPRJMOD}/T.pretty")(options "")(descr "")))"#).unwrap();
    let effects = "(effects (font (size 1 1) (thickness 0.15)))";
    fs::write(folder.join("T.pretty/P.kicad_mod"), format!(r#"(footprint "P" (version 20260206) (generator "pcbnew") (generator_version "10.99") (layer "F.Cu") (attr smd)
        (property "Reference" "REF**" (at 0 -2 0) (layer "F.SilkS") {effects}) (property "Value" "P" (at 0 2 0) (layer "F.Fab") {effects})
        (pad "1" smd rect (at 1 0) (size 0.6 0.5) (layers "F.Cu" "F.Mask" "F.Paste"))
        (dimension (type orthogonal) (layer "F.Fab") (pts (xy 0 0) (xy 1 0)) (height 3) (orientation 0) (format (prefix "") (suffix "") (units 3) (units_format 0) (precision 4))
            (style (thickness 0.1) (arrow_length 1) (text_position_mode 0) (arrow_direction outward) (extension_height 0.5) (extension_offset 0.5) keep_text_aligned)
            (gr_text "1" (at 0.5 1.85 0) (layer "F.Fab") {effects})))"#)).unwrap();
    let at = folder.join("x.kicad_pcb");
    fs::write(&at, r#"(kicad_pcb (version 20260206) (generator "pcbnew") (generator_version "10.99") (general (thickness 1.6)) (paper "A4") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (35 "F.Fab" user) (1 "F.Mask" user) (13 "F.Paste" user) (25 "Edge.Cuts" user)) (setup (pad_to_mask_clearance 0)))"#).unwrap();
    let mut doc = Document::open(&at).unwrap();
    let netlist = parse(r#"(export (components (comp (ref "R1") (value "1k") (footprint "T:P") (sheetpath (names "/") (tstamps "/")) (tstamps "u"))) (nets))"#).unwrap();
    let plan = {
        let _turn = doc.turn().unwrap();
        doc.engine.plan_update(&netlist, Sheets::new(), UpdateOptions::default()).unwrap()
    };
    doc.update_board(plan).unwrap();
    let board = parse(&doc.text().unwrap()).unwrap();
    let fp = board.get("footprint").unwrap();
    let to = fp.at(&["transform", "translate"]).unwrap();
    let to = [to.num(0).unwrap(), to.num(1).unwrap()];
    let d = fp.get("dimension").unwrap();
    let points: Vec<_> = d.get("pts").unwrap().all("xy").map(|p| [p.num(0).unwrap() - to[0], p.num(1).unwrap() - to[1]]).collect();
    assert!(to[0] > 1. && points == [[0., 0.], [1., 0.]], "{to:?} {}", d.compact());
    assert_eq!(d.get("gr_text").unwrap().xy("at"), Some([to[0] + 0.5, to[1] + 1.85]));
    if let Some(out) = std::env::var_os("KICAD_TEST_OUT") {
        doc.save().unwrap();
        fs::copy(&at, Path::new(&out).join("new-part.kicad_pcb")).unwrap();
    }
    fs::remove_dir_all(&folder).unwrap();
}

/// A sheet that is changed in one pane, or by an agent, and not saved counts for the board in another.
#[test]
#[ignore = "requires the real Blood library"]
fn the_schematic_is_read_as_it_stands() {
    let folder = std::env::temp_dir().join(format!("as-it-stands-{}", std::process::id()));
    fs::create_dir_all(folder.join("T.pretty")).unwrap();
    let write = |name: &str, text: &str| fs::write(folder.join(name), text).unwrap();
    let u = |n: u32| format!("40000000-0000-4000-8000-{n:012}");
    let small = "(effects (font (size 1.27 1.27)))";
    let thick = "(effects (font (size 1 1) (thickness 0.15)))";
    write("fp-lib-table", r#"(fp_lib_table (version 7) (lib (name "T")(type "KiCad")(uri "${KIPRJMOD}/T.pretty")(options "")(descr "")))"#);
    write("T.pretty/P.kicad_mod", &format!(r#"(footprint "P" (version 20260206) (generator "pcbnew") (generator_version "10.99") (layer "F.Cu") (attr smd)
        (property "Reference" "REF**" (at 0 -2 0) (layer "F.SilkS") {thick}) (property "Value" "P" (at 0 2 0) (layer "F.Fab") {thick})
        (pad "1" smd rect (at -1 0) (size 0.6 0.5) (layers "F.Cu" "F.Mask" "F.Paste")) (pad "2" smd rect (at 1 0) (size 0.6 0.5) (layers "F.Cu" "F.Mask" "F.Paste")))"#));
    write("x.kicad_pcb", r#"(kicad_pcb (version 20260206) (generator "pcbnew") (generator_version "10.99") (general (thickness 1.6)) (paper "A4") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (35 "F.Fab" user) (1 "F.Mask" user) (13 "F.Paste" user) (25 "Edge.Cuts" user)) (setup (pad_to_mask_clearance 0)))"#);
    write("x.kicad_pro", "{}");
    let head = |n: u32, library: &str| format!(r#"(kicad_sch (version 20260306) (generator "eeschema") (generator_version "10.0") (uuid "{}") (paper "A4") (lib_symbols {library})"#, u(n));
    write("x.kicad_sch", &format!(r#"{} (sheet (at 50 50) (size 20 20) (exclude_from_sim no) (in_bom yes) (on_board yes) (dnp no) (stroke (width 0) (type solid)) (fill (color 0 0 0 0)) (uuid "{}")
        (property "Sheetname" "C" (at 50 49 0) {small}) (property "Sheetfile" "c.kicad_sch" (at 50 71 0) {small}) (instances (project "x" (path "/{}" (page "2")))))
        (sheet_instances (path "/" (page "1"))) (embedded_fonts no))"#, head(1, ""), u(2), u(1)));
    let pin = |n: u32, x: f64, turn: u32| format!(r#"(pin passive line (at {x} 0 {turn}) (length 1.27) (name "" {small}) (number "{n}" {small}))"#);
    let label = |n: u32, name: &str, x: f64| format!(r#"(label "{name}" (at {x} 50 0) (effects (font (size 1.27 1.27)) (justify left bottom)) (uuid "{}"))"#, u(n));
    let part = |value: &str| format!(r#"(symbol (lib_id "T:R") (at 100 50 0) (unit 1) (body_style 1) (exclude_from_sim no) (in_bom yes) (on_board yes) (in_pos_files yes) (dnp no) (uuid "{}")
        (property "Reference" "R1" (at 100 50 0) {small}) (property "Value" "{value}" (at 100 50 0) {small}) (property "Footprint" "T:P" (at 100 50 0) {small})
        (pin "1" (uuid "{}")) (pin "2" (uuid "{}")) (instances (project "x" (path "/{}/{}" (reference "R1") (unit 1)))))"#, u(10), u(11), u(12), u(1), u(2));
    let library = format!(r#"(symbol "T:R" (exclude_from_sim no) (in_bom yes) (on_board yes) (in_pos_files yes) (duplicate_pin_numbers_are_jumpers no) (property "Reference" "R" (at 0 0 0) {small}) (property "Value" "R" (at 0 0 0) {small}) (symbol "R_1_1" {} {}) (embedded_fonts no))"#, pin(1, -5.08, 0), pin(2, 5.08, 180));
    write("c.kicad_sch", &format!("{} {} {} {} (embedded_fonts no))", head(3, &library), part("1k"), label(20, "A", 94.92), label(21, "B", 105.08)));

    let (root, child) = (folder.join("x.kicad_sch"), folder.join("c.kicad_sch"));
    let disk = [&root, &child].map(|f| fs::read(f).unwrap());
    let mut board = Document::open_shared(&folder.join("x.kicad_pcb")).unwrap();
    let said = |plan: &BoardUpdate| plan.lines.iter().map(|l| format!("{} {}", l.reference, l.detail)).collect::<Vec<_>>().join("; ");
    let saved = board.plan_update(&root, UpdateOptions::default()).unwrap();
    assert_eq!(said(&saved), "R1 new part");

    // Only the sheet inside is open, then the top sheet too.
    let mut inside = Document::open_shared(&child).unwrap();
    assert_eq!(board.plan_update(&root, UpdateOptions::default()).unwrap().sheets, saved.sheets, "opened, not changed");
    inside.rewrite("Value", &[parse(&part("2k")).unwrap()]).unwrap();
    let one = board.plan_update(&root, UpdateOptions::default()).unwrap();
    assert_ne!(one.sheets, saved.sheets);
    let _top = Document::open_shared(&root).unwrap();
    let both = board.plan_update(&root, UpdateOptions::default()).unwrap();
    assert_eq!((said(&both), both.sheets), (said(&one), one.sheets));
    // The list stays as it was, the net does not.
    inside.rewrite("Net", &[parse(&label(20, "NEW", 94.92)).unwrap()]).unwrap();
    let net = board.plan_update(&root, UpdateOptions::default()).unwrap();
    assert_eq!(said(&net), said(&both));
    assert_ne!(net.sheets, both.sheets);
    board.update_board(net).unwrap();
    let now = board.text().unwrap();
    assert!(now.contains("\"/C/NEW\"") && now.contains("\"/C/B\"") && !now.contains("\"/C/A\"") && now.contains("\"2k\""), "{now}");
    assert!(board.plan_update(&root, UpdateOptions::default()).unwrap().lines.is_empty());

    // The other way round: the sheet inside is unsaved, and matches the board as it stands.
    let options = BackOptions::default();
    let back = plan_back_annotation(&root, &now, options).unwrap();
    assert!(back.lines.is_empty(), "{:?}", back.lines);
    let back = plan_back_annotation(&root, &now.replace("\"2k\"", "\"3k\""), options).unwrap();
    assert_eq!(back.lines.len(), 1, "{:?}", back.lines);
    inside.rewrite("Back", &back.sheets[0].1).unwrap();
    let text = inside.text().unwrap();
    assert!(text.contains("\"3k\"") && text.contains("\"NEW\""), "{text}");
    assert_eq!([&root, &child].map(|f| fs::read(f).unwrap()), disk, "nothing was saved");
    fs::remove_dir_all(&folder).unwrap();
}
