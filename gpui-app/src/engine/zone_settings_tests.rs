use super::*;
use crate::editors::{sexpr::parse, tools::Edit};
use crate::engine::Document;
use core::prelude::v1::test;

const NEW: i64 = 20260826;

fn board_layers() -> Vec<String> {
    ["F.Cu", "B.Cu", "In1.Cu", "F.SilkS"].map(String::from).to_vec()
}
fn zone(more: &str) -> Sexpr {
    parse(&format!(r#"(zone (net "A") (layers "B.Cu" "In1.Cu") (uuid "u") (hatch edge 0.5) (connect_pads yes (clearance 0.5)) (min_thickness 0.25) {more}
        (fill yes (thermal_gap 0.5) (thermal_bridge_width 0.5) (island_removal_mode 0)) (polygon (pts (xy 0 0) (xy 9 0) (xy 9 9)))
        (filled_polygon (layer "B.Cu") (pts (xy 0 0) (xy 9 0) (xy 9 9))) (filled_polygon (layer "In1.Cu") (pts (xy 0 0) (xy 9 0) (xy 9 9))))"#)).unwrap()
}
fn done(n: &mut Sexpr, steps: &[(&str, &str)]) -> R<()> {
    steps.iter().try_for_each(|(k, v)| set(n, k, v, &board_layers(), NEW).map(|known| assert!(known, "{k}")))
}
fn says(n: &Sexpr, key: &str) -> Option<String> {
    let (layers, on) = where_it_is(n);
    properties(n, &board_layers()).into_iter().chain([(layers.to_owned(), on)]).find(|p| p.0 == key).map(|p| p.1)
}

#[test]
fn a_hatch_is_written_as_kicad_writes_it() {
    let mut n = zone("");
    let was = n.compact();
    done(&mut n, &[("Fill mode", "hatch"), ("Hatch gap", "2"), ("Hatch orientation", "350"), ("Hatch smoothing effort", "2"), ("Corner smoothing", "fillet"), ("Corner radius", "1"), ("Remove islands", "below area limit"), ("Outline display", "fully hatched"), ("Outline hatch pitch", "1")]).unwrap();
    assert_eq!(n.get("fill").unwrap().compact(), "(fill yes (mode hatch) (thermal_gap 0.5) (thermal_bridge_width 0.5) (smoothing fillet) (radius 1) (island_removal_mode 2) (island_area_min 10) (hatch_thickness 1) (hatch_gap 2) (hatch_orientation -10) (hatch_smoothing_level 2) (hatch_smoothing_value 0.1) (hatch_border_algorithm hatch_thickness) (hatch_min_hole_area 0.15))");
    assert_eq!(n.get("hatch").unwrap().compact(), "(hatch full 1)");
    assert_eq!((says(&n, "Hatch smoothing effort"), says(&n, "Minimum island area")), (Some("2".into()), Some("10".into())));
    for (key, value) in [("Hatch width", "0.2"), ("Hatch smoothing effort", "4"), ("Hatch smoothing amount", "1.1"), ("Outline hatch pitch", "3"), ("Fill mode", "dots"), ("Thieving gap", "1"), ("Corner radius", "-1"), ("Keep out vias", "yes")] {
        let before = n.compact();
        assert!(done(&mut n, &[(key, value)]).is_err() && n.compact() == before, "{key}");
    }
    done(&mut n, &[("Fill mode", "solid"), ("Corner smoothing", "none"), ("Remove islands", "always"), ("Outline display", "hatched edge"), ("Outline hatch pitch", "0.5")]).unwrap();
    assert_eq!(n.compact(), was);
    assert!(!set(&mut n, "Clearance", "1", &board_layers(), NEW).unwrap());
}

#[test]
fn a_hatch_can_start_elsewhere_on_each_layer() {
    let mut n = zone("");
    assert!(done(&mut n, &[("Pattern offset B.Cu", "1, 1")]).is_err());
    done(&mut n, &[("Fill mode", "hatch")]).unwrap();
    assert_eq!(says(&n, "Pattern offset B.Cu").as_deref(), Some(""));
    done(&mut n, &[("Pattern offset In1.Cu", "0 0"), ("Pattern offset B.Cu", "0.5, -0.25")]).unwrap();
    let file = n.compact();
    let (b, i) = (r#"(property (layer "B.Cu") (hatch_position (xy 0.5 -0.25)))"#, r#"(property (layer "In1.Cu") (hatch_position (xy 0 0)))"#);
    assert!(file.contains(&format!("(hatch_min_hole_area 0.15)) {b} {i} (polygon")), "{file}");
    assert_eq!((says(&n, "Pattern offset B.Cu").unwrap().as_str(), says(&n, "Pattern offset In1.Cu").unwrap().as_str()), ("0.5, -0.25", "0, 0"));
    for (key, value) in [("Pattern offset F.Cu", "1, 1"), ("Pattern offset B.Cu", "1"), ("Pattern offset B.Cu", "1, 2, 3"), ("Pattern offset B.Cu", "a, 1")] {
        assert!(done(&mut n, &[(key, value)]).is_err() && n.compact() == file, "{key} {value}");
    }
    done(&mut n, &[("Pattern offset B.Cu", ""), ("Layers", "B.Cu, F.Cu")]).unwrap();
    assert!(!n.compact().contains("hatch_position"));
    // Layers in short are single ones here, and thieving starts there too.
    n.set(list("layers", [quote("*.Cu")]));
    done(&mut n, &[("Pattern offset In1.Cu", "1 0"), ("Pattern offset F.Cu", "2 0")]).unwrap();
    assert!(says(&n, "Pattern offset *.Cu").is_none() && says(&n, "Pattern offset In1.Cu").as_deref() == Some("1, 0"));
    done(&mut n, &[("Fill mode", "copper thieving")]).unwrap();
    assert_eq!((says(&n, "Pattern offset F.Cu").as_deref(), says(&n, "Pattern offset In1.Cu")), (Some("2, 0"), None));
    done(&mut n, &[("Pattern offset F.Cu", "")]).unwrap();
    assert!(!n.compact().contains("hatch_position"));
    assert!(set(&mut n, "Pattern offset F.Cu", "1 1", &board_layers(), 20241229).unwrap_err().contains("newer KiCad"));
}

#[test]
fn thieving_has_no_net_and_one_layer() {
    let mut n = zone("");
    assert!(set(&mut n, "Fill mode", "copper thieving", &board_layers(), 20260206).unwrap_err().contains("newest KiCad"));
    done(&mut n, &[("Fill mode", "copper thieving"), ("Thieving pattern", "hatch"), ("Thieving line width", "0.4"), ("Thieving stagger", "yes")]).unwrap();
    assert!(n.get("net").is_none() && !has_net(&n) && says(&n, "Layers").is_none() && says(&n, "Thieving size").is_none());
    assert_eq!((n.get("layer").unwrap().arg(0), n.all("filled_polygon").count()), ("In1.Cu".into(), 1));
    assert_eq!(n.get("connect_pads").unwrap().compact(), "(connect_pads no (clearance 0.5))");
    assert_eq!(n.at(&["fill", "thieving"]).unwrap().compact(), "(thieving (type hatch) (size 0.5) (gap 1) (width 0.4) (stagger yes) (orientation 0))");
    done(&mut n, &[("Layers", "B.Cu, F.Cu")]).unwrap();
    assert_eq!(n.get("layer").unwrap().arg(0), "F.Cu");
    assert!(done(&mut n, &[("Thieving gap", "0")]).is_err() && done(&mut n, &[("Layer", "F.SilkS")]).is_err());
    let mut hatched = n.clone();
    done(&mut hatched, &[("Fill mode", "hatch")]).unwrap();
    done(&mut n, &[("Fill mode", "solid")]).unwrap();
    assert_eq!(hatched.get("connect_pads"), n.get("connect_pads"));
    assert!(has_net(&n) && n.at(&["fill", "thieving"]).is_none() && n.get("connect_pads").unwrap().arg(0) != "no");
}

#[test]
fn layers_are_put_in_order_and_rule_areas_keep_things_out() {
    let mut n = zone("");
    done(&mut n, &[("Layers", "in1.cu; B.Cu F.Cu")]).unwrap();
    assert_eq!((says(&n, "Layers").unwrap().as_str(), n.all("filled_polygon").count()), ("F.Cu, In1.Cu, B.Cu", 2));
    done(&mut n, &[("Layers", "*.Cu"), ("Layers", "B.Cu")]).unwrap();
    assert_eq!((n.get("layer").unwrap().compact().as_str(), n.get("layers"), n.all("filled_polygon").count()), (r#"(layer "B.Cu")"#, None, 1));
    for wrong in ["", "F.Cu, F.SilkS", "In9.Cu"] {
        assert!(done(&mut n, &[("Layers", wrong)]).is_err(), "{wrong}");
    }
    done(&mut n, &[("Layers", "F.SilkS")]).unwrap();
    assert!(n.get("net").is_none() && says(&n, "Remove islands").is_none() && done(&mut n, &[("Fill mode", "copper thieving")]).is_err());
    let mut n = zone("(keepout (tracks not_allowed) (vias allowed) (pads allowed) (copperpour allowed) (footprints allowed)) (placement (enabled no) (sheetname \"\"))");
    done(&mut n, &[("Keep out tracks", "no"), ("Keep out zone fills", "yes"), ("Placement", "yes"), ("Placement source", "group"), ("Placement source name", "G \"1\""), ("Layers", "F.Cu, F.SilkS")]).unwrap();
    assert_eq!(n.get("keepout").unwrap().compact(), "(keepout (tracks allowed) (vias allowed) (pads allowed) (copperpour not_allowed) (footprints allowed))");
    assert_eq!(n.get("placement").unwrap().compact(), r#"(placement (enabled yes) (group "G \"1\""))"#);
    assert!(says(&n, "Fill mode").is_none() && says(&n, "Placement source name").unwrap() == "G \"1\"" && done(&mut n, &[("Fill mode", "hatch")]).is_err());
}

/// Fills a board with each way to fill and writes it to KICAD_TEST_OUT, for KiCad to read and to fill again.
#[test]
#[ignore = "requires the real Blood library"]
fn every_way_to_fill_is_filled() {
    let folder = std::env::var_os("KICAD_TEST_OUT").map_or_else(|| std::env::temp_dir().join(format!("kb-zone-settings-{}", std::process::id())), std::path::PathBuf::from);
    std::fs::create_dir_all(&folder).unwrap();
    let square = |x: f64, id: usize| format!(r#"(zone (net "A") (layer "F.Cu") (uuid "11111111-0000-4000-8000-0000000000{id:02}") (hatch edge 0.5) (connect_pads (clearance 0.5)) (min_thickness 0.25) (fill (thermal_gap 0.5) (thermal_bridge_width 0.5) (island_removal_mode 0)) (polygon (pts (xy {x} 20) (xy {} 20) (xy {} 35) (xy {x} 40))))"#, x + 20., x + 20.);
    let pad = |x: f64, net: &str, id: usize| format!(r#"(footprint "a:b" (layer "F.Cu") (uuid "11111111-0000-4000-8000-0000000001{id:02}") (at {x} 30) (pad "1" smd rect (at 0 0) (size 2 1) (layers "F.Cu") (net "{net}") (uuid "11111111-0000-4000-8000-0000000002{id:02}")))"#);
    let ways: [&[(&str, &str)]; 7] = [
        &[("Corner smoothing", "fillet"), ("Corner radius", "2")],
        &[("Corner smoothing", "chamfer"), ("Corner radius", "2"), ("Remove islands", "never")],
        &[("Fill mode", "hatch")],
        &[("Fill mode", "hatch"), ("Hatch orientation", "30"), ("Hatch smoothing effort", "3"), ("Hatch smoothing amount", "0.5"), ("Hatch gap", "2"), ("Pattern offset F.Cu", "0.7, 0.4")],
        &[("Fill mode", "copper thieving")],
        &[("Fill mode", "copper thieving"), ("Thieving pattern", "squares"), ("Thieving stagger", "yes"), ("Thieving orientation", "20"), ("Pattern offset F.Cu", "0.3, 0.2")],
        &[("Fill mode", "copper thieving"), ("Thieving pattern", "hatch")],
    ];
    let all: String = (0..ways.len()).map(|i| { let x = 10. + 25. * i as f64; square(x, i + 1) + &pad(x + 5., "A", i * 2) + &pad(x + 12., "B", i * 2 + 1) }).collect();
    let file = folder.join("ways.kicad_pcb");
    std::fs::write(&file, format!(r#"(kicad_pcb (version 20260826) (generator "pcbnew") (generator_version "10.99") (general (thickness 1.6)) (paper "A3") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (25 "Edge.Cuts" user)) (setup (pad_to_mask_clearance 0)) {all})"#)).unwrap();
    let mut doc = Document::open(&file).unwrap();
    let before = doc.text().unwrap();
    for (i, way) in ways.iter().enumerate() {
        let id = doc.find(&format!("11111111-0000-4000-8000-0000000000{:02}", i + 1)).unwrap();
        doc.apply(&Edit::SetProperties { changes: way.iter().map(|(k, v)| (id, k.to_string(), v.to_string())).collect() }).unwrap();
        let shown = doc.properties(id).unwrap();
        for (key, value) in *way {
            assert_eq!(shown.iter().find(|p| p.0 == *key).unwrap().1, *value, "{key}");
        }
    }
    // Thieving goes neither off the copper nor into an older file.
    let dots = doc.find("11111111-0000-4000-8000-000000000005").unwrap();
    let clip = doc.copy_out(&[dots], [0.; 2]).unwrap();
    let paste = Edit::Paste { text: clip, from: [0.; 2], to: [0.; 2], numbers: None };
    assert!(doc.apply(&Edit::CopyZone { id: dots, delta: [0.; 2], points: None, layer: Some("F.SilkS".into()) }).is_err());
    let old = folder.join("old.kicad_pcb");
    std::fs::write(&old, before.replacen("20260826", "20260206", 1)).unwrap();
    let mut older = Document::open(&old).unwrap();
    assert!(older.apply(&paste).unwrap_err().contains("newest KiCad"));
    doc.apply(&paste).unwrap();
    doc.undo().unwrap();
    doc.apply(&Edit::FillZones).unwrap();
    let text = doc.text().unwrap();
    let areas: Vec<usize> = parse(&text).unwrap().all("zone").map(|z| z.all("filled_polygon").count()).collect();
    println!("note: pieces {areas:?}");
    assert!(areas.iter().all(|n| *n > 0), "{areas:?}");
    std::fs::write(folder.join("filled.kicad_pcb"), &text).unwrap();
    for _ in 0..=ways.len() {
        doc.undo().unwrap();
    }
    assert!(doc.text().unwrap() == before);
}
