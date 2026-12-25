use super::*;
use crate::editors::sexpr::parse;
use crate::engine::blood::pin_swaps::tests::{label, sheet, wire};
use crate::engine::{Document, is_sheet_field};
use core::prelude::v1::test;
use std::collections::BTreeSet;

fn field(s: &str) -> Sexpr {
    parse(&format!(r#"(property "Value" "hide" {s})"#)).unwrap()
}
#[test]
fn a_quarter_keeps_the_text_readable_as_in_kicad() {
    let turned = |s: &str, back| {
        let mut n = field(s);
        quarter(&mut n, [10., 10.], back).unwrap();
        n.compact()
    };
    let left = "(at 14 10 0) (effects (font (size 1 1)) (justify left bottom))";
    assert_eq!(turned(left, false), field("(at 10 6 90) (effects (font (size 1 1)) (justify left bottom))").compact());
    assert_eq!(turned(left, true), field("(at 10 14 90) (effects (font (size 1 1)) (justify right bottom))").compact());
    let up = "(at 10 6 90) (effects (font (size 1 1)) (justify left))";
    assert_eq!(turned(up, false), field("(at 6 10 0) (effects (font (size 1 1)) (justify right))").compact());
    assert_eq!(turned(up, true), field("(at 14 10 0) (effects (font (size 1 1)) (justify left))").compact());
    assert_eq!(turned("(at 10 6 90)", false), field("(at 6 10 0)").compact(), "one in the middle stays there");
}
#[test]
fn a_field_is_hidden_the_way_its_file_does_it() {
    let mut n = field("(at 1 2 0) (show_name no) (effects (font (size 1 1)))");
    set_hidden(&mut n, true, false);
    assert_eq!(n.compact(), field("(at 1 2 0) (hide yes) (show_name no) (effects (font (size 1 1)))").compact());
    set_hidden(&mut n, false, false);
    assert_eq!(n.compact(), field("(at 1 2 0) (show_name no) (effects (font (size 1 1)))").compact());
    let mut n = field("(at 1 2 0) (effects (font (size 1 1)))");
    set_hidden(&mut n, true, true);
    assert_eq!(n.compact(), field("(at 1 2 0) (effects (font (size 1 1)) (hide yes))").compact());
    let mut n = field("(at 1 2 0) (effects (font (size 1 1)) hide)");
    set_hidden(&mut n, false, true);
    assert_eq!(n.compact(), field("(at 1 2 0) (effects (font (size 1 1)))").compact());
}

#[test]
fn only_a_sheet_is_tied_to_the_file_that_a_field_names() {
    let [sheet, symbol] = ["(sheet)", "(symbol)"].map(|n| parse(n).unwrap());
    assert!(links(&sheet, "Sheetfile") && links(&sheet, "Sheet file") && !links(&sheet, "Sheetname"));
    assert!(!links(&symbol, "Sheetfile") && !links(&symbol, "Sheet file"));
}
#[test]
#[ignore = "requires the real Blood library"]
fn the_file_of_a_sheet_is_not_changed_on_its_text_but_a_part_may_have_such_a_field() {
    let folder = std::env::temp_dir().join(format!("kb-linked-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("l.kicad_sch");
    let font = "(effects (font (size 1.27 1.27)))";
    let inner = |word: &str, n: u32, x: u32| format!(r#"(sheet (at {x} 100) (size 20 10) (stroke (width 0.1) (type solid)) (fill (color 0 0 0 0)) (uuid "50000000-0000-4000-8000-00000000000{n}") (property "Sheetname" "S{n}" (at {x} 99 0) {font}) (property "{word}" "s{n}.kicad_sch" (at {x} 111 0) {font}) (instances (project "swap" (path "/40000000-0000-4000-8000-000000000001" (page "{n}")))))"#);
    let text = sheet(&(inner("Sheetfile", 2, 150) + &inner("Sheet file", 3, 200)));
    let text = text.replacen(r#"(property "Value" "Q" (at 100 50 0)"#, &format!(r#"(property "Sheetfile" "mine" (at 100 60 0) {font}) (property "Value" "Q" (at 100 50 0)"#), 1);
    std::fs::write(&file, &text).unwrap();
    let mut doc = Document::open(&file).unwrap();
    let before = doc.text().unwrap();
    let named = fields(&mut doc, "Sheetfile");
    let (own, linked) = (named[0], [named[1], fields(&mut doc, "Sheet file")[0]]);
    let free = |doc: &mut Document, id: u64| doc.properties(id).unwrap().into_iter().any(|p| p.0 == "Text" && p.2);
    let to = |id: u64| Edit::SetProperty { id, key: "Text".into(), value: "other.kicad_sch".into() };
    for id in linked {
        assert!(!free(&mut doc, id) && doc.apply(&to(id)).is_err());
    }
    assert_eq!(doc.text().unwrap(), before);
    assert!(free(&mut doc, own));
    doc.apply(&to(own)).unwrap();
    assert_eq!(of(&mut doc, own, "Text"), "other.kicad_sch");
    std::fs::remove_dir_all(&folder).unwrap();
}

/// The numbers of the fields of this name, by where they are from the left and the top.
fn fields(doc: &mut Document, name: &str) -> Vec<u64> {
    let ids: BTreeSet<u64> = doc.scene().unwrap().pieces.iter().map(|p| p.1).filter(|id| is_sheet_field(*id)).collect();
    let mut all = vec![];
    for id in ids {
        if of(doc, id, "Name") == name {
            all.push((place_of(doc, id), id));
        }
    }
    all.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    all.into_iter().map(|a| a.1).collect()
}
fn of(doc: &mut Document, id: u64, key: &str) -> String {
    doc.properties(id).unwrap().into_iter().find(|p| p.0 == key).map(|p| p.1).unwrap_or_default()
}
fn place_of(doc: &mut Document, id: u64) -> [f64; 3] {
    ["X", "Y", "Angle"].map(|k| of(doc, id, k).parse().unwrap())
}

#[test]
#[ignore = "requires the real Blood library"]
fn fields_are_picked_moved_turned_hidden_and_set_by_themselves() {
    let folder = std::env::temp_dir().join(format!("kb-fields-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("f.kicad_sch");
    // The first symbol and a global label with a field; one end of a wire on the label.
    let flag = label(31, "global_label", "B", 150., 50.).replace("(uuid", r#"(fields_autoplaced yes) (property "Note" "N1" (at 150 45 0) (effects (font (size 1.27 1.27)) (justify left))) (uuid"#);
    let text = sheet(&(flag + &wire(41, [130., 150.], [50.; 2])));
    let text = text.replacen(r#"(property "Reference" "U1" (at 100 50 0)"#, r#"(fields_autoplaced yes) (property "Reference" "U1" (at 112 40 0)"#, 1).replacen(r#"(property "Value" "Q" (at 100 50 0)"#, r#"(property "Value" "Q" (at 112 45 0)"#, 1);
    std::fs::write(&file, &text).unwrap();
    let mut doc = Document::open(&file).unwrap();
    let before = doc.text().unwrap();
    let scene = doc.scene().unwrap();
    let name = fields(&mut doc, "Reference").into_iter().find(|id| place_of(&mut doc, *id)[1] == 40.).unwrap();
    let value = fields(&mut doc, "Value").into_iter().find(|id| place_of(&mut doc, *id)[1] == 45.).unwrap();
    let note = fields(&mut doc, "Note")[0];
    let part = doc.owner(name).unwrap();
    let flag = doc.owner(note).unwrap();
    assert!(part == doc.owner(value).unwrap() && part != flag);
    assert_eq!(doc.kind(value).unwrap(), ("text".to_owned(), false));

    // On the letters it is the field, just beside them too, and for whoever wants whole items the symbol.
    let on = scene.bounds_of(&[value]).unwrap();
    let middle = [(on[0] + on[2]) / 2., (on[1] + on[3]) / 2.];
    assert_eq!(doc.hits_seen(middle, 0.3, &scene).unwrap(), [value]);
    assert_eq!(doc.hits_seen([on[2] + 0.3, middle[1]], 0.6, &scene).unwrap(), [value]);
    assert_eq!(doc.hit_seen(middle, 0.3, &scene).unwrap(), Some(part));
    assert_eq!(doc.in_place_of_pins(&[value, note]).unwrap(), [value, note]);

    let auto = |doc: &mut Document| doc.text().unwrap().matches("(fields_autoplaced").count();
    assert_eq!(auto(&mut doc), 2);
    let all = |doc: &mut Document, ids: &[u64]| ids.iter().map(|id| place_of(doc, *id)).collect::<Vec<_>>();
    // Hidden, the others keep their numbers, and it comes back with its own.
    doc.apply(&Edit::Delete { ids: vec![name] }).unwrap();
    assert!(fields(&mut doc, "Reference").iter().all(|id| *id != name) && doc.properties(name).is_err());
    assert_eq!(auto(&mut doc), 2, "that is not placing it");
    doc.apply(&Edit::SetProperty { id: value, key: "Text".into(), value: "47k".into() }).unwrap();
    assert_eq!(of(&mut doc, value, "Text"), "47k");
    doc.undo().unwrap();
    doc.undo().unwrap();
    assert_eq!(doc.text().unwrap(), before);
    assert_eq!(of(&mut doc, name, "Text"), "U1");

    // One alone.
    doc.apply(&Edit::Move { ids: vec![value], delta: [2.54, -1.27] }).unwrap();
    assert_eq!((place_of(&mut doc, value), auto(&mut doc)), ([114.54, 43.73, 0.], 1));
    doc.apply(&Edit::Rotate { ids: vec![value], center: [0., 0.], degrees: 90. }).unwrap();
    assert_eq!(place_of(&mut doc, value), [114.54, 43.73, 90.]);
    doc.apply(&Edit::Rotate { ids: vec![value], center: [0., 0.], degrees: 270. }).unwrap();
    assert_eq!(place_of(&mut doc, value), [114.54, 43.73, 0.]);
    doc.apply(&Edit::Flip { ids: vec![note], center: [0., 0.], mirror: Mirror::Horizontal }).unwrap();
    assert_eq!((of(&mut doc, note, "Horizontal alignment"), place_of(&mut doc, note), auto(&mut doc)), ("right".into(), [150., 45., 0.], 0));
    doc.apply(&Edit::Flip { ids: vec![note], center: [0., 0.], mirror: Mirror::Vertical }).unwrap();
    assert_eq!(of(&mut doc, note, "Vertical alignment"), "center", "nothing to turn over, and no step to undo");
    for _ in 0..4 {
        doc.undo().unwrap();
    }
    assert_eq!(doc.text().unwrap(), before);

    // Several turn about the same point, one whose symbol is chosen too goes with that.
    doc.apply(&Edit::Rotate { ids: vec![name, note], center: [110., 40.], degrees: 90. }).unwrap();
    assert_eq!(all(&mut doc, &[name, note]), [[110., 38., 90.], [115., 0., 90.]]);
    doc.undo().unwrap();
    doc.apply(&Edit::Move { ids: vec![part, value, note], delta: [2.54, 0.] }).unwrap();
    assert_eq!(all(&mut doc, &[name, value, note]), [[114.54, 40., 0.], [114.54, 45., 0.], [152.54, 45., 0.]]);
    doc.undo().unwrap();
    // Dragged with a wire: the label on it goes along and takes its field, which is not moved twice.
    for (with, x) in [(vec![flag, note], 152.54), (vec![value, note], 152.54)] {
        doc.apply(&Edit::Drag { ids: with, delta: [2.54, 0.] }).unwrap();
        assert_eq!(place_of(&mut doc, note), [x, 45., 0.]);
        doc.undo().unwrap();
    }
    assert_eq!(doc.text().unwrap(), before);

    // What can be set, and what comes of it.
    for (key, to) in [("Text", "U7"), ("X", "101.6"), ("Y", "38.1"), ("Angle", "90"), ("Horizontal alignment", "right"), ("Vertical alignment", "bottom"), ("Text size", "2"), ("Bold", "yes"), ("Italic", "yes"), ("Text color", "#FF0000"), ("Show name", "yes"), ("Place automatically", "no")] {
        assert!(doc.properties(name).unwrap().iter().any(|p| p.0 == key && p.2), "{key}");
        doc.apply(&Edit::SetProperty { id: name, key: key.into(), value: to.into() }).unwrap();
        assert_eq!(of(&mut doc, name, key), to, "{key}");
    }
    assert_eq!(of(&mut doc, part, "Reference"), "U7");
    if let Ok(out) = std::env::var("KICAD_TEST_OUT") {
        std::fs::write(std::path::Path::new(&out).join("fields.kicad_sch"), doc.text().unwrap()).unwrap();
    }
    for _ in 0..12 {
        doc.undo().unwrap();
    }
    let both = |k: &str, v: &str| [name, note].map(|id| (id, k.to_owned(), v.to_owned())).to_vec();
    doc.apply(&Edit::SetProperties { changes: [both("X", "120"), both("Bold", "yes")].concat() }).unwrap();
    assert_eq!([name, note].map(|id| place_of(&mut doc, id)), [[120., 40., 0.], [120., 45., 0.]]);
    doc.undo().unwrap();
    assert!(doc.apply(&Edit::SetProperty { id: name, key: "Angle".into(), value: "45".into() }).is_err());
    assert!(doc.apply(&Edit::Duplicate { ids: vec![name], delta: [1., 1.], numbers: None }).is_err());
    assert_eq!(doc.text().unwrap(), before);
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
#[ignore = "KICAD_TEST_SHEETS=a.kicad_sch:b.kicad_sch, Blood engine"]
fn fields_of_real_sheets_move_and_nothing_else_does() {
    let sheets = std::env::var("KICAD_TEST_SHEETS").unwrap();
    for file in sheets.split(':') {
        let mut doc = Document::open(std::path::Path::new(file)).unwrap();
        let (before, scene) = (doc.text().unwrap(), doc.scene().unwrap());
        let ids: BTreeSet<u64> = scene.pieces.iter().map(|p| p.1).filter(|id| is_sheet_field(*id)).collect();
        let by: Vec<u64> = ids.iter().copied().step_by(ids.len() / 60 + 1).collect();
        let (mut first, mut slowest) = (0, std::time::Duration::ZERO);
        for &id in &by {
            let said = of(&mut doc, id, "Name") + " " + &of(&mut doc, id, "Text");
            let on = scene.bounds_of(&[id]).unwrap();
            let hits = doc.hits_seen([(on[0] + on[2]) / 2., (on[1] + on[3]) / 2.], 0.3, &scene).unwrap();
            assert!(hits.contains(&id), "{file}: {said}");
            first += (hits[0] == id) as usize;
            let was = place_of(&mut doc, id);
            let start = std::time::Instant::now();
            doc.apply(&Edit::Drag { ids: vec![id], delta: [1.27, 2.54] }).unwrap_or_else(|e| panic!("{file}: {said}: {e}"));
            slowest = slowest.max(start.elapsed());
            let now = place_of(&mut doc, id);
            assert!((now[0] - was[0] - 1.27).abs() < 1e-6 && (now[1] - was[1] - 2.54).abs() < 1e-6, "{file}: {said}: {was:?} {now:?}");
            let text = doc.text().unwrap();
            let lines = |t: &str| t.lines().filter(|l| !l.contains("fields_autoplaced")).map(str::to_owned).collect::<Vec<_>>();
            let changed = lines(&before).into_iter().zip(lines(&text)).filter(|(a, b)| a != b).collect::<Vec<_>>();
            assert!(changed.len() == 1 && lines(&before).len() == lines(&text).len(), "{file}: {said}: {changed:?}");
            doc.undo().unwrap();
            assert!(doc.text().unwrap() == before, "{file}: {said}");
        }
        eprintln!("note: {} of {} fields dragged, {first} are what a click on them takes, slowest {} ms | {file}", by.len(), ids.len(), slowest.as_millis());
    }
}
