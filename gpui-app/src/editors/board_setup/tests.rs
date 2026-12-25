use super::*;

const BOARD: &str = r#"(kicad_pcb (version 20260206) (generator "pcbnew") (generator_version "10.0")
	(general (thickness 1.6) (legacy_teardrops no))
	(paper "A4")
	(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
	(setup (pad_to_mask_clearance 0))
	(segment (start 0 0) (end 5 0) (width 0.2) (layer "F.Cu") (net "A") (uuid "11111111-1111-4111-8111-111111111111"))
)"#;

fn board(project: Value) -> (PathBuf, Document, BoardSetup) {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("blood-setup-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.kicad_pcb"), BOARD).unwrap();
    std::fs::write(dir.join("a.kicad_pro"), project_text(&project).unwrap()).unwrap();
    let doc = Document::open(&dir.join("a.kicad_pcb")).unwrap();
    let setup = BoardSetup::open(&doc, false).unwrap();
    (dir, doc, setup)
}
fn project() -> Value {
    json!({ "net_settings": {
        "classes": [
            { "name": "Default", "priority": 2147483647, "clearance": 0.2, "track_width": 0.2, "via_diameter": 0.6, "via_drill": 0.3 },
            { "name": "Power", "priority": 0, "track_width": 0.5 },
            { "name": "Pulse", "priority": 1 },
        ],
        "netclass_assignments": { "/X": ["Power"], "/Y": ["Pulse", "Power"] },
        "netclass_patterns": [{ "netclass": "Power", "pattern": "V*" }],
    } })
}
fn put(s: &mut BoardSetup, doc: &mut Document, cell: Cell, text: &str) -> Option<String> {
    s.act(Action::Edit(cell), doc);
    s.paste(text);
    s.key("enter", false, false, None);
    let why = s.error.clone();
    if why.is_some() {
        s.key("escape", false, false, None);
    }
    why
}

#[test]
fn figures_take_units_and_refuse_nonsense() {
    let (dir, mut doc, mut s) = board(project());
    let track = Cell(Table::Class, 0, 2);
    assert_eq!(put(&mut s, &mut doc, track, "10 mil"), None);
    assert_eq!(s.text(track), "0.254");
    assert_eq!(put(&mut s, &mut doc, track, "0,3"), None);
    assert_eq!(s.text(track), "0.3");
    for bad in ["", "0", "-1", "wide", "nan", "1e9"] {
        assert!(put(&mut s, &mut doc, track, bad).is_some(), "{bad}");
    }
    // Looking at a figure in mils does not change it.
    s.mils = true;
    assert_eq!(s.text(track), "11.811");
    s.begin(track);
    s.key("enter", false, false, None);
    assert_eq!(s.raw(track).unwrap(), "0.3");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_class_keeps_its_nets_through_a_new_name_and_loses_them_with_itself() {
    let (dir, mut doc, mut s) = board(project());
    assert_eq!(s.inherited(Cell(Table::Class, 1, 1)).as_deref(), Some("0.2"));
    assert!(!s.open_to(Cell(Table::Class, 0, 0)));
    assert_eq!(put(&mut s, &mut doc, Cell(Table::Class, 1, 0), "Supply"), None);
    assert!(put(&mut s, &mut doc, Cell(Table::Class, 2, 0), "Supply").is_some());
    assert_eq!(s.project.pointer("/net_settings/netclass_patterns/0/netclass").unwrap(), "Supply");
    assert_eq!(s.project.pointer("/net_settings/netclass_assignments/~1Y").unwrap(), &json!(["Pulse", "Supply"]));
    // Emptied, a figure comes from the default class again.
    assert_eq!(put(&mut s, &mut doc, Cell(Table::Class, 1, 2), " "), None);
    assert!(s.project.pointer("/net_settings/classes/1/track_width").is_none());
    // A pattern finds its class by the beginning of the name.
    assert_eq!(put(&mut s, &mut doc, Cell(Table::Pattern, 0, 1), "pu"), None);
    assert_eq!(s.text(Cell(Table::Pattern, 0, 1)), "Pulse");
    assert!(put(&mut s, &mut doc, Cell(Table::Pattern, 0, 1), "none").is_some());
    s.act(Action::Lower(1), &mut doc);
    assert_eq!(s.class_rows(), [2, 1, 0]);
    s.act(Action::Remove(Table::Class, 1), &mut doc);
    assert_eq!(s.project.pointer("/net_settings/netclass_assignments").unwrap(), &json!({ "/Y": ["Pulse"] }));
    s.act(Action::Remove(Table::Class, 0), &mut doc);
    assert_eq!(s.rows(Table::Class), 2);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn saving_writes_only_what_changed_and_never_over_someone_else() {
    let (dir, mut doc, mut s) = board(project());
    let read = |f: &str| std::fs::read_to_string(dir.join(f));
    let was = read("a.kicad_pro").unwrap();
    s.act(Action::Save, &mut doc);
    assert!(!s.is_open && read("a.kicad_pro").unwrap() == was && read("a.kicad_dru").is_err());

    let mut s = BoardSetup::open(&doc, false).unwrap();
    s.act(Action::Add(Table::Via), &mut doc);
    assert_eq!(s.entries(Table::Via).len(), 2, "KiCad's entry for the net class comes first");
    s.act(Action::Edit(Cell(Table::Via, 0, 1)), &mut doc);
    s.paste("0.7");
    s.act(Action::Save, &mut doc);
    assert!(s.is_open && s.error.as_deref().unwrap().contains("does not fit"), "{:?}", s.error);
    assert_eq!(put(&mut s, &mut doc, Cell(Table::Via, 0, 1), "0.35"), None);
    // Closing asks once.
    s.act(Action::Close, &mut doc);
    assert!(s.is_open && s.leaving);
    std::fs::write(dir.join("a.kicad_pro"), "{}\n").unwrap();
    s.act(Action::Save, &mut doc);
    assert!(s.is_open && s.error.as_deref().unwrap().contains("another program"));
    assert_eq!(read("a.kicad_pro").unwrap(), "{}\n");
    std::fs::write(dir.join("a.kicad_pro"), &was).unwrap();
    s.act(Action::Save, &mut doc);
    assert!(!s.is_open && read("a.kicad_pro").unwrap().contains("\"drill\": 0.35"));
    // The routing tools offer it, without the entry that stands for the net class.
    assert_eq!(sizes(&dir.join("a.kicad_pcb"), "Via size"), [[0.6, 0.35]]);
    assert!(sizes(&dir.join("a.kicad_pcb"), "Track width").is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn rules_are_looked_over_before_they_are_saved() {
    let ok = "(version 1)\n# a ( comment\n(rule \"a )\"\n\t(constraint clearance (min 0.2mm)))\n";
    assert_eq!(check_rules(ok), Ok(()));
    assert_eq!(check_rules(""), Ok(()));
    for (text, line) in [
        ("(version 1)\n(rule a\n (constraint clearance (min 1mm))\n", 2),
        ("(version 1)\n)\n", 2),
        ("(rule a (constraint disallow track))", 1),
        ("(version 1)\n\n(rule a)\n", 3),
        ("(version 1)\n(rule a (constraint disallow track))\n(rule a (constraint disallow via))", 3),
        ("(version 1)\n(rule \"a (constraint disallow track))", 2),
        ("(version 1)\n(ruel a)", 2),
        ("(version 1)\n(rule a (constraint disallow via))\n\nrule\n", 4),
    ] {
        assert_eq!(check_rules(text).unwrap_err().0, line, "{text}");
    }
}

#[test]
#[ignore = "requires the real Blood library"]
fn a_stackup_is_made_and_grows_in_one_undo_step() {
    let (dir, mut doc, mut s) = board(project());
    let was = doc.text().unwrap();
    s.act(Action::MakeStackup, &mut doc);
    assert_eq!(s.rows(Table::Layer), 9);
    assert!((s.thickness() - 1.6).abs() < 1e-9);
    s.act(Action::Copper(true), &mut doc);
    assert_eq!(s.copper(), ["F.Cu", "In1.Cu", "In2.Cu", "B.Cu"]);
    s.act(Action::Copper(true), &mut doc);
    s.act(Action::Copper(false), &mut doc);
    assert_eq!(s.copper().len(), 4);
    // A name and a type for a layer, and the name taken back.
    s.act(Action::Edit(Cell(Table::Name, 1, 1)), &mut doc);
    assert_eq!(put(&mut s, &mut doc, Cell(Table::Name, 1, 2), "Ground"), None);
    assert!(put(&mut s, &mut doc, Cell(Table::Name, 2, 2), "ground").is_some() && put(&mut s, &mut doc, Cell(Table::Name, 2, 2), "a/b").is_some());
    assert_eq!(put(&mut s, &mut doc, Cell(Table::Name, 0, 2), "Top"), None);
    assert_eq!(put(&mut s, &mut doc, Cell(Table::Name, 0, 2), ""), None);
    assert!(s.act(Action::Save, &mut doc), "{:?}", s.error);
    assert_eq!(doc.layers().unwrap().iter().filter(|l| l.copper).count(), 4);
    let text = doc.text().unwrap();
    assert!(text.contains("(0 \"F.Cu\" signal)") && text.contains("(4 \"In1.Cu\" power \"Ground\")") && text.contains("dielectric 3"), "{text}");
    doc.undo().unwrap();
    assert_eq!(doc.text().unwrap(), was);
    assert_eq!(doc.layers().unwrap().iter().filter(|l| l.copper).count(), 2);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Every kind of change on a finished board, saved where `KICAD_TEST_OUT` says, for KiCad to read.
#[test]
#[ignore = "requires KICAD_TEST_BOARD and the real Blood library"]
fn a_finished_board_takes_new_settings() {
    let from = PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap());
    let out = PathBuf::from(std::env::var_os("KICAD_TEST_OUT").unwrap());
    let at = out.join(from.file_name().unwrap());
    for ext in ["kicad_pcb", "kicad_pro", "kicad_dru"] {
        if from.with_extension(ext).is_file() {
            std::fs::copy(from.with_extension(ext), at.with_extension(ext)).unwrap();
        }
    }
    let mut doc = Document::open(&at).unwrap();
    let (text, pro) = (doc.text().unwrap(), std::fs::read_to_string(at.with_extension("kicad_pro")).unwrap());
    let mut s = BoardSetup::open(&doc, false).unwrap();
    assert_eq!(project_text(&s.project).unwrap(), pro, "an unchanged project is written as KiCad wrote it");
    let row = (0..s.rows(Table::Layer)).find(|r| s.open_to(Cell(Table::Layer, *r, 1))).unwrap();
    let was = s.thickness();
    assert_eq!(put(&mut s, &mut doc, Cell(Table::Layer, row, 3), "0.3"), None);
    println!("{} rows of stackup, {was} mm, then {}", s.rows(Table::Layer), s.thickness());
    s.act(Action::Copper(false), &mut doc);
    println!("fewer layers: {:?}", s.error);
    let began = std::time::Instant::now();
    assert!(s.act(Action::Save, &mut doc), "{:?}", s.error);
    println!("board saved in {:?}", began.elapsed());
    assert_eq!(std::fs::read_to_string(at.with_extension("kicad_pro")).unwrap(), pro);
    let new = doc.text().unwrap();
    let (a, b): (Vec<_>, Vec<_>) = (text.lines().collect(), new.lines().collect());
    println!("lines that differ: {} of {}", a.iter().zip(&b).filter(|(a, b)| a != b).count() + a.len().abs_diff(b.len()), a.len());
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == text, "undo gives the same bytes");
    doc.redo().unwrap();
    let mut s = BoardSetup::open(&doc, false).unwrap();
    s.act(Action::Copper(true), &mut doc);
    s.act(Action::Add(Table::Class), &mut doc);
    let class = s.rows(Table::Class) - 1;
    assert_eq!(put(&mut s, &mut doc, Cell(Table::Class, class, 1), "0.6"), None);
    s.act(Action::Add(Table::Pattern), &mut doc);
    s.paste("GND");
    s.act(Action::Edit(Cell(Table::Pattern, s.rows(Table::Pattern) - 1, 1)), &mut doc);
    s.paste("New class");
    s.act(Action::Raise(class), &mut doc);
    s.act(Action::Add(Table::Track), &mut doc);
    assert_eq!(put(&mut s, &mut doc, Cell(Table::Limit, 1, 0), "0.17"), None);
    s.act(Action::Show(Tab::Rules), &mut doc);
    if s.rules.text.is_empty() {
        s.paste("(version 1)\n");
    }
    s.key("end", true, false, None);
    s.paste("(rule \"wide vias\" (condition \"A.Type == 'Via'\") (constraint via_diameter (min 0.95mm)))");
    s.act(Action::Save, &mut doc);
    assert!(!s.is_open, "{:?}", s.error);
    doc.save().unwrap();
}

#[test]
fn the_silkscreen_line_limit_has_the_name_that_its_file_goes_by() {
    let row = LIMIT.iter().position(|c| c.key == "min_silk_line_width").unwrap();
    let silk = Cell(Table::Limit, row, 0);
    // The version, what the file has, what counts, and what is in the file after a change.
    let (old, new) = (json!({ "min_text_thickness": 0.08 }), json!({ "min_silk_line_width": 0.1 }));
    let both = json!({ "min_text_thickness": 0.08, "min_silk_line_width": 0.1 });
    for (version, rules, shown, after) in [
        (json!(2), &old, "0.08", json!({ "min_text_thickness": 0.2 })),
        (json!(3), &both, "0.1", json!({ "min_text_thickness": 0.08, "min_silk_line_width": 0.2 })),
        (json!(4), &new, "0.1", json!({ "min_silk_line_width": 0.2 })),
        (json!(4), &old, "", json!({ "min_text_thickness": 0.08, "min_silk_line_width": 0.2 })),
        (Value::Null, &old, "", json!({ "min_text_thickness": 0.08, "min_silk_line_width": 0.2 })),
    ] {
        let severities: serde_json::Map<String, Value> =
            rules.as_object().unwrap().keys().map(|k| (if k == "min_text_thickness" { "text_thickness" } else { "line_width" }.to_owned(), json!("warning"))).collect();
        let settings = json!({ "meta": { "version": version }, "rules": rules, "rule_severities": severities });
        let (dir, _, mut s) = board(json!({ "board": { "design_settings": settings } }));
        assert_eq!(s.text(silk), shown, "{version} {rules}");
        s.set(silk, "0.2").unwrap();
        assert_eq!(s.project["board"]["design_settings"]["rules"], after, "{version} {rules}");
        // Its severity was renamed with it. One the program does not read is not shown.
        assert_eq!(s.checks[0], if shown.is_empty() { vec![] } else { vec!["line_width".to_owned()] }, "{version} {rules}");
        if !shown.is_empty() {
            let check = Cell(Table::Drc, 0, 0);
            assert_eq!(s.text(check), "warning");
            s.set(check, "error").unwrap();
            let name = if after.get("min_silk_line_width").is_some() { "line_width" } else { "text_thickness" };
            assert_eq!(s.project["board"]["design_settings"]["rule_severities"][name], "error");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_limit_stays_within_what_kicad_takes() {
    let (dir, _, mut s) = board(project());
    let at = |key: &str| Cell(Table::Limit, LIMIT.iter().position(|c| c.key == key).unwrap(), 0);
    for (key, good, bad) in [
        ("min_silk_line_width", "0", "25.1"), ("min_silk_line_width", "25", "-0.1"), ("min_silk_clearance", "-10", "-10.1"),
        ("min_copper_edge_clearance", "-0.01", "-0.02"), ("max_error", "0.1", "0.0005"), ("min_hole_to_hole", "10", "10.5"),
    ] {
        s.set(at(key), good).unwrap();
        assert_eq!(s.text(at(key)), good, "{key}");
        assert!(s.set(at(key), bad).unwrap_err().starts_with("This is from "), "{key} {bad}");
        assert_eq!(s.text(at(key)), good, "{key}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn dimension_defaults_round_trip_as_indices_flags_and_nanometres() {
    let (dir, mut doc, mut setup) = board(project());
    let cell = |row| Cell(Table::Dimension, row, 0);
    assert_eq!(setup.text(cell(0)), "automatic");
    assert_eq!(setup.text(cell(6)), "1.27");
    for row in 0..6 {
        setup.act(Action::Edit(cell(row)), &mut doc);
    }
    setup.set(cell(6), "60 mil").unwrap();
    setup.set(cell(7), "0.25 mm").unwrap();
    assert!(setup.set(cell(6), "-1").is_err());
    assert_eq!(setup.project.pointer("/board/design_settings/defaults/dimensions/arrow_length"), Some(&json!(1524000)));
    setup.act(Action::Save, &mut doc);
    assert!(!setup.is_open, "{:?}", setup.error);
    let d = dimensions::Style::of(doc.path());
    assert_eq!((d.units, d.unit_style, d.precision, d.place), (0, 1, 5, 1));
    assert!(!d.short && !d.turns);
    assert_eq!((d.arrow, d.gap), (1.524, 0.25));
    let reopened = BoardSetup::open(&doc, true).unwrap();
    assert_eq!(reopened.text(cell(6)), "60");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn teardrops_have_kicads_limits_and_stay_shares_in_the_project() {
    let (dir, mut doc, mut s) = board(project());
    let cell = |row, key| Cell(Table::Drop, row, DROP.iter().position(|c| c.key == key).unwrap());
    assert_eq!((s.text(cell(0, "length")), s.text(cell(3, "width"))), ("50".into(), "300".into()));
    assert_eq!(put(&mut s, &mut doc, cell(0, "length"), "45 %"), None);
    assert_eq!(put(&mut s, &mut doc, cell(3, "width"), "250"), None);
    assert_eq!(put(&mut s, &mut doc, cell(1, "longest"), "20 mil"), None);
    for bad in ["19", "101", "-1", ""] {
        assert!(put(&mut s, &mut doc, cell(0, "length"), bad).is_some(), "{bad}");
    }
    s.act(Action::Edit(cell(2, "curved")), &mut doc);
    // A track has no zone to prefer.
    assert!(!s.open_to(cell(2, "prefer_zone")) && s.text(cell(2, "prefer_zone")).is_empty());
    s.act(Action::Save, &mut doc);
    assert_eq!(s.error, None);
    let saved = project_of(&dir.join("a.kicad_pcb")).unwrap();
    let of = |i| teardrops::Style::of_project(&saved, i);
    assert_eq!((of(0).length, of(3).width, of(1).longest, of(2).curved), (0.45, 2.5, 0.508, true));
    assert_eq!(saved["net_settings"], project()["net_settings"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "requires the real Blood library"]
fn a_stack_is_saved_only_when_its_hole_fits() {
    let (dir, mut doc, mut s) = board(project());
    let cell = |column| Cell(Table::Stack, 0, column);
    s.act(Action::Add(Table::Stack), &mut doc);
    s.entries_mut(Table::Stack)[0]["use_netclass"] = json!(false);
    assert_eq!(put(&mut s, &mut doc, cell(6), "0.3"), None);
    assert_eq!(put(&mut s, &mut doc, cell(7), "0.4"), None);
    s.act(Action::Save, &mut doc);
    assert!(s.is_open && s.tab == Tab::Stacks && s.error.as_deref().unwrap().contains("does not fit"), "{:?}", s.error);
    // Without a size of its own there is nothing to compare, nor with the sizes of the class.
    assert_eq!(put(&mut s, &mut doc, cell(6), "0"), None);
    assert!(s.wrong().is_none());
    assert_eq!(put(&mut s, &mut doc, cell(6), "0.3"), None);
    assert!(s.wrong().is_some());
    s.entries_mut(Table::Stack)[0]["use_netclass"] = json!(true);
    assert!(s.wrong().is_none());
    s.entries_mut(Table::Stack)[0]["use_netclass"] = json!(false);
    assert_eq!(put(&mut s, &mut doc, cell(7), "0.1"), None);
    s.act(Action::Save, &mut doc);
    assert!(!s.is_open, "{:?}", s.error);
    let saved = crate::editors::via_stacks::Stack::presets(&dir.join("a.kicad_pcb"));
    assert_eq!(saved.iter().map(|s| (s.size, s.drill, s.by_class)).collect::<Vec<_>>(), [(0.3, 0.1, false)]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn patterns_start_elsewhere_on_each_layer() {
    let (dir, mut doc, mut s) = board(project());
    let file = dir.join("a.kicad_pcb");
    let cell = |row, column| Cell(Table::Offset, row, column);
    assert_eq!((s.rows(Table::Offset), s.text(cell(1, 0)), s.text(cell(1, 2))), (2, "B.Cu".into(), "0".into()));
    assert!(!s.open_to(cell(0, 0)));
    assert_eq!(put(&mut s, &mut doc, cell(1, 1), "-10 mil"), None);
    assert_eq!(put(&mut s, &mut doc, cell(0, 2), "0.5"), None);
    assert!(put(&mut s, &mut doc, cell(0, 2), "far").is_some());
    let own = |s: &BoardSetup| s.part("setup").get("zone_defaults").map(Sexpr::compact);
    let both = r#"(zone_defaults (property (layer "F.Cu") (hatch_position (xy 0 0.5))) (property (layer "B.Cu") (hatch_position (xy -0.254 0))))"#;
    assert_eq!(own(&s).as_deref(), Some(both));
    // Inner layers that go take theirs along.
    s.act(Action::Copper(true), &mut doc);
    let inner = s.copper().iter().position(|l| l == "In2.Cu").unwrap();
    assert_eq!(put(&mut s, &mut doc, cell(inner, 1), "1"), None);
    s.act(Action::Copper(false), &mut doc);
    assert_eq!(own(&s).as_deref(), Some(both));
    s.act(Action::Save, &mut doc);
    assert_eq!(s.error, None);
    let mut s = BoardSetup::open(&doc, false).unwrap();
    assert_eq!(s.text(cell(1, 1)), "-0.254");
    for at in [cell(1, 1), cell(0, 2)] {
        assert_eq!(put(&mut s, &mut doc, at, "0"), None);
    }
    assert_eq!(own(&s), None);
    std::fs::write(&file, BOARD.replace("20260206", "20241229")).unwrap();
    let mut old = Document::open(&file).unwrap();
    let mut s = BoardSetup::open(&old, false).unwrap();
    assert!(put(&mut s, &mut old, cell(0, 1), "1").unwrap().contains("newer KiCad"));
    std::fs::remove_dir_all(dir).unwrap();
}
