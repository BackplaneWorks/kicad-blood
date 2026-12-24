use super::*;
use crate::editors::tools::Edit;

const LEVEL: Ratios = Ratios { offset: 0.15, label: 0.375, line: 1524 };
fn node(s: &str) -> Sexpr {
    sexpr::parse(s).unwrap()
}
fn became(s: &str, to: Becomes) -> Sexpr {
    become_other(&node(s), to, 1.27, 1.27, &LEVEL).unwrap().unwrap()
}
const LOCAL: Becomes = Becomes::Label(LabelKind::Local);
const GLOBAL: Becomes = Becomes::Label(LabelKind::Global);
const HIER: Becomes = Becomes::Label(LabelKind::Hier);
const FLAG: Becomes = Becomes::Label(LabelKind::Flag);

#[test]
fn labels_change_into_one_another() {
    let local = r#"(label "A{slash}B" (at 10 20 90) (effects (font (size 1 1) (bold yes)) (justify left bottom)) (uuid "a"))"#;
    let n = became(local, GLOBAL);
    assert_eq!((n.key(), n.arg(0).as_str(), n.get("shape").unwrap().arg(0).as_str()), ("global_label", "A{slash}B", "input"));
    assert_eq!((angle(&n), aligned(&n, ACROSS), aligned(&n, UPWARDS)), (270, Some(1), None));
    assert!(n.at(&["effects", "font"]).unwrap().flag("bold"));
    assert!(n.all("property").any(pages));
    // And back as it was, but for its UUID.
    let mut back = become_other(&n, LOCAL, 1.27, 1.27, &LEVEL).unwrap().unwrap();
    back.set(list("uuid", [quote("a")]));
    assert_eq!(back.compact(), node(local).compact());
    // The others point alike.
    let hier = become_other(&n, HIER, 1.27, 1.27, &LEVEL).unwrap().unwrap();
    assert_eq!((angle(&hier), hier.all("property").count()), (270, 0));
    assert!(become_other(&hier, HIER, 1.27, 1.27, &LEVEL).unwrap().is_none());
    assert!(become_other(&node("(wire)"), HIER, 1.27, 1.27, &LEVEL).is_err());
}

#[test]
fn texts_become_names_and_classes() {
    let text = r#"(text "on the/way" (exclude_from_sim no) (at 10 20 90) (effects (font (size 2 2)) (justify right top)) (uuid "a"))"#;
    let n = became(text, LOCAL);
    assert_eq!((n.arg(0).as_str(), angle(&n), aligned(&n, ACROSS)), ("on_the{slash}way", 0, Some(0)));
    assert_eq!(became(&text.replace("on the/way", "M{A B}"), LOCAL).arg(0), "M{A B}");
    let flag = became(text, FLAG);
    assert_eq!(flag.get("property").unwrap().arg(1), "on the/way");
    assert_eq!(became(&flag.compact(), Becomes::Text).arg(0), EMPTY);
    let label = r#"(global_label "A{slash}B" (shape output) (at 10 20 180) (effects (font (size 1 1)) (justify right)) (uuid "a"))"#;
    let n = became(label, Becomes::Text);
    assert_eq!((n.arg(0).as_str(), angle(&n), aligned(&n, ACROSS)), ("A/B", 0, Some(1)));
}

#[test]
fn text_boxes_hold_their_words() {
    for (turn, side) in [(0, "left"), (0, "right"), (90, "left"), (90, "right")] {
        let text = format!(r#"(text "Some words" (at 50 50 {turn}) (effects (font (size 1.27 1.27)) (justify {side})) (uuid "a"))"#);
        let n = became(&text, Becomes::TextBox);
        let ([x, y], [w, h]) = (n.xy("at").unwrap(), n.xy("size").unwrap());
        assert!(x < 50. && y < 50. && x + w > 50. && y + h > 50., "{turn} {side}");
        assert_eq!(w > h, turn == 0);
        // A label out of it starts where the words do, on the grid.
        let back = become_other(&n, LOCAL, 1.27, 1.27, &LEVEL).unwrap().unwrap();
        let p = back.xy("at").unwrap();
        assert!(p.iter().all(|v| ((v / 1.27).round() * 1.27 - v).abs() < 1e-3), "{p:?}");
        assert!((p[0] - 50.).abs() < 1.5 && (p[1] - 50.).abs() < 1.5, "{turn} {side} {p:?}");
        assert_eq!(angle(&back), turn + if side == "right" { 180 } else { 0 });
    }
}

#[test]
fn items_take_each_others_place() {
    let mut a = node(r#"(symbol (lib_id "R") (at 10 10 90) (property "Reference" "R1" (at 12 9 90)))"#);
    let mut b = node(r#"(symbol (lib_id "R") (at 30 10 0) (mirror x) (property "Reference" "R2" (at 31 14 0)))"#);
    let was = [a.compact(), b.compact()];
    swap(&mut a, &mut b).unwrap();
    assert_eq!((a.xy("at"), b.xy("at")), (Some([30., 10.]), Some([10., 10.])));
    assert!(a.get("mirror").is_some() && b.get("mirror").is_none());
    swap(&mut a, &mut b).unwrap();
    assert_eq!([a.compact(), b.compact()], was);
    // Another part keeps its own way.
    let mut c = node(r#"(symbol (lib_id "C") (at 50 10 180))"#);
    swap(&mut a, &mut c).unwrap();
    assert_eq!((angle(&a), angle(&c)), (90, 180));
    let mut arc = node("(arc (start 1 0) (mid 0 1) (end -1 0))");
    assert!(anchor(&arc).unwrap().iter().all(|v| v.abs() < 1e-9));
    let mut dot = node("(junction (at 5 5))");
    swap(&mut arc, &mut dot).unwrap();
    assert_eq!((arc.xy("start"), dot.xy("at")), (Some([6., 5.]), Some([0., 0.])));
}

/// Every label and text of a sheet as every other kind, places swapped, and nets out of every bus.
/// Written to KICAD_TEST_OUT for KiCad to read; undone to the byte.
#[test]
#[ignore = "KICAD_TEST_SHEET, KICAD_TEST_OUT and the real Blood library"]
fn labels_and_buses_of_a_sheet() {
    let path = PathBuf::from(std::env::var_os("KICAD_TEST_SHEET").unwrap());
    let out = PathBuf::from(std::env::var_os("KICAD_TEST_OUT").unwrap());
    let mut doc = Document::open(&path).unwrap();
    let was = doc.text().unwrap();
    let of = |doc: &mut Document, kinds: &[&str]| -> Vec<u64> {
        let tree = sexpr::parse(&doc.text().unwrap()).unwrap();
        let ids: BTreeSet<u64> = doc.scene().unwrap().items().iter().map(|i| i.id).collect();
        let ids: HashMap<String, u64> = ids.into_iter().filter_map(|id| Some((doc.uuid(id).ok()?.to_lowercase(), id))).collect();
        kinds.iter().flat_map(|k| tree.all(k)).filter_map(|n| ids.get(&n.get("uuid")?.arg(0).to_lowercase()).copied()).collect()
    };
    for (i, to) in [LOCAL, GLOBAL, HIER, FLAG, Becomes::Text, Becomes::TextBox].into_iter().enumerate() {
        let ids = of(&mut doc, &["label", "global_label", "hierarchical_label", "netclass_flag", "text", "text_box"]);
        let Ok(made) = doc.apply(&Edit::ChangeText { ids, to, grid: 1.27 }) else { continue };
        println!("{to:?}: {}", made.len());
        fs::write(out.join(format!("to{i}.kicad_sch")), doc.text().unwrap()).unwrap();
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == was, "{to:?}");
    }
    let mut steps = 0;
    for kinds in [&["symbol"][..], &["label"], &["global_label"], &["hierarchical_label"], &["sheet"], &["text"], &["junction", "no_connect"]] {
        let ids: Vec<u64> = of(&mut doc, kinds).into_iter().take(5).collect();
        if ids.len() > 1 {
            doc.apply(&Edit::SwapPlaces { ids }).unwrap();
            steps += 1;
        }
    }
    println!("swapped {steps} kinds");
    fs::write(out.join("swapped.kicad_sch"), doc.text().unwrap()).unwrap();
    // Labels that changed places may name another bus.
    for _ in 0..std::mem::take(&mut steps) {
        doc.undo().unwrap();
    }
    assert!(doc.text().unwrap() == was);
    let mut nets = 0;
    for bus in of(&mut doc, &["bus"]) {
        let Ok((at, inside)) = doc.bus_nets(bus, [0., 0.]) else { continue };
        let size = bus_entry(0.);
        let end = [at[0] + size[0], at[1] + size[1]];
        let to = [end[0] + 5.08, end[1]];
        doc.apply(&Edit::Unfold { at, size, net: inside[0].clone(), label: to, turn: 0., points: vec![end, to] }).unwrap();
        nets += 1;
        steps += 1;
    }
    println!("{nets} nets out of buses");
    fs::write(out.join("unfolded.kicad_sch"), doc.text().unwrap()).unwrap();
    for _ in 0..steps {
        doc.undo().unwrap();
    }
    assert!(doc.text().unwrap() == was);
}
use crate::editors::tools::bus_entry;
