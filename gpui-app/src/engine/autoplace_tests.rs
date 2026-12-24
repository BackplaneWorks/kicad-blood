//! Symbols whose fields KiCad put in place must come out where they are.
use super::super::back_nets::library;
use super::*;
use crate::editors::sexpr;

#[test]
#[ignore = "requires KICAD_TEST_SHEETS, sheets separated by colons"]
fn fields_go_where_kicad_put_them() {
    let (mut all, mut placed, mut asked, mut since) = (0, 0, 0, 0);
    for path in std::env::var("KICAD_TEST_SHEETS").unwrap().split(':') {
        let tree = sexpr::parse(&String::from_utf8_lossy(&fs::read(path).unwrap())).unwrap();
        let symbols = library(&tree);
        let page = crate::editors::page_settings::parse_page_settings(&String::from_utf8_lossy(&fs::read(path).unwrap())).map(|p| p.dimensions_mm()).unwrap_or((297., 210.));
        for n in tree.all("symbol").filter(|n| n.flag("fields_autoplaced")) {
            let Some(def) = n.get("lib_name").or(n.get("lib_id")).and_then(|l| symbols.get(&l.arg(0))) else { continue };
            let fields = |n: &Sexpr| -> Vec<(Vec<i64>, String)> {
                n.all("property").filter(|f| !hidden(f)).map(|f| {
                    let at = f.get("at").unwrap();
                    ((0..3).map(|i| iu(at.num(i).unwrap_or(0.))).collect(), f.at(&["effects", "justify"]).map(|j| j.compact()).unwrap_or_default())
                }).collect()
            };
            if fields(n).is_empty() {
                continue;
            }
            all += 1;
            let near = |a: &[(Vec<i64>, String)], b: &[(Vec<i64>, String)]| a.iter().zip(b).all(|(a, b)| a.1 == b.1 && a.0.iter().zip(&b.0).all(|(a, b)| (a - b).abs() <= 2));
            let mut one = n.clone();
            arrange(&mut one, def, None);
            if near(&fields(&one), &fields(n)) {
                placed += 1;
                continue;
            }
            let around = things(&tree, &symbols, n.get("uuid").map(|u| u.arg(0)).as_deref());
            let mut two = n.clone();
            arrange(&mut two, def, Some((&around, [page.0, page.1])));
            if near(&fields(&two), &fields(n)) {
                asked += 1;
                continue;
            }
            // Or with a field that has been hidden since.
            let mut then = false;
            for name in ["Value", "Reference", "Footprint"] {
                let mut was = n.clone();
                let Some(f) = was.items_mut().iter_mut().find(|f| f.key() == "property" && f.arg(0) == name && hidden(f)) else { continue };
                f.items_mut().retain(|c| c.key() != "hide");
                if let Some(e) = f.get_mut("effects") {
                    e.items_mut().retain(|c| c.key() != "hide" && c.text() != "hide");
                }
                for around in [None, Some((&around[..], [page.0, page.1]))] {
                    let mut one = was.clone();
                    arrange(&mut one, def, around);
                    if let Some(f) = one.items_mut().iter_mut().find(|f| f.key() == "property" && f.arg(0) == name) {
                        f.items_mut().push(atom("hide"));
                    }
                    then |= near(&fields(&one), &fields(n));
                }
            }
            if then {
                since += 1;
                continue;
            }
            println!("other: {} {} at {} mirror {:?}\n  kicad {:?}\n  placed {:?}\n  asked {:?} | {path}", said(n, "Reference"), n.get("lib_id").unwrap().arg(0), n.get("at").unwrap().compact(), n.get("mirror").map(|m| m.arg(0)), fields(n), fields(&one), fields(&two));
        }
    }
    println!("sum: {all} symbols, {placed} as when placed, {asked} as when asked for, {since} before a field was hidden");
}

fn fields(doc: &mut Document, id: u64) -> (bool, Vec<(String, String)>) {
    let uuid = doc.uuid(id).unwrap();
    let tree = sexpr::parse(&doc.text().unwrap()).unwrap();
    let n = tree.all("symbol").find(|n| n.get("uuid").unwrap().arg(0) == uuid).unwrap();
    let seen = n.all("property").filter(|p| !hidden(p) && !p.arg(1).is_empty());
    (n.flag("fields_autoplaced"), seen.map(|p| (p.arg(1), p.get("at").unwrap().compact())).collect())
}

/// Each edit is one step, and undoing all of them gives the sheet as it was.
#[test]
#[ignore = "requires the real Blood library and KiCad's symbols"]
fn a_placed_symbol_keeps_its_fields_in_order() {
    use crate::editors::tools::{Mirror, Numbers};
    let path = std::env::temp_dir().join(format!("autoplace-{}.kicad_sch", std::process::id()));
    fs::write(&path, r#"(kicad_sch (version 20261130) (generator "eeschema") (generator_version "10.99") (uuid "11111111-1111-4111-8111-111111111111") (paper "A4") (lib_symbols) (sheet_instances (path "/" (page "1"))))"#).unwrap();
    let mut doc = Document::open(&path).unwrap();
    let was = doc.text().unwrap();
    let root = "/11111111-1111-4111-8111-111111111111";
    let numbers = |taken: &[&str], after| Some(Numbers { taken: taken.iter().map(|t| t.to_string()).collect(), copies: vec![(root.into(), after)], ..Default::default() });
    let place = |doc: &mut Document, lib: &str, numbers| doc.apply(&Edit::PlaceSymbol { lib_id: lib.into(), at: [101.6, 101.6], angle: 0., numbers, part: Default::default() }).unwrap()[0];
    let ground = place(&mut doc, "power:GND", numbers(&["#PWR01"], 0));
    assert!(doc.text().unwrap().contains(r##"(reference "#PWR02")"##));
    assert!(fields(&mut doc, ground).0);
    let id = place(&mut doc, "Device:R", numbers(&["R1", "R3"], 100));
    assert_eq!(fields(&mut doc, id).1[0].0, "R101");
    doc.undo().unwrap();
    let id = place(&mut doc, "Device:R", numbers(&["R1", "R3", "RN2"], 0));
    let upright = fields(&mut doc, id);
    assert_eq!(upright, (true, vec![("R2".into(), "(at 104.14 100.3299 0)".into()), ("R".into(), "(at 104.14 102.8699 0)".into())]));
    let turn = Edit::Rotate { ids: vec![id], center: [101.6, 101.6], degrees: 90. };
    doc.apply(&turn).unwrap();
    let lying = fields(&mut doc, id);
    assert!(lying.0 && lying.1 != upright.1, "{lying:?}");
    doc.undo().unwrap();
    assert_eq!(fields(&mut doc, id), upright);
    // A longer value moves nothing here; the field stays KiCad's.
    doc.apply(&Edit::SetProperty { id, key: "Value".into(), value: "4k7".into() }).unwrap();
    assert!(fields(&mut doc, id).0);
    // Something on the right: the fields go elsewhere when asked.
    doc.apply(&Edit::Wire { points: vec![[106.68, 90.17], [106.68, 111.76]], bus: false }).unwrap();
    doc.apply(&Edit::Autoplace { ids: vec![id] }).unwrap();
    let asked = fields(&mut doc, id);
    assert!(asked.0 && asked.1[0].1 != upright.1[0].1, "{asked:?}");
    doc.undo().unwrap();
    // Mirrored, the fields go along and are the person's.
    doc.apply(&Edit::Flip { ids: vec![id], center: [101.6, 101.6], mirror: Mirror::Horizontal }).unwrap();
    assert_eq!(fields(&mut doc, id), (false, vec![("R2".into(), "(at 99.06 100.3299 0)".into()), ("4k7".into(), "(at 99.06 102.8699 0)".into())]));
    doc.check().unwrap();
    while doc.history().last().is_some() {
        doc.undo().unwrap();
    }
    assert!(doc.text().unwrap() == was);
    fs::remove_file(path).unwrap();
}

/// Labels, flags and sheets whose fields KiCad put in place.
#[test]
#[ignore = "requires KICAD_TEST_SHEETS, sheets separated by colons"]
fn labels_and_sheets_are_arranged_as_kicad_does() {
    let mut count = std::collections::BTreeMap::<String, [usize; 2]>::new();
    for path in std::env::var("KICAD_TEST_SHEETS").unwrap().split(':') {
        let text = String::from_utf8_lossy(&fs::read(path).unwrap()).into_owned();
        let tree = sexpr::parse(&text).unwrap();
        let own = fs::read(Path::new(path).with_extension("kicad_pro")).ok().and_then(|v| serde_json::from_slice(&v).ok());
        let beside = || fs::read_dir(Path::new(path).parent().unwrap()).unwrap().flatten().find(|f| f.path().extension().is_some_and(|x| x == "kicad_pro")).and_then(|f| serde_json::from_slice(&fs::read(f.path()).ok()?).ok());
        let ratios = labels::Ratios::of(&own.or_else(beside).unwrap_or_default());
        for n in tree.items().iter().filter(|n| labels::arranges(n) && n.flag("fields_autoplaced") && n.get("property").is_some()) {
            let mut one = n.clone();
            labels::arrange(&mut one, &ratios);
            let fields = |n: &Sexpr| -> Vec<(Vec<i64>, Vec<bool>)> {
                n.all("property").map(|f| ((0..3).map(|i| iu(f.get("at").unwrap().num(i).unwrap_or(0.))).collect(), ["left", "right", "top", "bottom"].map(|w| f.at(&["effects", "justify"]).is_some_and(|j| j.flag(w))).to_vec())).collect()
            };
            let (a, b) = (fields(&one), fields(n));
            let same = a.iter().zip(&b).all(|(a, b)| a.1 == b.1 && a.0.iter().zip(&b.0).all(|(a, b)| (a - b).abs() <= 2));
            let c = count.entry(n.key().into()).or_default();
            c[0] += 1;
            c[1] += same as usize;
            if !same {
                println!("other: {} {} {} {:?}\n  kicad {b:?}\n  ours  {a:?} | {path}", n.key(), n.arg(0), n.get("at").unwrap().compact(), n.get("shape").map(|s| s.arg(0)));
            }
        }
    }
    println!("sum: {count:?}");
}

fn node(s: &str) -> Sexpr {
    sexpr::parse(s).unwrap()
}
#[test]
fn labels_flags_and_sheets_turn_with_their_fields() {
    use crate::editors::tools::Mirror::*;
    let ratios = labels::Ratios::of(&Value::Null);
    let label = node(r#"(label "A" (at 10 10 0) (effects (font (size 1.27 1.27)) (justify left bottom)) (uuid "a") (property "P" "x" (at 12 11 0) (effects (font (size 1.27 1.27)) (justify left))))"#);
    let mut n = label.clone();
    assert!(labels::turn(&mut n, [10., 0.], 1, &ratios));
    assert_eq!(n.get("at").unwrap().compact(), "(at 20 0 90)");
    assert_eq!(n.get("property").unwrap().get("at").unwrap().compact(), "(at 21 -2 90)");
    labels::turn(&mut n, [10., 0.], 1, &ratios);
    assert_eq!(n.get("at").unwrap().compact(), "(at 10 -10 180)");
    assert_eq!(n.at(&["effects", "justify"]).unwrap().compact(), "(justify right bottom)");
    assert_eq!(n.at(&["property", "effects", "justify"]).unwrap().compact(), "(justify right)");
    labels::turn(&mut n, [10., 0.], 2, &ratios);
    assert_eq!(n.compact(), label.compact());

    let sheet = node(r#"(sheet (at 10 20) (size 30 5) (uuid "s") (property "Sheetname" "N" (at 10 19 0) (effects (font (size 1.27 1.27)) (justify left bottom))) (pin "I" input (at 10 21 180) (uuid "p") (effects (font (size 1.27 1.27)) (justify left))) (pin "O" output (at 40 22 0) (uuid "q") (effects (font (size 1.27 1.27)) (justify right))))"#);
    let mut n = sheet.clone();
    labels::turn(&mut n, [25., 22.5], 1, &ratios);
    assert_eq!((n.get("at").unwrap().compact(), n.get("size").unwrap().compact()), ("(at 22.5 7.5)".into(), "(size 5 30)".into()));
    let pins: Vec<_> = n.all("pin").map(|p| p.get("at").unwrap().compact() + &p.at(&["effects", "justify"]).unwrap().compact()).collect();
    assert_eq!(pins, ["(at 23.5 37.5 270)(justify left)", "(at 24.5 7.5 90)(justify right)"]);
    labels::turn(&mut n, [25., 22.5], 3, &ratios);
    assert_eq!(n.compact(), sheet.compact());
    labels::mirror(&mut n, [0., 0.], Horizontal);
    assert_eq!(n.get("at").unwrap().compact(), "(at -40 20)");
    assert_eq!(n.get("pin").unwrap().get("at").unwrap().compact(), "(at -10 21 0)");

    let flag = node(r#"(netclass_flag "" (length 2.54) (shape round) (at 10 10 0) (effects (font (size 1.27 1.27)) (justify left bottom)) (uuid "f") (property "Netclass" "HV" (at 11 8 0) (effects (font (size 1.27 1.27)) (justify left))))"#);
    let mut n = flag.clone();
    labels::mirror(&mut n, [10., 0.], Vertical);
    assert_eq!(n.get("at").unwrap().compact(), "(at 10 -10 180)");
    let mut n = flag.clone();
    labels::mirror(&mut n, [10., 0.], Horizontal);
    assert_eq!(n.get("at").unwrap().compact(), "(at 10 10 0)");
    assert_eq!(n.get("property").unwrap().get("at").unwrap().compact(), "(at 9 8 0)");
    for n in [&label, &sheet, &flag] {
        for how in [Horizontal, Vertical] {
            let mut twice = n.clone();
            labels::mirror(&mut twice, [3., 4.], how);
            labels::mirror(&mut twice, [3., 4.], how);
            assert_eq!(twice.compact(), n.compact());
        }
    }
}

/// Through the engine: four turns give the sheet as it was, and so does undoing them.
#[test]
#[ignore = "requires the real Blood library and KICAD_TEST_SHEETS, sheets separated by colons"]
fn turned_labels_and_sheets_come_back() {
    use crate::editors::tools::Mirror::*;
    for path in std::env::var("KICAD_TEST_SHEETS").unwrap().split(':') {
        let mut doc = Document::open(Path::new(path)).unwrap();
        let was = doc.text().unwrap();
        let ids: Vec<u64> = {
            let all: std::collections::BTreeSet<u64> = doc.scene().unwrap().items().iter().map(|i| i.id).collect();
            all.into_iter().filter(|&id| doc.kind(id).is_ok_and(|k| matches!(k.0.as_str(), "sheet" | "label"))).collect()
        };
        let turn = Edit::Rotate { ids: ids.clone(), center: [101.6, 101.6], degrees: 90. };
        doc.apply(&turn).unwrap();
        let once = doc.text().unwrap();
        assert!(once != was);
        if let Ok(out) = std::env::var("KICAD_TEST_OUT") {
            fs::write(Path::new(&out).join(Path::new(path).file_name().unwrap()), &once).unwrap();
        }
        (0..3).for_each(|_| { doc.apply(&turn).unwrap(); });
        let there = |t: &str| sexpr::parse(t).unwrap().items().iter().filter(|n| matches!(n.key(), "sheet" | "label" | "hierarchical_label")).map(|n| n.compact()).collect::<Vec<_>>();
        let (a, b) = (there(&doc.text().unwrap()), there(&was));
        let other = a.iter().zip(&b).filter(|(a, b)| a != b).collect::<Vec<_>>();
        println!("{path}: {} turned, {} other than before {:?}", ids.len(), other.len(), other.first());
        for mirror in [Horizontal, Vertical] {
            doc.apply(&Edit::Flip { ids: ids.clone(), center: [101.6, 101.6], mirror }).unwrap();
        }
        doc.check().unwrap();
        while doc.history().last().is_some() {
            doc.undo().unwrap();
        }
        assert!(doc.text().unwrap() == was);
    }
}
