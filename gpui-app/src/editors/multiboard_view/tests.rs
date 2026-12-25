use super::{layout::*, *};
use crate::editors::multiboard::{MbEntry, MbMapping, MbModule, MbPin};

fn module(id: &str, at: [f64; 2], entries: &[&str]) -> MbModule {
    let pin = |n: &str, net: &str| MbPin { number: n.into(), net: net.into(), ..MbPin::default() };
    let entry = |r: &&str| MbEntry { reference: (*r).into(), pins: vec![pin("1", "+5V"), pin("2", "GND")], ..MbEntry::default() };
    MbModule { id: id.into(), at, size: [60., 40.], entries: entries.iter().map(entry).collect(), ..MbModule::default() }
}
fn link(id: &str, a: (&str, &str), b: (&str, &str)) -> MbConnection {
    MbConnection {
        id: id.into(),
        from_module: a.0.into(),
        from_entry: a.1.into(),
        to_module: b.0.into(),
        to_entry: b.1.into(),
        pins: vec![MbMapping { from_pin: "1".into(), to_pin: "1".into(), ..MbMapping::default() }],
        ..MbConnection::default()
    }
}
fn system() -> MbSchematic {
    MbSchematic {
        modules: vec![module("a", [20., 20.], &["J1", "J2"]), module("b", [150., 20.], &["J1"]), module("c", [150., 120.], &["J9"])],
        connections: vec![link("L1", ("a", "J1"), ("b", "J1")), link("L2", ("b", "J1"), ("c", "J9")), link("L3", ("a", "gone"), ("b", "J1"))],
        ..MbSchematic::default()
    }
}

#[test]
fn boards_are_as_high_as_their_connectors_need() {
    let s = system();
    assert_eq!(height(&s.modules[0]), 54.);
    assert_eq!(height(&s.modules[1]), 40.);
    assert_eq!(port(&s.modules[0], 1, true), [80., 57.]);
}

#[test]
fn connections_leave_towards_each_other_and_beside_a_column() {
    let (s, eye) = (system(), Eye { zoom: 1., pan: [0., 0.] });
    let across = ends(&s, &s.connections[0]).unwrap();
    assert_eq!((across.from, across.to, across.column), ((0, 0, true), (1, 0, false), false));
    let column = ends(&s, &s.connections[1]).unwrap();
    assert!(column.column && column.from.2 && column.to.2);
    let r = route(&s, 1, &eye).unwrap();
    assert_eq!(r, [[210., 42.], [246., 42.], [246., 142.], [210., 142.]]);
    // One whose connector is gone is not drawn, and stops nothing else.
    assert!(ends(&s, &s.connections[2]).is_none() && route(&s, 2, &eye).is_none());
    assert_eq!(bounds(&s).unwrap()[2], 258.);
}

#[test]
fn fitting_and_zooming_keep_what_is_looked_at() {
    let s = system();
    let eye = Eye::fit(&s, [1000., 700.]);
    let [x, y, r, b] = bounds(&s).unwrap();
    let ([x0, y0], [x1, y1]) = (eye.to([x, y]), eye.to([r, b]));
    assert!(x0 >= 0. && y0 >= 0. && x1 <= 1000. && y1 <= 700.);
    let mut near = eye;
    near.zoom_at([300., 200.], 1.7);
    let (was, is) = (eye.from([300., 200.]), near.from([300., 200.]));
    assert!((was[0] - is[0]).abs() < 1e-9 && (was[1] - is[1]).abs() < 1e-9);
    // A small window shows all of it as well.
    let (small, all) = (Eye::fit(&s, [190., 200.]), layout::bounds(&s).unwrap());
    let (a, b) = (small.to([all[0], all[1]]), small.to([all[2], all[3]]));
    assert!(a[0] >= 0. && a[1] >= 0. && b[0] <= 190. && b[1] <= 200., "{a:?} {b:?}");
    assert_eq!(Eye::fit(&MbSchematic::default(), [10., 10.]), Eye::default());
}

#[test]
fn what_is_under_the_pointer() {
    let (s, eye) = (system(), Eye { zoom: 2., pan: [0., 0.] });
    let at = |x: f64, y: f64| under(&s, &eye, eye.to([x, y]));
    assert_eq!(at(80., 42.), Some(Under::Port(0, 0)));
    assert_eq!(at(50., 57.), Some(Under::Entry(0, 1)));
    assert_eq!(at(50., 25.), Some(Under::Module(0)));
    assert_eq!(at(228., 90.), Some(Under::Link(1)));
    assert_eq!(at(120., 200.), None);
}

#[test]
fn names_of_connections_keep_clear_of_each_other() {
    let mut s = system();
    s.connections = (0..4).map(|i| link(&format!("L{i}"), ("a", "J1"), ("b", "J1"))).collect();
    let (eye, area) = (Eye { zoom: 3., pan: [0., 0.] }, [900., 700.]);
    let mut taken: Vec<Label> = vec![];
    for i in 0..4 {
        let l = label(&s, i, &eye, 8, area, &taken).unwrap();
        assert!(taken.iter().all(|t| l[1] >= t[3] || l[3] <= t[1]), "{l:?} over {taken:?}");
        taken.push(l);
    }
    // Boards too near each other leave no room for a name.
    s.modules[1].at = [90., 20.];
    assert!(label(&s, 0, &eye, 8, area, &[]).is_none());
}

#[test]
fn a_finding_belongs_to_its_connection_and_pins() {
    let v = |c: &str, a: &str, b: &str, s: &str| MbErcViolation { connection: c.into(), from_pin: a.into(), to_pin: b.into(), severity: s.into(), code: "NET_NAME_CONFLICT".into(), ..MbErcViolation::default() };
    let mut checks = Checks::default();
    checks.erc.violations = vec![v("L1", "1", "1", "error"), v("L1", "2", "2", "info"), v("L2", "1", "1", "warning")];
    assert_eq!((checks.of_link("L1"), checks.of_link("L2"), checks.count("error")), (1, 1, 1));
    assert_eq!(checks.of_pins("L1", "2", "2").map(rule), Some("Auto-net candidate"));
    assert!(checks.of_pins("L2", "2", "2").is_none());
}

/// The public sample, in a folder of its own. `KICAD_BLOOD_LIB` must have the multi-board commands.
fn sample() -> (tempfile::TempDir, PathBuf) {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/multiboard_sample");
    let to = tempfile::tempdir().unwrap();
    for name in ["system.kicad_mbsch", "carrier/carrier", "daughter/daughter"] {
        let files: Vec<String> = if name.contains('/') { ["pcb", "sch", "pro"].iter().map(|e| format!("{name}.kicad_{e}")).collect() } else { vec![name.into()] };
        for f in files {
            std::fs::create_dir_all(to.path().join(&f).parent().unwrap()).unwrap();
            std::fs::copy(from.join(&f), to.path().join(&f)).unwrap();
        }
    }
    let path = to.path().join("system.kicad_mbsch");
    (to, path)
}

#[test]
fn a_changed_board_is_refused_with_what_to_do() {
    let said = refused("Stale child board 'io': file changed on disk since ECO preview");
    assert!(said.starts_with("'io' was changed") && said.contains("Import changes from boards first"));
    assert_eq!(refused("Invalid ECO target: J1"), "Invalid ECO target: J1");
}

#[test]
#[ignore = "needs KICAD_BLOOD_LIB with multi-board commands"]
fn blood_checks_edits_and_compares_what_is_not_saved() {
    let (dir, path) = sample();
    let mut s = read(&path, &std::fs::read_to_string(&path).unwrap()).unwrap();
    let input = |s: &MbSchematic, more: Value| {
        let mut v = json!({ "path": path, "source": s.to_sexpr_text() });
        v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        v
    };
    let clean = Checks::run(&input(&s, json!({}))).unwrap();
    assert!(clean.erc.violations.is_empty(), "{:?}", clean.erc.violations);

    // Reversed pins put power on a signal, though the file on disk knows nothing of it.
    let id = s.connections[0].id.clone();
    let edit = |s: &MbSchematic, e: Value| read(&path, ask("edit", &input(s, json!({ "edits": [e] }))).unwrap()["source"].as_str().unwrap()).unwrap();
    let turned = edit(&s, json!({ "kind": "connection", "action": "reverse", "id": id }));
    let ends = |s: &MbSchematic| s.connections[0].pins.iter().map(|p| p.to_pin.clone()).collect::<Vec<_>>().join("");
    assert_eq!((ends(&s), ends(&turned)), ("1234".into(), "4321".into()));
    let bad = Checks::run(&input(&turned, json!({}))).unwrap();
    assert!(bad.count("error") > 0 && bad.of_link(&id) > 0);
    assert_eq!(edit(&turned, json!({ "kind": "connection", "action": "reverse", "id": id })).connections[0].pins[0].to_pin, "1");

    // The far board gets the net of the system. With a second board to write, one that is open
    // with changes, or changed on disk, keeps both as they were.
    let mut named = s.clone();
    named.connections[0].pins[0].system_net = "MAIN_RAIL".into();
    let found = ask("validate", &input(&named, json!({}))).unwrap();
    let report: MbEcoReport = serde_json::from_str(found["push_diff_json"].as_str().unwrap()).unwrap();
    let ids: Vec<_> = report.actions.iter().map(|a| a.id.clone()).collect();
    let got = ask("push", &input(&named, json!({ "expected_diff_json": found["push_diff_json"], "action_ids": ids }))).unwrap();
    let mut boards = got["boards"].clone();
    let mut stale = named.clone();
    stale.modules.iter_mut().for_each(|m| m.source_hash = "0".into());
    let found_stale = ask("validate", &input(&stale, json!({}))).unwrap();
    let why = ask("push", &input(&stale, json!({ "expected_diff_json": found_stale["push_diff_json"], "action_ids": ids }))).unwrap_err();
    assert!(why.contains("Import changes from boards first"), "{why}");
    let near = dir.path().join("carrier/carrier.kicad_pcb");
    let text = std::fs::read_to_string(&near).unwrap();
    boards.as_array_mut().unwrap().push(json!({ "path": near, "original": text, "text": text.replacen("+3V3", "MAIN_RAIL", 1) }));
    let files: Vec<PathBuf> = boards.as_array().unwrap().iter().map(|b| b["path"].as_str().unwrap().into()).collect();
    assert_eq!(files.len(), 2, "{:?}", report.actions);
    let on_disk = || files.iter().map(|f| std::fs::read_to_string(f).unwrap()).collect::<Vec<_>>();
    let before = on_disk();
    assert!(write_boards(&boards, &files[1..]).unwrap_err().contains("not saved"));
    std::fs::write(&files[1], format!("{}\n", before[1])).unwrap();
    assert!(write_boards(&boards, &[]).unwrap_err().contains("changed on disk"));
    std::fs::write(&files[1], &before[1]).unwrap();
    assert_eq!(on_disk(), before);
    write_boards(&boards, &[]).unwrap();
    assert!(on_disk().iter().all(|t| t.contains("MAIN_RAIL")));
    let again = ask("validate", &input(&read(&path, got["source"].as_str().unwrap()).unwrap(), json!({}))).unwrap();
    let left: MbEcoReport = serde_json::from_str(again["push_diff_json"].as_str().unwrap()).unwrap();
    assert!(left.actions.is_empty(), "{:?}", left.actions);
    for (f, t) in files.iter().zip(&before) {
        std::fs::write(f, t).unwrap();
    }

    // A connector missing here is offered by the board, and taken.
    s.modules[0].entries.clear();
    s.connections.clear();
    let found = ask("validate", &input(&s, json!({}))).unwrap();
    let report: MbEcoReport = serde_json::from_str(found["import_diff_json"].as_str().unwrap()).unwrap();
    assert!(!report.actions.is_empty());
    let ids: Vec<_> = report.actions.iter().map(|a| a.id.clone()).collect();
    let got = ask("import", &input(&s, json!({ "expected_diff_json": found["import_diff_json"], "action_ids": ids }))).unwrap();
    assert_eq!(read(&path, got["source"].as_str().unwrap()).unwrap().modules[0].entries[0].reference, "J1");
    assert!(ask("import", &input(&s, json!({ "expected_diff_json": "", "action_ids": ids }))).is_err());

    // A board already read is found by its file; a new one is read from it.
    s.modules.retain(|m| m.id != "daughter");
    let more = edit(&s, json!({ "kind": "module", "action": "discover", "id": "", "record": dir.path().join("daughter/daughter.kicad_pcb") }));
    let m = more.modules.iter().find(|m| m.id == "daughter").unwrap();
    assert_eq!((m.pcb.as_str(), m.entries.len()), ("daughter/daughter.kicad_pcb", 1));
}

#[test]
fn a_copy_elsewhere_names_the_same_files() {
    let d = std::env::temp_dir().join(format!("kb-mb-saveas-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    // The new folder has a board of the same name, which is not the one meant.
    for f in ["one/a/a.kicad_pcb", "two/deep/a/a.kicad_pcb", "one/sys.kicad_mbasm", "one/b.kicad_pcb"] {
        std::fs::create_dir_all(d.join(f).parent().unwrap()).unwrap();
        std::fs::write(d.join(f), f).unwrap();
    }
    let (old, new) = (d.join("one/sys.kicad_mbsch"), d.join("two/deep/new.kicad_mbsch"));
    let whole = d.join("one/b.kicad_pcb").to_string_lossy().into_owned();
    let mut s = MbSchematic { base: d.join("one"), modules: vec![module("a", [0., 0.], &[]), module("b", [0., 0.], &[])], ..MbSchematic::default() };
    s.modules[0].pcb = "a/a.kicad_pcb".into();
    s.modules[0].schematic = "gone/a.kicad_sch".into();
    s.modules[1].pcb = whole.clone();
    let to = moved_to(&s, &old, &new);
    assert_eq!(to.base, d.join("two/deep"));
    assert_eq!(to.modules[0].pcb, "../../one/a/a.kicad_pcb");
    assert_eq!(std::fs::read_to_string(mb::resolve_rel(&to.base, &to.modules[0].pcb)).unwrap(), "one/a/a.kicad_pcb");
    // One that is not there is still looked for where it was.
    assert_eq!(mb::resolve_rel(&to.base, &to.modules[0].schematic), d.join("one/gone/a.kicad_sch"));
    assert_eq!((to.modules[1].pcb.as_str(), to.modules[0].project.as_str()), (whole.as_str(), ""));
    // The assembly was found by the name the schematic no longer has.
    assert_eq!(to.assembly, "../../one/sys.kicad_mbasm");
    // Beside the old one, every path stays as it was written.
    let beside = moved_to(&s, &old, &d.join("one/new.kicad_mbsch"));
    assert_eq!((beside.modules.clone(), beside.assembly.as_str()), (s.modules.clone(), "sys.kicad_mbasm"));

    assert_eq!(new_file("new", &d.join("two")).unwrap(), d.join("two/new.kicad_mbsch"));
    assert_eq!(new_file("v1.2", &d).unwrap(), d.join("v1.2.kicad_mbsch"));
    // Two names of one file that is not there yet.
    assert!(same_place(&d.join("one/new.kicad_mbsch"), &d.join("two/../one/new.kicad_mbsch")));
    assert!(!same_place(&d.join("one/new.kicad_mbsch"), &d.join("two/new.kicad_mbsch")));
    std::fs::write(&new, "").unwrap();
    for no in ["", "two/", "nowhere/new", "two/deep/new.kicad_mbsch", "two/deep/new"] {
        assert!(new_file(no, &d).is_err(), "{no}");
    }
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn choices_go_between_the_system_and_its_boards() {
    let mut s = system();
    s.base = "/sys".into();
    for m in &mut s.modules {
        m.pcb = format!("{0}/{0}.kicad_pcb", m.id);
        m.schematic = format!("{0}/{0}.kicad_sch", m.id);
    }
    s.connections[0].pins.push(MbMapping { from_pin: "2".into(), to_pin: "".into(), ..MbMapping::default() });
    let from = |project: &str| ProbeEvent { project: Some(project.into()), ..ProbeEvent::default() };

    // A connection is a connector on each board, and a row of it a pin. The board and its schematic share a project.
    let events = lit::of_choice(&s, &lit::Aim::Link("L1".into()), []);
    let said = |e: &ProbeEvent| (e.project.clone().unwrap(), e.references.clone(), e.pins.clone());
    let j1 = || vec!["J1".to_owned()];
    assert_eq!(events.iter().map(said).collect::<Vec<_>>(), [("/sys/a/a.kicad_pro".into(), j1(), vec![]), ("/sys/b/b.kicad_pro".into(), j1(), vec![])]);
    let pin = lit::of_choice(&s, &lit::Aim::None, [(0, 0)]);
    assert_eq!(pin.len(), 2);
    assert_eq!(said(&pin[0]), ("/sys/a/a.kicad_pro".into(), vec![], vec![("J1".into(), "1".into())]));
    // A pin that meets none points at one board only.
    assert_eq!(lit::of_choice(&s, &lit::Aim::None, [(0, 1)]).len(), 1);

    // All chosen rows together come before the connection. Other pins after an edit are other events, and what is
    // gone points at nothing.
    let rows = lit::of_choice(&s, &lit::Aim::Link("L1".into()), [(0, 0), (0, 1)]);
    assert_eq!(rows[0].pins, [("J1".to_owned(), "1".to_owned()), ("J1".into(), "2".into())]);
    assert!(rows.iter().all(|e| e.references.is_empty()));
    let mut turned = s.clone();
    turned.connections[0].pins[0].from_pin = "2".into();
    assert_ne!(lit::of_choice(&turned, &lit::Aim::None, [(0, 0)]), pin);
    for gone in [lit::Aim::Link("L9".into()), lit::Aim::Entry("a".into(), "J9".into())] {
        assert!(lit::of_choice(&s, &gone, []).is_empty());
    }

    // Coming back, both connectors are the connection, one is not.
    let on = lit::lit(&s, &events);
    assert_eq!((on.entries, on.links, on.pins), ([(0, 0), (1, 0)].into(), [0].into(), [].into()));
    let on = lit::lit(&s, &lit::of_choice(&s, &lit::Aim::Entry("b".into(), "J1".into()), []));
    assert_eq!((on.entries, on.links), ([(1, 0)].into(), [].into()));

    // A net of one board lights its connectors there, and the connections and rows that carry it on.
    let net = ProbeEvent { nets: vec!["+5V".into()], ..from("/sys/a/a.kicad_pro") };
    let on = lit::lit(&s, [&net]);
    assert_eq!((on.entries, on.links, on.pins), ([(0, 0), (0, 1)].into(), [0].into(), [(0, 0)].into()));
    // Another design with the same names has nothing to do with it.
    let other = ProbeEvent { references: j1(), ..from("/else/a.kicad_pro") };
    assert_eq!(lit::lit(&s, [&other]), lit::Lit::default());

    // One board in two places is asked once.
    s.modules[1].pcb = s.modules[0].pcb.clone();
    s.modules[1].schematic = s.modules[0].schematic.clone();
    let events = lit::of_choice(&s, &lit::Aim::Link("L1".into()), []);
    assert_eq!(events.iter().map(said).collect::<Vec<_>>(), [("/sys/a/a.kicad_pro".into(), j1(), vec![])]);

    // Also when the two places name it by different paths, for whole connectors and for pins.
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("child/sub")).unwrap();
    s.base = dir.path().to_path_buf();
    for (m, folder, entry) in [(0, "child", "J2"), (1, "child/sub/..", "J3")] {
        s.modules[m].pcb = format!("{folder}/main.kicad_pcb");
        s.modules[m].schematic = format!("{folder}/main.kicad_sch");
        s.modules[m].entries[0].reference = entry.into();
    }
    s.connections[0].from_entry = "J2".into();
    s.connections[0].to_entry = "J3".into();
    let events = lit::of_choice(&s, &lit::Aim::Link("L1".into()), []);
    assert_eq!(events.iter().map(|e| e.references.clone()).collect::<Vec<_>>(), [["J2", "J3"]]);
    let events = lit::of_choice(&s, &lit::Aim::None, [(0, 0)]);
    assert_eq!(events.iter().map(|e| e.pins.clone()).collect::<Vec<_>>(), [[("J2".to_owned(), "1".to_owned()), ("J3".into(), "1".into())]]);
}
