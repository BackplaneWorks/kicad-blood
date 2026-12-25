use super::{Class, Look, Looks, css, cut, legible, marks, pattern};
use crate::{editors::sexpr::parse, engine::Document};
use std::path::PathBuf;

#[test]
fn colours_are_read_and_none_is_none() {
    assert_eq!(css("rgb(255, 200, 0)"), Some(0xffc800ff));
    assert_eq!(css("rgba(0, 0, 0, 0.000)"), None);
    assert_eq!(css("red"), None);
    let look = |s: &str| Look::read(&parse(s).unwrap());
    let line = look(r#"(polyline (stroke (width 0.5) (type dash) (color 255 200 0 1)))"#);
    assert_eq!((line.color, line.width, line.style), (Some(0xffc800ff), Some(0.5), Some(1)));
    assert_eq!(look("(wire (stroke (width 0) (type default) (color 0 0 0 0)))"), Look::default());
    assert_eq!(look("(junction (diameter 0) (color 255 200 0 1))").color, Some(0xffc800ff));
}

#[test]
fn a_dark_colour_is_lightened_and_a_light_one_is_kept() {
    assert_eq!(legible(0xffc800), 0xffc800);
    let c = legible(0x333333);
    assert!(c > 0x333333 && c >> 16 == c & 0xff, "{c:06x}");
}

#[test]
fn a_dashed_line_keeps_its_marks_round_a_corner() {
    let m = marks(1, 1., 12., 3.);
    assert_eq!(m, [11., 4.]);
    let parts = cut(&[[0., 0.], [10., 0.], [10., 20.]], &m);
    assert_eq!(parts, [[[0., 0.], [10., 0.]], [[10., 0.], [10., 1.]], [[10., 5.], [10., 16.]]]);
    assert_eq!(cut(&[[0., 0.], [0., 0.]], &m), Vec::<[[f64; 2]; 2]>::new());
}

#[test]
fn a_net_has_what_the_first_of_its_classes_says() {
    let class = |color, wire| Class { color, wire, ..Class::default() };
    let looks = Looks {
        classes: vec![("A".into(), class(None, Some(0.5))), ("B".into(), class(Some(1), Some(1.))), ("Default".into(), class(Some(2), Some(0.1)))],
        patterns: vec![("B".into(), pattern("*/V?").unwrap()), ("B".into(), pattern("CK[0-9]+").unwrap())],
        assigned: [("/P/V1".to_owned(), vec!["A".to_owned()])].into(),
        ..Looks::default()
    };
    assert_eq!(looks.class_of("/P/V1"), class(Some(1), Some(0.5)));
    assert_eq!(looks.class_of("CK12"), class(Some(1), Some(1.)));
    assert_eq!(looks.class_of("CK"), class(Some(2), Some(0.1)));
    assert!(pattern("Net-(U1").unwrap().is_match("Net-(U1"));
}

/// Every net of a netlist by KiCad is in the classes that it says.
#[test]
#[ignore = "requires KICAD_TEST_NETLIST and KICAD_TEST_PROJECT"]
fn classes_are_kicads() {
    let read = |key: &str| std::fs::read(std::env::var_os(key).unwrap()).unwrap();
    let netlist = parse(&String::from_utf8(read("KICAD_TEST_NETLIST")).unwrap()).unwrap();
    let mut looks = Looks::default();
    looks.read_project(&serde_json::from_slice(&read("KICAD_TEST_PROJECT")).unwrap());
    let (mut same, mut others) = (0, vec![]);
    for net in netlist.get("nets").unwrap().all("net") {
        let [name, class] = ["name", "class"].map(|k| net.get(k).unwrap().arg(0));
        let ours = looks.classes_of(&name).map(|c| c.0.as_str()).collect::<Vec<_>>().join(",");
        // KiCad leaves `Default` out where it has nothing to add.
        if ours == class || ours == format!("{class},Default") { same += 1 } else { others.push(format!("{name}: {class} / {ours}")) }
    }
    println!("note: {same} nets as KiCad has them");
    assert!(others.is_empty(), "{others:#?}");
}

/// The class labels on all sheets of a project together put every net in the classes that KiCad's netlist has.
#[test]
#[ignore = "requires KICAD_TEST_NETLIST, KICAD_TEST_PROJECT and the real Blood library"]
fn class_labels_reach_kicads_nets() {
    use crate::engine::Session;
    use std::collections::{BTreeMap, BTreeSet};
    let path = |key: &str| PathBuf::from(std::env::var_os(key).unwrap());
    let project = path("KICAD_TEST_PROJECT");
    let netlist = parse(&std::fs::read_to_string(path("KICAD_TEST_NETLIST")).unwrap()).unwrap();
    let name = project.file_stem().unwrap().to_str().unwrap();
    let root = parse(&std::fs::read_to_string(project.with_extension("kicad_sch")).unwrap()).unwrap().get("uuid").unwrap().arg(0);
    let mut ours = BTreeMap::<String, BTreeSet<String>>::new();
    for sheet in netlist.get("design").unwrap().all("sheet") {
        let file = project.with_file_name(sheet.at(&["title_block", "source"]).unwrap().arg(0));
        let mut doc = super::super::open_doc(&file).unwrap();
        let here = format!("/{root}{}", sheet.get("tstamps").unwrap().arg(0));
        doc.show_copy(name, here.trim_end_matches('/')).unwrap();
        for (net, class) in doc.sheet_nets().unwrap().flags.clone() {
            ours.entry(net).or_default().insert(class);
        }
    }
    let mut theirs = BTreeMap::<String, BTreeSet<String>>::new();
    for net in netlist.get("nets").unwrap().all("net") {
        let [net, classes] = ["name", "class"].map(|k| net.get(k).unwrap().arg(0));
        let classes: BTreeSet<_> = classes.split(',').filter(|c| *c != "Default").map(str::to_owned).collect();
        theirs.insert(net, classes);
    }
    let classed = theirs.values().filter(|c| !c.is_empty()).count();
    let missed: Vec<_> = theirs.iter().filter(|(net, c)| !c.is_empty() && ours.get(*net) != Some(c)).map(|(n, c)| format!("{n}: {c:?}, ours {:?}", ours.get(n))).collect();
    // A bus may name nets that nothing is on, which KiCad does not list.
    let extra: Vec<_> = ours.iter().filter(|(net, _)| theirs.get(*net).is_some_and(|c| c.is_empty())).collect();
    println!("note: {} of {classed} nets", classed - missed.len());
    assert!(missed.is_empty() && extra.is_empty(), "missed {missed:#?}\nextra {extra:#?}");
}

/// What a real sheet looks like, and how long that takes.
#[test]
#[ignore = "requires KICAD_TEST_SHEET and the real Blood library"]
fn a_sheet_has_its_colours() {
    let sheet = PathBuf::from(std::env::var_os("KICAD_TEST_SHEET").unwrap());
    let now = std::time::Instant::now();
    let mut doc = Document::open(&sheet).unwrap();
    println!("note: opened in {:?}", now.elapsed());
    // One copy of a sheet that is used more than once: `project /root/sheet`.
    if let Some((project, path)) = std::env::var("KICAD_TEST_COPY").unwrap_or_default().split_once(' ') {
        doc.show_copy(project, path).unwrap();
    }
    let now = std::time::Instant::now();
    let changed = doc.show_classes().unwrap();
    println!("note: classes {changed} in {:?}", now.elapsed());
    assert!(!doc.show_classes().unwrap());
    // Every line with its colour, to be laid beside KiCad's plot.
    if std::env::var_os("KICAD_TEST_LINES").is_some() {
        for item in doc.scene().unwrap().items() {
            if let crate::canvas::Shape::Line([a, b], [c, d], w) = item.shape {
                println!("LINE {a:.4} {b:.4} {c:.4} {d:.4} {w:.4} {:06x} {}", item.color >> 8, doc.kind(item.id).unwrap().0);
            }
            if let crate::canvas::Shape::Strokes(.., words) = &item.shape {
                let b = item.bounds();
                println!("TEXT {:.3} {:.3} {:06x} {} {words:?}", (b[0] + b[2]) / 2., (b[1] + b[3]) / 2., item.color >> 8, doc.kind(item.id).unwrap().0);
            }
        }
    }
    let mut all = std::collections::BTreeMap::<u32, usize>::new();
    for item in doc.scene().unwrap().items() {
        *all.entry(item.color).or_default() += 1;
    }
    println!("note: {}", all.iter().map(|(c, n)| format!("{c:08x} {n}")).collect::<Vec<_>>().join(", "));
}

#[test]
fn a_body_has_the_looks_of_its_unit_in_order() {
    let lib = parse(r#"(symbol "L:A_1" (symbol "A_1_0_1" (polyline (stroke (width 0) (type dot))) (text "" (at 0 0 0)) (text "T" (at 0 0 0) (effects (font (color 255 200 0 1)))))
        (symbol "A_1_1_1" (pin input line) (circle (stroke (type default) (color 0 255 0 1)) (fill (type outline))) (rectangle (stroke (type default)) (fill (type color) (color 255 255 0 1))))
        (symbol "A_1_2_1" (arc (stroke (type default)) (fill (type none)))))"#).unwrap();
    let one = super::body(&lib, 1, 1).unwrap();
    let [shapes, texts] = &*one;
    assert_eq!(shapes.iter().map(|l| (l.color, l.fill, l.under)).collect::<Vec<_>>(), [
        (None, None, false), (Some(0x00ff00ff), Some(0x00ff00ff), false), (None, Some(0xffff00ff), true)]);
    assert_eq!(shapes[0].style, Some(2));
    assert_eq!(texts.iter().map(|l| l.words).collect::<Vec<_>>(), [Some(0xffc800ff)]);
    let plain = parse(r#"(symbol "B" (symbol "B_1_1" (arc (stroke (width 1) (type solid)) (fill (type background)))))"#).unwrap();
    assert!(super::body(&plain, 1, 1).is_none());
}
