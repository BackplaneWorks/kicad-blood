//! Read a real KiCad 9 board with a numbered copper zone, e.g. demos/interf_u.
//! All changes stay in memory. No output board or plot is written.
use kicad_blood_gpui::{
    editors::{
        sexpr::{Sexpr, parse},
        tools::{Edit, ZoneSpec},
    },
    engine::Document,
};
use std::path::PathBuf;

fn board() -> (Document, String, Sexpr) {
    let path = PathBuf::from(std::env::var_os("KB_TEST_BOARD").unwrap());
    let mut doc = Document::open(&path).unwrap();
    let original = doc.text().unwrap();
    let parsed = parse(&original).unwrap();
    assert!(parsed.get("version").unwrap().num(0).unwrap() < 20250210.);
    (doc, original, parsed)
}

fn field(zone: &Sexpr, key: &str) -> String {
    zone.get(key).map(|n| n.arg(0)).unwrap_or_default()
}

#[test]
#[ignore = "needs KICAD_BLOOD_LIB and KB_TEST_BOARD (KiCad 9)"]
fn new_zone_uses_the_board_net_table() {
    let (mut doc, original, parsed) = board();
    let existing = parsed
        .all("zone")
        .find(|z| !field(z, "net_name").is_empty())
        .unwrap();
    let name = field(existing, "net_name");
    let code = parsed.all("net").find(|n| n.arg(1) == name).unwrap().arg(0);
    doc.apply(&Edit::Zone {
        layer: "F.Cu".into(),
        points: vec![[80., 45.], [84., 45.], [84., 49.]],
        spec: ZoneSpec {
            net: name.clone(),
            name: "Legacy zone check".into(),
            ..Default::default()
        },
    })
    .unwrap();
    let created = doc.text().unwrap();
    let written = parse(&created).unwrap();
    let added = written
        .all("zone")
        .find(|z| field(z, "name") == "Legacy zone check")
        .unwrap();
    assert_eq!(
        added.get("net").unwrap().num(0),
        Some(code.parse().unwrap())
    );
    assert_eq!(field(added, "net_name"), name);
    assert_eq!(field(added, "filled_areas_thickness"), "no");

    // Disconnect, then reconnect by name. Both halves of the legacy net
    // reference must follow the property edit, including the unassigned code.
    let uuid = field(added, "uuid");
    let id = doc
        .zones()
        .unwrap()
        .into_iter()
        .find(|z| doc.uuid(z.id).as_deref() == Ok(uuid.as_str()))
        .unwrap()
        .id;
    for (value, number) in [("", 0.), (name.as_str(), code.parse().unwrap())] {
        doc.apply(&Edit::SetProperty {
            id,
            key: "Net".into(),
            value: value.into(),
        })
        .unwrap();
        let tree = parse(&doc.text().unwrap()).unwrap();
        let changed = tree.all("zone").find(|z| field(z, "uuid") == uuid).unwrap();
        assert_eq!(changed.get("net").unwrap().num(0), Some(number));
        assert_eq!(changed.get("net_name").unwrap().arg(0), value);
    }
    doc.undo().unwrap();
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == created);
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == original);
}

#[test]
#[ignore = "needs KICAD_BLOOD_LIB and KB_TEST_BOARD (KiCad 9)"]
fn edit_and_refill_preserve_legacy_copper_semantics() {
    let (mut doc, original, parsed) = board();
    let zone = doc
        .zones()
        .unwrap()
        .into_iter()
        .find(|z| z.filled && !z.rule)
        .unwrap();
    let uuid = doc.uuid(zone.id).unwrap();
    let old = parsed
        .all("zone")
        .find(|z| field(z, "uuid") == uuid)
        .unwrap();
    doc.apply(&Edit::SetProperty {
        id: zone.id,
        key: "Zone name".into(),
        value: "Edited copper".into(),
    })
    .unwrap();
    let edited = doc.text().unwrap();
    let tree = parse(&edited).unwrap();
    let changed = tree
        .all("zone")
        .find(|z| field(z, "name") == "Edited copper")
        .unwrap();
    for key in ["net", "net_name", "filled_areas_thickness"] {
        assert_eq!(field(old, key), field(changed, key), "{key}");
    }
    let fill = doc.start_fill().unwrap().run().unwrap();
    doc.finish_fill(None, fill).unwrap();
    let result = doc.text().unwrap();
    let tree = parse(&result).unwrap();
    let mut count = 0;
    for zone in tree
        .all("zone")
        .filter(|z| z.get("filled_polygon").is_some())
    {
        assert_eq!(field(zone, "filled_areas_thickness"), "no");
        assert_eq!(field(zone, "fill"), "yes");
        assert!(zone.get("fill_segments").is_none());
        assert_ne!(zone.get("fill").unwrap().arg(1), "no");
        count += 1;
    }
    assert!(count > 0);
    if result != edited {
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == edited);
    }
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == original);
}
