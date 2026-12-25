//! Small sheets for each rule, and real projects judged by the netlist of what is written.
use super::*;

const LIBRARY: &str = r#"(lib_symbols
  (symbol "R" (symbol "R_1_1" (pin passive line (at -5.08 0 0) (name "") (number "1")) (pin passive line (at 5.08 0 180) (name "") (number "2"))))
  (symbol "G" (power) (symbol "G_1_1" (pin power_in line (at 0 0 90) (name "") (number "1"))))
  (symbol "Q" (symbol "Q_1_1" (pin passive line (at 0 0 0) (name "") (number "1"))) (symbol "Q_2_1" (pin passive line (at 0 0 0) (name "") (number "2")))))"#;

/// Its uuid is its first reference. `paths` are the copies with the reference and unit of each.
fn symbol(lib: &str, at: &str, value: &str, uuid: &str, paths: &[(&str, &str, u32)], more: &str) -> String {
    let copies: String = paths.iter().map(|(p, r, u)| format!(r#"(path "{p}" (reference "{r}") (unit {u}))"#)).collect();
    format!(
        r#"(symbol (lib_id "{lib}") (at {at}) (unit {}) (in_bom yes) (on_board yes) (in_pos_files yes) (dnp no) (uuid "{uuid}")
        (property "Reference" "{}" (at 0 0 0)) (property "Value" "{value}" (at 0 0 0)) (property "Footprint" "L:F" (at 0 0 0)) {more}
        (instances (project "p" {copies})))"#,
        paths[0].2, paths[0].1
    )
}
fn footprint(reference: &str, value: &str, path: &str, more: &str) -> String {
    format!(r#"(footprint "L:F" (property "Reference" "{reference}") (property "Value" "{value}") (path "{path}") (attr smd) {more})"#)
}
fn pad(number: &str, net: &str) -> String {
    format!(r#"(pad "{number}" smd rect (net "{net}"))"#)
}

struct Case {
    sheets: Vec<(&'static str, String)>,
    board: String,
    nets: Vec<(&'static str, &'static str, &'static str)>,
}
impl Case {
    fn plan(&self, options: BackOptions) -> SchematicUpdate {
        self.with_variables(options, BTreeMap::new())
    }
    fn with_variables(&self, options: BackOptions, variables: BTreeMap<String, String>) -> SchematicUpdate {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let number = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // The tree only follows sheets that are there.
        let folder = std::env::temp_dir().join(format!("back-annotate-{}-{number}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let files: Vec<(PathBuf, Sexpr)> = self
            .sheets
            .iter()
            .map(|(name, items)| {
                let text = format!(r#"(kicad_sch (uuid "top") {LIBRARY} {items})"#);
                fs::write(folder.join(name), &text).unwrap();
                (folder.join(name), sexpr::parse(&text).unwrap())
            })
            .collect();
        let tree = HierarchyTree::from_root(&folder.join("p.kicad_sch")).unwrap();
        fs::remove_dir_all(&folder).unwrap();
        let nodes = self.nets.iter().map(|(r, p, n)| ((r.to_string(), p.to_string()), n.to_string())).collect();
        let board = sexpr::parse(&format!("(kicad_pcb {})", self.board)).unwrap();
        plan(files, &tree, &board, &nodes, &Project { variables, suffixes: false, text: 1.27 }, options)
    }
    fn all(&self) -> SchematicUpdate {
        self.plan(BackOptions::default())
    }
}
fn told(u: &SchematicUpdate) -> Vec<String> {
    u.lines.iter().map(|l| format!("{} {}", l.reference, l.detail)).collect()
}
fn text(u: &SchematicUpdate) -> String {
    u.sheets.iter().flat_map(|s| &s.1).map(Sexpr::compact).collect::<Vec<_>>().join("\n")
}

fn one(more: &str, fp: &str) -> Case {
    Case { sheets: vec![("p.kicad_sch", symbol("R", "10 10 0", "1k", "a", &[("/top", "R1", 1)], more))], board: fp.into(), nets: vec![] }
}

#[test]
fn a_symbol_takes_over_what_its_footprint_says() {
    let more = r#"(property "Datasheet" "~" (at 0 0 0)) (property "MPN" "X" (at 0 0 0)) (property "Old" "1" (at 0 0 0)) (property private "Mine" "1" (at 0 0 0)) (property "Var" "${VALUE}" (at 0 0 0))"#;
    let fields = r#"(property "Datasheet" "") (property "Description" "") (property "MPN" "Y") (property "New" "2") (property "Sheetfile" "z") (property "Var" "1k") (attr smd dnp exclude_from_bom)"#;
    let same = one(more, &footprint("R1", "1k", "/a", &fields.replace("\"Y\"", "\"X\"").replace("(property \"New\" \"2\")", "(property \"Old\" \"1\")")).replace(" (attr smd)", "").replace(" dnp exclude_from_bom", ""));
    let u = same.all();
    assert!(u.lines.is_empty() && u.sheets.is_empty() && u.warnings.is_empty(), "{:?} {:?}", u.lines, u.warnings);

    let case = one(more, &footprint("R7", "2k", "/a", fields).replace("(attr smd) ", "").replace("L:F", "L:G"));
    let u = case.all();
    assert_eq!(told(&u), [
        "R1 becomes R7",
        "R1 L:F → L:G",
        "R1 1k → 2k",
        "R1 do not populate on",
        "R1 exclude from bill of materials on",
        "R1 MPN X → Y",
        "R1 new field New 2",
        "R1 without the field Old",
    ]);
    let now = text(&u);
    for part in [r#"(reference "R7")"#, r#""Reference" "R7""#, r#""Value" "2k""#, r#""Footprint" "L:G""#, "(dnp yes)", "(in_bom no)", r#""New" "2" (at 10 10 0) (hide yes)"#, "private \"Mine\"", "${VALUE}"] {
        assert!(now.contains(part), "{part} in {now}");
    }
    assert!(!now.contains("\"Old\""));
    assert!(u.warnings[0].contains("Old (1)"), "{:?}", u.warnings);
    let off = BackOptions { relink: false, references: false, footprints: false, values: false, nets: false, attributes: false, fields: false, units: false, pins: false };
    assert!(case.plan(off).lines.is_empty());
}

#[test]
fn copies_of_a_sheet_have_their_own_references_and_one_value() {
    let block = |id: &str, y: u32| format!(r#"(sheet (at 50 {y}) (size 10 10) (uuid "{id}") (property "Sheetname" "{id}") (property "Sheetfile" "c.kicad_sch"))"#);
    let case = |a: &str, b: &str| Case {
        sheets: vec![
            ("p.kicad_sch", block("s", 10) + &block("t", 30)),
            ("c.kicad_sch", symbol("R", "10 10 0", "1k", "a", &[("/top/s", "R1", 1), ("/top/t", "R2", 1)], "")),
        ],
        board: footprint("R2", a, "/s/a", "") + &footprint("R1", b, "/t/a", ""),
        nets: vec![],
    };
    let u = case("2k", "2k").all();
    assert_eq!(told(&u), ["R1 becomes R2", "R2 becomes R1", "R1, R2 1k → 2k"], "{:?}", u.warnings);
    assert!(text(&u).contains(r#"(path "/top/s" (reference "R2") (unit 1)) (path "/top/t" (reference "R1")"#), "{}", text(&u));
    let u = case("2k", "3k").all();
    assert_eq!(told(&u).len(), 2);
    assert!(u.warnings[0].contains("different values"), "{:?}", u.warnings);
}

#[test]
fn a_reference_that_another_part_keeps_is_refused() {
    let at = |r: &'static str, id: &'static str| symbol("R", "10 10 0", "1k", id, &[("/top", r, 1)], "");
    let mut case = Case { sheets: vec![("p.kicad_sch", at("R1", "a") + &at("R2", "b") + &at("R3", "c"))], board: footprint("R2", "1k", "/a", "") + &footprint("R3", "1k", "/b", ""), nets: vec![] };
    // R3 is not on the board and keeps its name, so R2 does, so R1 does.
    let u = case.all();
    assert!(u.lines.is_empty(), "{:?}", u.lines);
    assert_eq!(u.warnings.iter().filter(|w| w.contains("stays: another part")).count(), 2, "{:?}", u.warnings);
    assert!(u.warnings.iter().any(|w| w.starts_with("Not on the board: R3")));
    case.board += &footprint("R1", "1k", "/c", "");
    assert_eq!(told(&case.all()), ["R1 becomes R2", "R2 becomes R3", "R3 becomes R1"]);
}

#[test]
fn a_footprint_is_linked_again_by_its_reference() {
    let case = one("", &footprint("R1", "2k", "/old", ""));
    let u = case.all();
    assert!(u.lines.is_empty() && u.warnings[0].contains("not in the schematic: R1"));
    let u = case.plan(BackOptions { relink: true, ..Default::default() });
    assert_eq!(told(&u), ["R1 the footprint is linked to the symbol on /", "R1 1k → 2k"]);
    assert_eq!(word(&u.board[0], "path"), "/a");
    assert_eq!(word(&u.board[0], "sheetfile"), "p.kicad_sch");
}

#[test]
fn relinking_uses_the_shown_sheet_name_and_the_original_uuid_path() {
    let case = Case {
        sheets: vec![
            ("p.kicad_sch", r#"(sheet (at 50 10) (size 10 10) (uuid "s") (property "Sheetname" "${TV}s") (property "Sheetfile" "c.kicad_sch"))"#.into()),
            ("c.kicad_sch", symbol("R", "10 10 0", "1k", "a", &[("/top/s", "R1", 1)], "")),
        ],
        board: footprint("R1", "1k", "/old", ""),
        nets: vec![],
    };
    let u = case.with_variables(BackOptions { relink: true, ..Default::default() }, [("TV".into(), "seven".into())].into());
    assert_eq!(word(&u.board[0], "sheetname"), "/sevens/");
    assert_eq!(word(&u.board[0], "path"), "/s/a");
    assert_eq!(told(&u), ["R1 the footprint is linked to the symbol on /sevens/"]);
}

#[test]
fn units_change_places_before_any_label_does() {
    let label = |t: &str, y: u32| format!(r#"(label "{t}" (at 10 {y} 0) (uuid "{t}"))"#);
    let q = |y: u32, id: &str, unit: u32| symbol("Q", &format!("10 {y} 0"), "Q", id, &[("/top", "U1", unit)], "");
    let mut case = Case {
        sheets: vec![("p.kicad_sch", q(10, "a", 1) + &q(20, "b", 2) + &label("X", 10) + &label("Y", 20))],
        board: footprint("U1", "Q", "/a", &(pad("1", "/Y") + &pad("2", "/X"))),
        nets: vec![("U1", "1", "/X"), ("U1", "2", "/Y")],
    };
    let u = case.all();
    assert_eq!(told(&u), ["U1 unit B becomes unit A", "U1 unit A becomes unit B"].into_iter().rev().collect::<Vec<_>>());
    assert!(!text(&u).contains("label") && text(&u).contains(r#"(reference "U1") (unit 2)"#), "{}", text(&u));
    let labels = case.plan(BackOptions { units: false, ..Default::default() });
    assert_eq!(told(&labels), ["X → Y, on 1 label", "Y → X, on 1 label"]);
    // No order of the units explains this.
    case.board = footprint("U1", "Q", "/a", &(pad("1", "/Y") + &pad("2", "/Z")));
    assert_eq!(told(&case.all()), ["X → Y, on 1 label", "Y → Z, on 1 label"]);
    // Two sheets may each have a net of one short name.
    let exchanged = ["U1 unit A becomes unit B", "U1 unit B becomes unit A"];
    for (nets, board, want) in [(["/A/D", "/A/Q"], ["/B/Q", "/B/D"], false), (["/A/D", "/B/D"], ["/B/D", "/A/D"], true)] {
        case.nets = vec![("U1", "1", nets[0]), ("U1", "2", nets[1])];
        case.board = footprint("U1", "Q", "/a", &(pad("1", board[0]) + &pad("2", board[1])));
        assert_eq!(told(&case.all()) == exchanged, want, "{nets:?} {board:?}");
    }
}

#[test]
fn pins_change_places_before_any_label_does() {
    let label = |t: &str, x: &str| format!(r#"(label "{t}" (at {x} 10 0) (uuid "{t}"))"#);
    let sheet = |paths: &[(&str, &str, u32)]| symbol("R", "10 10 0", "1k", "a", paths, "") + &label("X", "4.92") + &label("Y", "15.08");
    let mut case = Case {
        sheets: vec![("p.kicad_sch", sheet(&[("/top", "R1", 1)]) + &symbol("R", "10 30 0", "1k", "b", &[("/top", "R2", 1)], ""))],
        board: footprint("R1", "1k", "/a", &(pad("1", "/Y") + &pad("2", "/X"))),
        nets: vec![("R1", "1", "/X"), ("R1", "2", "/Y")],
    };
    let how = BackOptions { pins: true, ..Default::default() };
    // Only when asked to, as it changes the symbol's drawing.
    assert_eq!(told(&case.all()), ["X → Y, on 1 label", "Y → X, on 1 label"]);
    let u = case.plan(how);
    assert_eq!(told(&u), ["R1 pins 1 and 2 change places"]);
    let all = text(&u);
    assert!(all.contains(r#"(symbol (lib_name "R_1") (lib_id "R")"#) && !all.contains("(label") && !all.contains("\"R2\""), "{all}");
    let def = u.sheets[0].1.iter().find(|n| n.get("lib_id").is_none()).unwrap();
    let ends: Vec<_> = def.get("symbol").unwrap().all("pin").map(|p| (word(p, "number"), p.get("at").unwrap().compact())).collect();
    assert_eq!((def.arg(0), def.get("symbol").unwrap().arg(0)), ("R_1".into(), "R_1_1_1".into()));
    assert_eq!(ends, [("1".into(), "(at 5.08 0 180)".into()), ("2".into(), "(at -5.08 0 0)".into())]);
    // Not a mutual exchange: the label changes.
    case.board = footprint("R1", "1k", "/a", &(pad("1", "/Y") + &pad("2", "/Z")));
    assert_eq!(told(&case.plan(how)), ["X → Y, on 1 label", "Y → Z, on 1 label"]);
    // Nets of two sheets with one short name are two nets: these are no exchange,
    case.nets = vec![("R1", "1", "/A/D"), ("R1", "2", "/A/Q")];
    case.board = footprint("R1", "1k", "/a", &(pad("1", "/B/Q") + &pad("2", "/B/D")));
    assert!(case.plan(how).lines.iter().all(|l| l.kind != BackKind::Pin));
    // and these are one.
    case.nets = vec![("R1", "1", "/A/D"), ("R1", "2", "/B/D")];
    case.board = footprint("R1", "1k", "/a", &(pad("1", "/B/D") + &pad("2", "/A/D")));
    assert_eq!(told(&case.plan(how)), ["R1 pins 1 and 2 change places"]);
}

fn wire(id: &str, pts: &str) -> String {
    format!(r#"(wire (pts {pts}) (uuid "{id}"))"#)
}
/// R1 and R2 side by side, each with a wire of its own to pin 2 that has the label A.
fn pair(more: &str, board: [&str; 2]) -> Case {
    let r = |r: &'static str, id: &'static str, y: u32| symbol("R", &format!("10 {y} 0"), "1k", id, &[("/top", r, 1)], "");
    let label = |id: &str, y: u32| format!(r#"(label "A" (at 17 {y} 0) (uuid "{id}"))"#);
    let run = |id: &str, y: u32| wire(id, &format!("(xy 15.08 {y}) (xy 20 {y})"));
    Case {
        sheets: vec![("p.kicad_sch", r("R1", "a", 10) + &r("R2", "b", 20) + &run("w", 10) + &run("v", 20) + &label("l", 10) + &label("m", 20) + more)],
        board: footprint("R1", "1k", "/a", &pad("2", board[0])) + &footprint("R2", "1k", "/b", &pad("2", board[1])),
        nets: vec![("R1", "1", "unconnected-(R1-Pad1)"), ("R1", "2", "/A"), ("R2", "2", "/A")],
    }
}

#[test]
fn a_net_is_renamed_on_all_its_labels_or_on_the_wire_that_left() {
    assert!(pair("", ["/A", "/A"]).all().lines.is_empty());
    let u = pair("", ["/B", "/B"]).all();
    assert_eq!(told(&u), ["A → B, on 2 labels"]);
    let u = pair("", ["/A", "/B"]).all();
    assert_eq!(told(&u), ["A → B, on 1 label"]);
    assert!(text(&u).contains(r#"(label "B" (at 17 20 0)"#), "{}", text(&u));
    // One wire cannot have two names.
    let joined = pair(&wire("j", "(xy 20 10) (xy 20 20)"), ["/A", "/B"]).all();
    assert!(joined.lines.is_empty() && joined.warnings[0].contains("one wire here"), "{:?}", joined.warnings);
    // A wire that only crosses joins nothing.
    let crossed = pair(&wire("x", "(xy 18 5) (xy 18 25)"), ["/A", "/B"]).all();
    assert_eq!(told(&crossed), ["A → B, on 1 label"]);
}

#[test]
fn what_a_label_cannot_rename_is_said() {
    let power = symbol("G", "20 10 0", "A", "g", &[("/top", "#PWR1", 1)], "");
    let u = pair(&power, ["/B", "/B"]).all();
    assert!(u.lines.is_empty() && u.warnings[0].contains("power symbol"), "{:?}", u.warnings);
    let u = pair("(bus_entry (at 20 10) (size 2 2) (uuid \"e\"))", ["/B", "/B"]).all();
    assert!(u.lines.is_empty() && u.warnings[0].contains("part of a bus"), "{:?}", u.warnings);
    let u = pair("", ["Net-(R9-Pad1)", "/A"]).all();
    assert!(u.lines.is_empty() && u.warnings[0].contains("made-up"), "{:?}", u.warnings);
}

#[test]
fn a_net_without_a_name_gets_a_label_at_its_first_pin() {
    let mut case = one("", &footprint("R1", "1k", "/a", &(pad("1", "/IN") + &pad("2", "Net-(R1-Pad2)"))));
    case.nets = vec![("R1", "1", "Net-(R1-Pad1)"), ("R1", "2", "Net-(R1-Pad2)")];
    let u = case.all();
    assert_eq!(told(&u), ["Net-(R1-Pad1) → IN, a label at R1 pin 1"]);
    let now = text(&u);
    assert!(now.starts_with(r#"(label "IN" (at 4.92 10 180) (effects (font (size 1.27 1.27)) (justify right bottom)) (uuid "#), "{now}");
}

#[test]
fn a_name_that_runs_through_sheets_changes_on_both_sides() {
    let block = |id: &str, y: u32| {
        format!(r#"(sheet (at 50 {y}) (size 10 10) (uuid "{id}") (property "Sheetname" "{id}") (property "Sheetfile" "c.kicad_sch") (pin "IN" input (at 50 {}) (uuid "{id}p")))"#, y + 5)
    };
    let inside = |paths: &[(&str, &str, u32)]| symbol("R", "10 10 0", "1k", "a", paths, "") + r#"(hierarchical_label "IN" (shape input) (at 4.92 10 180) (uuid "h"))"#;
    let nets = vec![("R1", "1", "/s/IN"), ("R2", "1", "/t/IN")];
    let single = Case {
        sheets: vec![("p.kicad_sch", block("s", 10)), ("c.kicad_sch", inside(&[("/top/s", "R1", 1)]))],
        board: footprint("R1", "1k", "/s/a", &pad("1", "/s/EN")),
        nets: nets.clone(),
    };
    let u = single.all();
    assert_eq!(told(&u), ["IN → EN, on 2 labels"]);
    assert!(text(&u).contains(r#"(pin "EN" input"#) && text(&u).contains(r#"(hierarchical_label "EN""#));
    let both = |other: &str| {
        Case {
            sheets: vec![("p.kicad_sch", block("s", 10) + &block("t", 30)), ("c.kicad_sch", inside(&[("/top/s", "R1", 1), ("/top/t", "R2", 1)]))],
            board: footprint("R1", "1k", "/s/a", &pad("1", "/s/EN")) + &footprint("R2", "1k", "/t/a", &pad("1", other)),
            nets: nets.clone(),
        }
        .all()
    };
    assert_eq!(both("/t/EN").lines.len(), 1);
    assert!(text(&both("/t/EN")).matches("\"EN\"").count() == 3);
    let split = both("/t/IN");
    assert!(split.lines.is_empty() && split.sheets.is_empty() && split.warnings[0].contains("more than once"), "{:?}", split.warnings);
}

/// Written on the sheet and saved, both editors find the board's nets. KICAD_TEST_OUT keeps it for KiCad.
#[test]
#[ignore = "requires the real Blood library; KICAD_TEST_OUT is a folder"]
fn exchanged_pins_give_the_boards_nets() {
    let folder = PathBuf::from(std::env::var_os("KICAD_TEST_OUT").unwrap()).join("pins");
    fs::create_dir_all(&folder).unwrap();
    let u = |n: u32| format!("30000000-0000-4000-8000-{n:012}");
    let effects = "(effects (font (size 1.27 1.27)))";
    let pin = |n: u32, x: f64, turn: u32| format!(r#"(pin passive line (at {x} 0 {turn}) (length 1.27) (name "" {effects}) (number "{n}" {effects}))"#);
    let part = |n: u32, r: &str, y: u32, turn: u32| format!(
        r#"(symbol (lib_id "T:R") (at 100 {y} {turn}) (unit 1) (body_style 1) (exclude_from_sim no) (in_bom yes) (on_board yes) (in_pos_files yes) (dnp no) (uuid "{}")
        (property "Reference" "{r}" (at 100 {y} 0) {effects}) (property "Value" "1k" (at 100 {y} 0) {effects}) (property "Footprint" "" (at 100 {y} 0) {effects})
        (pin "1" (uuid "{}")) (pin "2" (uuid "{}")) (instances (project "pins" (path "/{}" (reference "{r}") (unit 1)))))"#, u(n), u(n + 1), u(n + 2), u(1));
    let label = |n: u32, t: &str, x: f64, y: f64| format!(r#"(label "{t}" (at {x} {y} 0) (effects (font (size 1.27 1.27)) (justify left bottom)) (uuid "{}"))"#, u(n));
    let sheet = format!(
        r#"(kicad_sch (version 20260306) (generator "eeschema") (generator_version "10.0") (uuid "{}") (paper "A4")
        (lib_symbols (symbol "T:R" (exclude_from_sim no) (in_bom yes) (on_board yes) (in_pos_files yes) (duplicate_pin_numbers_are_jumpers no) (property "Reference" "R" (at 0 0 0) {effects}) (property "Value" "R" (at 0 0 0) {effects}) (symbol "R_1_1" {} {}) (embedded_fonts no)))
        {} {} {} {} {} {} (sheet_instances (path "/" (page "1"))) (embedded_fonts no))"#,
        u(1), pin(1, -5.08, 0), pin(2, 5.08, 180), part(10, "R1", 50, 0), part(20, "R2", 80, 90),
        label(30, "X", 94.92, 50.), label(31, "Y", 105.08, 50.), label(32, "X", 100., 85.08), label(33, "Y", 100., 74.92));
    let root = folder.join("pins.kicad_sch");
    fs::write(&root, sheet).unwrap();
    fs::write(folder.join("pins.kicad_pro"), "{}").unwrap();
    let fp = |r: &str, n: u32, nets: [&str; 2]| footprint(r, "1k", &format!("/{}", u(n)), &(pad("1", nets[0]) + &pad("2", nets[1]))).replace("L:F", "");
    let board = format!("(kicad_pcb {} {})", fp("R1", 10, ["/Y", "/X"]), fp("R2", 20, ["/Y", "/X"]));
    let before = nets_of(&root);
    let options = BackOptions { pins: true, footprints: false, attributes: false, fields: false, ..Default::default() };
    let tree = HierarchyTree::from_root(&root).unwrap();
    let plan = plan_back_annotation(&tree.root_file, &board, options).unwrap();
    assert_eq!(told(&plan), ["R1 pins 1 and 2 change places", "R2 pins 1 and 2 change places"], "{:?}", plan.warnings);
    let mut doc = crate::engine::Document::open(&root).unwrap();
    let was = doc.text().unwrap();
    doc.rewrite("Test", &plan.sheets[0].1).unwrap();
    doc.save().unwrap();
    // Both share one new drawing.
    let now = sexpr::parse(&doc.text().unwrap()).unwrap();
    assert_eq!(now.get("lib_symbols").unwrap().all("symbol").map(|s| s.arg(0)).collect::<Vec<_>>(), ["T:R", "R_1"]);
    let after = nets_of(&root);
    for r in ["R1", "R2"] {
        for (a, b) in [("1", "2"), ("2", "1")] {
            assert_eq!(after[&(r.to_owned(), a.to_owned())], before[&(r.to_owned(), b.to_owned())]);
        }
    }
    assert!(plan_back_annotation(&tree.root_file, &board, options).unwrap().lines.is_empty());
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == was);
}

fn copy_of(root: &Path, tree: &HierarchyTree, u: &SchematicUpdate, to: &Path) -> PathBuf {
    let from = root.parent().unwrap();
    for file in tree.unique_files() {
        let mut sheet = sexpr::parse(&fs::read_to_string(&file).unwrap()).unwrap();
        for new in u.sheets.iter().filter(|s| s.0 == file).flat_map(|s| &s.1) {
            let old = sheet.items_mut().iter_mut().find(|i| i.get("uuid").is_some() && i.get("uuid") == new.get("uuid"));
            match old {
                Some(old) => *old = new.clone(),
                None => sheet.items_mut().push(new.clone()),
            }
        }
        let out = to.join(file.strip_prefix(from).unwrap());
        fs::create_dir_all(out.parent().unwrap()).unwrap();
        fs::write(out, sheet.to_file()).unwrap();
    }
    fs::copy(root.with_extension("kicad_pro"), to.join(root.file_name().unwrap()).with_extension("kicad_pro")).unwrap();
    to.join(root.file_name().unwrap())
}
fn nets_of(root: &Path) -> BTreeMap<(String, String), String> {
    let (_, nodes) = read_netlist(&schematic(root).unwrap().netlist, root.parent().unwrap()).unwrap();
    nodes.into_iter().map(|(pin, n)| (pin, n.net)).collect()
}

#[test]
#[ignore = "requires KICAD_TEST_BOARD beside its whole schematic, OUT as an empty folder, and the real Blood library"]
fn a_real_board_gives_its_names_back() {
    let file = PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap());
    let to = PathBuf::from(std::env::var_os("OUT").unwrap());
    let root = file.with_extension("kicad_sch");
    let tree = HierarchyTree::from_root(&root).unwrap();
    let text = fs::read_to_string(&file).unwrap();
    let began = std::time::Instant::now();
    let u = plan_back_annotation(&tree.root_file, &text, BackOptions::default()).unwrap();
    println!("note: as it is, {} lines, {} warnings in {:?}", u.lines.len(), u.warnings.len(), began.elapsed());
    u.lines.iter().take(12).for_each(|l| println!("note:   {l:?}"));
    u.warnings.iter().for_each(|w| println!("note:   {w}"));

    // Every net that has a name gets another one.
    let before = nets_of(&root);
    let mut board = sexpr::parse(&text).unwrap();
    let new = |net: &str| if net.is_empty() || made_up(net) { net.to_owned() } else { format!("{net}_Z") };
    for fp in board.items_mut().iter_mut().filter(|f| f.key() == "footprint") {
        for pad in fp.items_mut().iter_mut().filter(|p| p.key() == "pad") {
            let net = word(pad, "net");
            if !net.is_empty() {
                pad.set(list("net", [quote(&new(&net))]));
            }
        }
    }
    let options = BackOptions { references: false, footprints: false, values: false, attributes: false, fields: false, ..Default::default() };
    let u = plan_back_annotation(&tree.root_file, &board.compact(), options).unwrap();
    println!("note: renamed, {} lines, {} warnings", u.lines.len(), u.warnings.len());
    u.warnings.iter().for_each(|w| println!("note:   {w}"));
    let after = nets_of(&copy_of(&root, &tree, &u, &to));
    assert_eq!(before.keys().collect::<Vec<_>>(), after.keys().collect::<Vec<_>>());
    let (mut to_new, mut to_old) = (BTreeMap::new(), BTreeMap::new());
    let (mut renamed, mut kept) = (BTreeSet::new(), BTreeSet::new());
    for (pin, old) in &before {
        let now = &after[pin];
        // The same pins are on one net as before.
        assert_eq!(to_new.entry(old).or_insert(now), &now, "{old}");
        assert_eq!(to_old.entry(now).or_insert(old), &old, "{now}");
        if !made_up(old) {
            if short(now) == new(short(old)) { renamed.insert(old) } else { kept.insert(old) };
        }
    }
    println!("note: {} nets renamed, {} kept: {kept:?}", renamed.len(), kept.len());
    for net in kept {
        assert!(u.warnings.iter().any(|w| w.starts_with(&format!("{} is ", short(net)))), "nothing said of {net}");
    }
}
