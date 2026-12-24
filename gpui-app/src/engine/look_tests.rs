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
