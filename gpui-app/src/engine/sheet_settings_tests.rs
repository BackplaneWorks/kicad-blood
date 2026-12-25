use super::*;

fn set(text: &str, changes: &[(&str, &str)]) -> R<String> {
    let mut n = sexpr::parse(text).unwrap();
    for (key, value) in changes {
        assert!(change(&mut n, key, value, 4, 2)?, "{key}");
        let now = settings(&n, 4, 2).into_iter().find(|s| s.0 == *key).unwrap().1;
        assert_eq!(now, *value, "{key}");
    }
    Ok(n.compact())
}

#[test]
fn labels_texts_and_shapes_are_set() {
    let label = r#"(global_label "A" (shape input) (at 1 2 0) (effects (font (size 1.27 1.27)) (justify left)) (uuid "u"))"#;
    assert_eq!(
        set(label, &[("Text", "D/C"), ("Shape", "tri-state"), ("Text size", "2"), ("Italic", "yes"), ("Bold", "yes")]).unwrap(),
        r#"(global_label "D{slash}C" (shape tri_state) (at 1 2 0) (effects (font (size 2 2) (bold yes) (italic yes)) (justify left)) (uuid "u"))"#
    );
    assert!(set(label, &[("Shape", "round")]).is_err());
    assert!(set(label, &[("Text", " ")]).is_err());
    assert!(set(label, &[("Text size", "0")]).is_err());
    let flag = r#"(netclass_flag "" (length 2.54) (shape round) (at 1 2 0) (uuid "u"))"#;
    assert_eq!(set(flag, &[("Shape", "diamond"), ("Pin length", "5.08")]).unwrap(), r#"(netclass_flag "" (length 5.08) (shape diamond) (at 1 2 0) (uuid "u"))"#);
    let bold = r#"(text "a/b" (at 1 2 0) (effects (font (size 1 2) (thickness 0.3) bold)) (uuid "u"))"#;
    assert_eq!(set(bold, &[("Bold", "no"), ("Text size", "2")]).unwrap(), r#"(text "a/b" (at 1 2 0) (effects (font (size 2 4))) (uuid "u"))"#);
    let wire = r#"(wire (pts (xy 0 0) (xy 1 0)) (stroke (width 0) (type default)) (uuid "u"))"#;
    assert_eq!(set(wire, &[("Line width", "0.5"), ("Line style", "dash-dot")]).unwrap(), r#"(wire (pts (xy 0 0) (xy 1 0)) (stroke (width 0.5) (type dash_dot)) (uuid "u"))"#);
    let rect = r#"(rectangle (start 0 0) (end 1 1) (stroke (width 0) (type default)) (fill (type none)) (uuid "u"))"#;
    assert!(set(rect, &[("Fill", "color")]).unwrap().contains("(fill (type color) (color 255 255 194 1))"));
}

#[test]
fn what_a_part_counts_for_is_set() {
    let part = r#"(symbol (lib_id "a:b") (at 0 0 0) (unit 1) (in_bom yes) (on_board yes) (uuid "u"))"#;
    assert_eq!(
        set(part, &[("Exclude from parts list", "yes"), ("Unit", "C"), ("Exclude from board", "yes"), ("Exclude from board", "no")]).unwrap(),
        r#"(symbol (lib_id "a:b") (at 0 0 0) (unit 3) (in_bom no) (on_board yes) (uuid "u"))"#
    );
    assert!(set(part, &[("Unit", "E")]).is_err());
    assert!(set(part, &[("Unit", "0")]).is_err());
}

#[test]
fn a_sheet_keeps_its_pins_on_its_edges() {
    let sheet = r#"(sheet (at 10 20) (size 30 20) (pin "A" input (at 40 25 0)) (pin "B" input (at 10 38 180)) (pin "C" input (at 30 40 270)))"#;
    assert_eq!(
        set(sheet, &[("Width", "15.24"), ("Height", "10")]).unwrap(),
        r#"(sheet (at 10 20) (size 15.24 10) (pin "A" input (at 25.24 25 0)) (pin "B" input (at 10 30 180)) (pin "C" input (at 25.24 30 270)))"#
    );
    assert!(set(sheet, &[("Width", "1")]).is_err());
}

#[test]
fn colors_are_set() {
    let wire = r#"(wire (pts (xy 0 0) (xy 1 0)) (stroke (width 0) (type default)) (uuid "u"))"#;
    assert_eq!(set(wire, &[("Line color", "#FF8000")]).unwrap(), r#"(wire (pts (xy 0 0) (xy 1 0)) (stroke (width 0) (type default) (color 255 128 0 1)) (uuid "u"))"#);
    assert_eq!(set(wire, &[("Line color", "#FF800080"), ("Line color", "default")]).unwrap(), wire);
    assert!(set(wire, &[("Line color", "red")]).is_err());
    let sheet = r#"(sheet (at 0 0) (size 20 20) (stroke (width 0) (type solid)) (fill (color 0 0 0 0)) (uuid "u"))"#;
    assert!(set(sheet, &[("Fill color", "#FFFF00")]).unwrap().contains("(fill (color 255 255 0 1))"));
    assert_eq!(set(sheet, &[("Fill color", "#FFFF00"), ("Fill color", "default")]).unwrap(), sheet);
    let rect = r#"(rectangle (start 0 0) (end 1 1) (stroke (width 0) (type default)) (fill (type none)) (uuid "u"))"#;
    assert!(set(rect, &[("Fill color", "#010203")]).unwrap().contains("(fill (type color) (color 1 2 3 1))"));
    assert_eq!(set(rect, &[("Fill color", "#010203"), ("Fill color", "default")]).unwrap(), rect);
}

/// Every setting of the items of a copy of a sheet is set and undone, or with KICAD_TEST_KEEP
/// left in the file for KiCad to read.
#[test]
#[ignore = "requires KICAD_TEST_SHEET, a scratch copy, and the real Blood library"]
fn every_setting_of_a_sheet() {
    let path = PathBuf::from(std::env::var_os("KICAD_TEST_SHEET").unwrap());
    let mut doc = Document::open(&path).unwrap();
    let was = doc.text().unwrap();
    let keep = std::env::var_os("KICAD_TEST_KEEP").is_some();
    let ids: std::collections::BTreeSet<u64> = doc.scene().unwrap().items().iter().map(|i| i.id).collect();
    let mut tried: std::collections::BTreeMap<String, usize> = Default::default();
    for id in ids {
        let Ok(fields) = doc.properties(id) else { continue };
        let kind = fields[0].1.clone();
        for (key, now, _) in fields.into_iter().filter(|f| f.2) {
            if tried.get(&format!("{kind}: {key}")).is_some_and(|n| *n >= 12) {
                continue;
            }
            let other = doc.sheet_choices(id, &key, &now).into_iter().find(|c| *c != now);
            let new = match key.as_str() {
                "X" | "Y" | "Width" | "Height" => (now.parse::<f64>().unwrap() + 2.54).to_string(),
                "Angle" => ((now.parse::<f64>().unwrap() + 90.) % 360.).to_string(),
                "Text" => "A/B".into(),
                "Text size" | "Line width" | "Diameter" | "Pin length" => "2".into(),
                "Unit" => if now == "A" { "B" } else { "A" }.into(),
                "Body style" => "2".into(),
                k if k.ends_with("olor") => "#12345680".into(),
                _ => match other { Some(o) => o, None => continue },
            };
            if new == now {
                continue;
            }
            let before = doc.text().unwrap();
            doc.apply(&Edit::SetProperty { id, key: key.clone(), value: new.clone() }).unwrap_or_else(|e| panic!("{kind} {id} {key}={new}: {e}"));
            let got = doc.properties(id).unwrap().into_iter().find(|f| f.0 == key).unwrap().1;
            let same = got == new || got.parse::<f64>().ok().zip(new.parse::<f64>().ok()).is_some_and(|(a, b)| (a - b).abs() < 1e-3);
            assert!(same, "{kind} {id} {key}: {got}, not {new}");
            if !keep {
                doc.undo().unwrap();
                assert!(doc.text().unwrap() == before, "{kind} {id} {key}: undo");
            }
            *tried.entry(format!("{kind}: {key}")).or_default() += 1;
        }
    }
    match keep {
        true => fs::write(&path, doc.text().unwrap()).unwrap(),
        false => assert!(doc.text().unwrap() == was),
    }
    eprintln!("{tried:#?}");
}

/// Several items at once, one step of undo. A sheet and its pins are written once.
#[test]
#[ignore = "requires KICAD_TEST_SHEET, a scratch copy, and the real Blood library"]
fn settings_of_several_items() {
    let path = PathBuf::from(std::env::var_os("KICAD_TEST_SHEET").unwrap());
    let mut doc = Document::open(&path).unwrap();
    let was = doc.text().unwrap();
    let ids: std::collections::BTreeSet<u64> = doc.scene().unwrap().items().iter().map(|i| i.id).collect();
    let mut kinds: std::collections::BTreeMap<String, Vec<u64>> = Default::default();
    for id in ids {
        if let Ok((kind, _)) = doc.kind(id) {
            kinds.entry(kind).or_default().push(id);
        }
    }
    for (kind, key, value) in [("footprint", "Value", "same"), ("track", "Width", "0.21"), ("symbol", "Value", "same"), ("symbol", "Do not populate", "yes"), ("wire", "Line width", "0.5"), ("label", "Text size", "2"), ("sheet", "Exclude from board", "yes")] {
        let Some(ids) = kinds.get(kind) else { continue };
        let now = std::time::Instant::now();
        let all: Vec<_> = ids.iter().map(|&id| doc.properties(id).unwrap()).collect();
        let read = now.elapsed();
        let changes: Vec<_> = ids.iter().zip(all).filter(|(_, p)| p.iter().any(|f| f.0 == key)).map(|(&id, _)| (id, key.to_string(), value.to_string())).collect();
        let now = std::time::Instant::now();
        doc.apply(&Edit::SetProperties { changes: changes.clone() }).unwrap();
        eprintln!("{kind} {key}: {} read in {read:?}, set in {:?}", changes.len(), now.elapsed());
        for (id, ..) in &changes {
            assert_eq!(doc.properties(*id).unwrap().into_iter().find(|f| f.0 == key).unwrap().1, value);
        }
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == was, "{kind} {key}");
    }
}

/// Place, angle and fields of several items in one step end up as when each is set by itself.
#[test]
#[ignore = "requires KICAD_TEST_SHEET, a scratch copy, and the real Blood library"]
fn several_items_are_placed_at_once() {
    let path = PathBuf::from(std::env::var_os("KICAD_TEST_SHEET").unwrap());
    let mut doc = crate::engine::Document::open(&path).unwrap();
    let was = doc.text().unwrap();
    let items: Vec<(u64, String)> = doc.scene().unwrap().items().iter().map(|i| i.id).collect::<std::collections::BTreeSet<_>>().into_iter()
        .filter_map(|id| Some((id, doc.uuid(id).ok()?))).collect();
    let (mut some, mut seen): (Vec<(String, String)>, HashMap<String, usize>) = Default::default();
    for (id, uuid) in items {
        let kind = doc.kind(id).unwrap().0;
        let fields = doc.properties(id).unwrap();
        let free = |k: &str| fields.iter().any(|f| f.0 == k && f.2);
        if free("X") && free("Angle") && !some.iter().any(|s| s.0 == uuid) && *seen.entry(kind.clone()).and_modify(|n| *n += 1).or_insert(1) <= 6 {
            some.push((uuid, kind));
        }
    }
    println!("items: {seen:?}, {} used", some.len());
    assert!(some.iter().any(|s| s.1 == "symbol"));
    let tree = |doc: &mut crate::engine::Document| sexpr::parse(&doc.text().unwrap()).unwrap();
    let find = |doc: &Sexpr, uuid: &str| doc.items().iter().find(|n| n.get("uuid").is_some_and(|u| u.arg(0) == uuid)).unwrap().compact();
    for turn in ["0", "90", "180", "270"] {
        let given = |kind: &str| [("X", "50.8"), ("Y", "76.2"), ("Angle", turn)].into_iter().chain((kind == "symbol").then_some(("Reference", "Z?"))).collect::<Vec<_>>();
        let mut changes = vec![];
        for (uuid, kind) in &some {
            let id = doc.find(uuid).unwrap();
            changes.extend(given(kind).into_iter().map(|(k, v)| (id, k.to_string(), v.to_string())));
        }
        doc.apply(&Edit::SetProperties { changes }).unwrap();
        let once = tree(&mut doc);
        for (uuid, kind) in &some {
            let id = doc.find(uuid).unwrap();
            let now = doc.properties(id).unwrap();
            for (k, v) in given(kind) {
                // A text lies one way or the other, and is aligned for the rest.
                let v = match (kind.as_str(), k, v) { ("text", "Angle", "180") => "0", ("text", "Angle", "270") => "90", _ => v };
                assert_eq!(now.iter().find(|f| f.0 == k).unwrap().1, v, "{kind} {uuid} {k}");
            }
        }
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == was, "one step to undo");
        for (uuid, kind) in &some {
            for (k, v) in [("Angle", turn), ("X", "50.8"), ("Y", "76.2")].into_iter().chain((kind == "symbol").then_some(("Reference", "Z?"))) {
                let id = doc.find(uuid).unwrap();
                if doc.properties(id).unwrap().iter().all(|f| f.0 != k || f.1 != v) {
                    doc.apply(&Edit::SetProperty { id, key: k.into(), value: v.into() }).unwrap();
                }
            }
        }
        let apart = tree(&mut doc);
        for (uuid, kind) in &some {
            assert_eq!(find(&once, uuid), find(&apart, uuid), "{kind} {turn}");
        }
        while doc.text().unwrap() != was {
            doc.undo().unwrap();
        }
        assert!(doc.text().unwrap() == was);
    }
}
