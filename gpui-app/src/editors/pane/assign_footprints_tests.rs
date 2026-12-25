use super::*;
use core::prelude::v1::test;

#[test]
fn pads_count_as_kicad_counts_them() {
    let text = r#"(footprint "X" (descr "A \"small\" one") (tags "usb c")
      (pad "1" smd roundrect (at 0 0) (layers "F.Cu" "F.Mask")) (pad "1" thru_hole circle (at 0 0) (layers "*.Cu" "*.Mask"))
      (pad "A1_B12" smd rect (at 0 0) (layers "F.Cu")) (pad "MP" smd rect (at 0 0) (layers "F.Cu"))
      (pad "3" smd rect (at 0 0) (layers "F.Paste")) (pad "" np_thru_hole circle (at 0 0) (layers "*.Cu"))
      (pad "4" np_thru_hole circle (at 0 0) (layers "*.Cu")) (pad 5 thru_hole circle (at 0 0) (layers *.Cu)))"#;
    assert_eq!(pads_in(text), 4);
    assert_eq!(quoted(text, "(descr ").as_deref(), Some("A \"small\" one"));
}

fn print(id: &str, pads: usize) -> Print {
    Print { id: id.into(), pads, words: id.to_lowercase(), ..Default::default() }
}

#[test]
fn filters_are_kicads() {
    let r = print("Resistor_SMD:R_0603_1608Metric", 2);
    let f = |t: &str| [t.to_owned()];
    assert!(suits(&[], &r) && suits(&f("R_*"), &r) && suits(&f("r_????_*"), &r) && suits(&f("Resistor_SMD:*0603*"), &r));
    // All of the name, and the library only when asked for.
    assert!(!suits(&f("R"), &r) && !suits(&f("*SMD*"), &r) && !suits(&f("C_*"), &r));
    let words = |t: &str| t.split(' ').map(str::to_owned).collect::<Vec<_>>();
    assert!(found(&words("0603 smd"), &r) && found(&words("r_*metric"), &r) && !found(&words("0603 tht"), &r));
}

#[test]
fn associations_go_by_value_then_by_filter() {
    let pairs = pairs("'10 uF' 'C:Big'\n'100n'  'C:Polar'\n'100n' 'C:Small'\n# nothing\n'5V' 'No:Where'");
    assert_eq!(pairs.len(), 4);
    let all = [print("C:Big", 2), print("C:Polar", 2), print("C:Small", 2), print("U:One", 3)];
    let by_id = all.iter().map(|p| (p.id.as_str(), p)).collect();
    let filter = |t: &str| [t.to_owned()];
    assert_eq!(automatic("10_uf", &[], &pairs, &by_id), Some("C:Big"));
    assert_eq!(automatic("100n", &filter("Sm*"), &pairs, &by_id), Some("C:Small"));
    assert_eq!(automatic("100n", &filter("Q*"), &pairs, &by_id), Some("C:Polar"));
    assert_eq!(automatic("5V", &filter("U:One"), &pairs, &by_id), Some("U:One"));
    assert_eq!(automatic("5V", &filter("U:*"), &pairs, &by_id), None);
}

#[test]
fn what_is_assigned_can_be_undone_and_is_written_once_for_each_symbol() {
    let sheet = sexpr::parse(r##"(kicad_sch
      (lib_symbols (symbol "D:R" (property "ki_fp_filters" "R_*") (symbol "R_1_1" (pin passive line (number "1")) (pin passive line (number "2")))))
      (symbol (lib_id "D:R") (at 1 2 0) (uuid "a") (property "Reference" "R1") (property "Value" "1k") (property "Footprint" "R:R_1") (instances (project "p" (path "/r" (reference "R1") (unit 1)))))
      (symbol (lib_id "D:R") (at 1 2 0) (uuid "b") (property "Reference" "R2") (property "Value" "1k") (property "Footprint" "") (instances (project "p" (path "/r" (reference "R2") (unit 1)) (path "/s" (reference "R12") (unit 1)))))
      (symbol (lib_id "D:R") (at 1 2 0) (uuid "c") (on_board no) (property "Reference" "R3") (property "Value" "1k")))"##).unwrap();
    let sheets = [(PathBuf::from("a.kicad_sch"), sheet)];
    let (symbols, parts) = collect_project(&sheets, |_| vec!["/r".into(), "/s".into()], "p", &serde_json::Value::Null);
    let mut a = Assign::new(&sheets, symbols, parts, vec![]);
    let named = |a: &Assign| a.items.iter().map(|i| i.reference.clone()).collect::<Vec<_>>();
    assert!(!named(&a).contains(&"R3".to_owned()), "not on the board: {:?}", named(&a));
    // It opens at the first part that has none.
    assert_eq!((a.items[a.at].reference.as_str(), a.items[a.at].pins, a.of(a.at)), ("R2", 2, ""));
    a.have(vec![print("C:C_1", 2), print("R:R_1", 2), print("R:R_3", 3)]);
    assert_eq!((a.shown.len(), a.libraries.len()), (2, 2));
    a.by_pins = true;
    a.narrow();
    assert_eq!(a.chosen().unwrap().id, "R:R_1");
    a.assign().unwrap();
    let twin = a.items.iter().position(|i| i.reference == "R12").unwrap();
    assert_eq!((a.of(twin), a.missing()), ("R:R_1", 0), "the same symbol on another copy of the sheet");
    let written = a.written(&sheets).unwrap();
    assert_eq!(written.values().map(Vec::len).collect::<Vec<_>>(), [1]);
    assert!(written.values().next().unwrap()[0].compact().contains(r#"(property "Footprint" "R:R_1")"#));
    // Given back what it had, there is nothing to write.
    a.choose(0, false, false);
    a.step(|a| a.give(0, "X:Y"));
    assert!(a.changed(0));
    a.step(|a| a.give(0, "R:R_1"));
    assert!(!a.changed(0) && a.past.len() == 3);
}

/// Reads every footprint there is.
#[test]
#[ignore = "requires KiCad's libraries"]
fn all_libraries_are_read() {
    let files = crate::engine::footprint_files(Path::new("/"));
    for _ in 0..2 {
        let now = std::time::Instant::now();
        let all = read_prints(files.clone());
        println!("{} footprints in {:?}, {} without pads", all.len(), now.elapsed(), all.iter().filter(|p| p.pads == 0).count());
        assert_eq!(all.len(), files.len());
    }
    if let Some(out) = std::env::var_os("KICAD_TEST_OUT") {
        let lines: Vec<String> = read_prints(files).iter().map(|p| format!("{} {} {}", p.id, p.pads, p.file.display())).collect();
        std::fs::write(out, lines.join("\n")).unwrap();
    }
}

#[test]
fn both_kinds_of_footprint_files_are_drawn() {
    let print = r#"(footprint "X" (layer "F.Cu") (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu")))"#;
    for text in [print.to_owned(), format!("(kicad_footprint_lib (version 20261031) (generator \"x\") {print})")] {
        let file = tempfile::Builder::new().suffix(".kicad_mod").tempfile().unwrap();
        std::fs::write(file.path(), text).unwrap();
        let mut a = Assign::new(&[], vec![], vec![], vec![]);
        a.have(vec![print_of(("L:X".into(), file.path().into()))]);
        assert_eq!(a.prints.as_ref().unwrap()[0].pads, 1);
        assert!(!a.drawn.as_ref().unwrap().1.items().is_empty());
    }
}

#[test]
fn link_files_stage_all_units_together_and_reject_conflicts() {
    let mut a = Assign::new(&[], vec![], vec![], pairs("'1k' 'R:Default'"));
    let symbol = || Symbol {
        target: None, file: "part.kicad_sch".into(), uuid: String::new(), values: HashMap::new(),
    };
    a.symbols = vec![symbol(), symbol()];
    let item = |r: &str| Item {
        reference: r.into(), value: "1k".into(), symbols: vec![0, 1], filters: vec![], pins: 2,
    };
    a.items = vec![item("R1"), item("R11")];
    a.have(vec![print("R:Other", 2), print("R:Default", 2)]);
    a.automatic(Some(&pairs("'1k' 'R:Other'"))).unwrap();
    assert_eq!(a.of(0), "R:Other");
    let exported = a.export_links().unwrap();
    assert_eq!(cmp_links(&exported).unwrap()["R11"], "R:Other");
    let clear = "BeginCmp\r\nTimeStamp = x\r\nReference = R11;\r\nIdModule  = ;\r\nEndCmp\r\n";
    a.import_links(clear).unwrap();
    assert!(a.to.is_empty());
    a.automatic(None).unwrap();
    assert_eq!(a.of(0), "R:Default");
    let old = a.to.clone();
    assert!(a.import_links(&exported.replacen("R:Other", "R:X", 1)).is_err());
    assert!(a.import_links("BeginCmp\nReference = R1;\nEndCmp").is_err());
    assert!(a.import_links("BeginCmp\nReference = R1;\nIdModule = R:X;").is_err());
    assert_eq!(a.to, old);
    let steps = a.past.len();
    a.import_links(&exported).unwrap();
    assert_eq!(a.past.len(), steps + 1);
    assert_eq!(a.past.last(), Some(&old));
    assert_eq!(a.to[&0], "R:Other");
    assert_eq!(a.to[&1], "R:Other");
}

#[test]
fn link_export_only_overwrites_the_exact_chosen_filename() {
    let dir = tempfile::tempdir().unwrap();
    let name = dir.path().join("links");
    let cmp = name.with_extension("cmp");
    save_links(name.clone(), "first").unwrap();
    assert!(save_links(name, "second").is_err());
    assert_eq!(std::fs::read_to_string(&cmp).unwrap(), "first");
    save_links(cmp.clone(), "confirmed").unwrap();
    assert_eq!(std::fs::read_to_string(&cmp).unwrap(), "confirmed");
    assert!(save_links(cmp.with_extension("txt"), "wrong type").is_err());
}

#[test]
fn project_equ_list_persists_to_kicad_pro_and_reloads_pairs() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let sub = dir.path().join("assoc");
    std::fs::create_dir_all(&sub).unwrap();
    let first_equ = sub.join("first.equ");
    let second_equ = outside.path().join("second.equ");
    std::fs::write(&first_equ, "'1k' 'R:First'\n").unwrap();
    std::fs::write(&second_equ, "'1k' 'R:Second'\n'10u' 'C:Ten'\n").unwrap();

    // Paths inside project_dir use ${KIPRJMOD}; external paths stay absolute.
    let e1 = equ_entry_for_path(&first_equ, dir.path());
    let e2 = equ_entry_for_path(&second_equ, dir.path());
    assert_eq!(e1, "${KIPRJMOD}/assoc/first.equ");
    assert_eq!(e2, second_equ.to_string_lossy());

    // Malformed .kicad_pro is refused without clobbering.
    let pro = dir.path().join("demo.kicad_pro");
    std::fs::write(&pro, "{not valid json").unwrap();
    assert!(save_project_equ_files(&pro, &[e1.clone()]).is_err());
    assert_eq!(std::fs::read_to_string(&pro).unwrap(), "{not valid json");

    // Valid .kicad_pro preserves unrelated keys and cvpcb sibling fields.
    std::fs::write(
        &pro,
        r#"{"meta":{"filename":"demo.kicad_pro"},"board":{"keep":42},"cvpcb":{"extra":true}}"#,
    )
    .unwrap();

    let mut a = Assign::new(&[], vec![], vec![], vec![]);
    a.project_file = pro.clone();
    a.project_dir = dir.path().to_path_buf();
    a.symbols = vec![Symbol {
        target: None,
        file: dir.path().join("demo.kicad_sch"),
        uuid: String::new(),
        values: HashMap::new(),
    }];
    a.items = vec![Item {
        reference: "R1".into(),
        value: "1k".into(),
        symbols: vec![0],
        filters: vec![],
        pins: 2,
    }];
    a.have(vec![print("R:First", 2), print("R:Second", 2)]);

    // Add both files: first.equ wins for 1k.
    a.update_equ_files(vec![e1.clone(), e2.clone()], "added").unwrap();
    assert_eq!(a.equ_files, vec![e1.clone(), e2.clone()]);
    assert!(a.error.is_empty());
    a.automatic(None).unwrap();
    assert_eq!(a.of(0), "R:First");

    // Verify persisted JSON kept all unrelated keys.
    let saved: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&pro).unwrap()).unwrap();
    assert_eq!(saved["board"]["keep"], 42);
    assert_eq!(saved["cvpcb"]["extra"], true);
    assert_eq!(saved["cvpcb"]["equivalence_files"], serde_json::json!([e1, e2]));

    // Reorder (second.equ first): Automatic now picks R:Second.
    a.to.clear();
    a.update_equ_files(vec![e2.clone(), e1.clone()], "reordered").unwrap();
    a.automatic(None).unwrap();
    assert_eq!(a.of(0), "R:Second");

    // Remove second.equ: Automatic falls back to R:First.
    a.to.clear();
    a.update_equ_files(vec![e1.clone()], "removed").unwrap();
    a.automatic(None).unwrap();
    assert_eq!(a.of(0), "R:First");
}
