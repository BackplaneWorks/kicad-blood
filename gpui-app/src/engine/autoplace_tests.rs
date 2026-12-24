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
    let place = |doc: &mut Document, lib: &str, numbers| doc.apply(&Edit::PlaceSymbol { lib_id: lib.into(), at: [101.6, 101.6], angle: 0., numbers }).unwrap()[0];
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
