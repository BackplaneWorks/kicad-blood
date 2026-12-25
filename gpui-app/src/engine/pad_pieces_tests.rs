use super::*;
use crate::editors::{sexpr::parse, tools::Edit};
use crate::engine::Document;
use core::prelude::v1::test;

fn uuid(n: usize) -> String {
    format!("11111111-0000-4000-8000-0000000000{n:02}")
}
/// A part turned by 30 degrees with pads 1 and 2 on nets A and B, the second without a name of its own, a part with a
/// pad on A, and a track from pad 1 on.
fn board(place: &str) -> String {
    let pad = |name: &str, x: f64, net: &str, id: &str| format!(r#"(pad "{name}" smd rect (at {x} 0 30) (size 2 1) (layers "F.Cu" "F.Mask") (net "{net}") (pinfunction "K{name}") (pintype "passive") {id})"#);
    let id = |n: usize| format!(r#"(uuid "{}")"#, uuid(n));
    format!(r#"(kicad_pcb (version 20260206) (generator "pcbnew") (generator_version "10.0") (general (thickness 1.6)) (paper "A4") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (5 "F.SilkS" user)) (setup (pad_to_mask_clearance 0))
        (footprint "a:b" (layer "F.Cu") {} {place} (property "Reference" "U1" (at 0 -5 30) (layer "F.SilkS") {} (effects (font (size 1 1) (thickness 0.15)))) {} {})
        (footprint "a:c" (layer "F.Cu") {} (at 80 50) {})
        (segment (start 40 50) (end 30 50) (width 0.2) (layer "F.Cu") (net "A") {}))"#,
        id(1), id(2), pad("1", 0., "A", &id(3)), pad("2", 6., "B", ""), id(4), pad("1", 0., "A", &id(5)), id(6))
}

#[test]
#[ignore = "requires the real Blood library"]
fn a_pad_is_chosen_by_itself() {
    let folder = std::env::temp_dir().join(format!("kb-pad-pieces-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("p.kicad_pcb");
    for (place, scale) in [("(at 40 50 30)", 1.), ("(transform (translate 40 50) (rotate 30) (scale 2 2))", 2.)] {
        std::fs::write(&file, board(place)).unwrap();
        let mut doc = Document::open(&file).unwrap();
        let before = doc.text().unwrap();
        let scene = doc.scene().unwrap();
        let [part, other, track] = [1, 4, 6].map(|n| doc.find(&uuid(n)).unwrap());
        let (s, c) = 30f64.to_radians().sin_cos();
        let second = [40. + 6. * scale * c, 50. - 6. * scale * s];
        let mut top = |at: [f64; 2]| doc.hits_seen(at, 0.1, &scene).unwrap();
        let (one, two) = (top([40.3, 50.])[0], top(second)[0]);
        assert_eq!(top(second)[..2], [two, part]);
        assert!(pieces::is_pad(one) && pieces::is_pad(two) && one != two);
        assert_eq!((doc.pad_place(one).unwrap(), doc.pad_place(two).unwrap()), ((part, 0), (part, 1)));
        assert_eq!(doc.kind(two).unwrap(), ("pad".to_owned(), false));
        let of = |doc: &mut Document, id: u64, key: &str| doc.properties(id).unwrap().into_iter().find(|p| p.0 == key).unwrap().1;
        for (key, want) in [("Footprint", "U1"), ("Number", "2"), ("Net", "B"), ("Pin name", "K2"), ("Pin type", "passive"), ("Pad shape", "rectangle"), ("Layers", "F.Cu, F.Mask")] {
            assert_eq!(of(&mut doc, two, key), want, "{key}");
        }
        assert!((of(&mut doc, two, "X").parse::<f64>().unwrap() - second[0]).abs() < 2e-6);
        // Its net and its connections are its own, and those of the part all of its pads'.
        assert_eq!((doc.class_net(one).unwrap().as_deref(), doc.class_net(two).unwrap().as_deref()), (Some("A"), Some("B")));
        assert_eq!(doc.connection(&[one], Some(super::super::connection::Reach::Pad)).unwrap(), [track]);
        assert!(doc.connection(&[two], Some(super::super::connection::Reach::Pad)).unwrap().is_empty());
        assert_eq!((doc.facing(&[one]).unwrap(), doc.nearest_open(&[one]).unwrap()), (vec![other], vec![other]));
        assert!(doc.facing(&[two]).unwrap().is_empty() && doc.nearest_open(&[two]).unwrap().is_empty());
        assert_eq!(doc.facing(&[part]).unwrap(), [other]);
        assert_eq!((doc.outset_sources(two).unwrap().len(), doc.outset_sources(part).unwrap().len()), (1, 2));

        // What changes whole parts takes the part, once.
        assert_eq!(doc.in_place_of_pins(&[two, track, one, part]).unwrap(), [part, track]);
        for edit in [Edit::Move { ids: vec![one], delta: [1., 0.] }, Edit::Delete { ids: vec![one] }] {
            assert!(doc.apply(&edit).is_err());
        }
        assert!(doc.text().unwrap() == before);
        // The numbers stay through an edit and its undo.
        doc.apply(&Edit::Move { ids: vec![part], delta: [5., 0.] }).unwrap();
        assert!((of(&mut doc, two, "X").parse::<f64>().unwrap() - second[0] - 5.).abs() < 2e-6);
        doc.undo().unwrap();

        // Copied, each is a footprint of its own with its place at the pad, and pasted where it was it covers the old.
        let clip = doc.copy_out(&[one, two], [0.; 2]).unwrap();
        let node = parse(&clip).unwrap();
        assert_eq!(node.all("footprint").count(), 2);
        assert!(node.all("footprint").all(|f| f.all("pad").count() == 1 && f.get("property").is_none() && f.get("pad").unwrap().xy("at") == Some([0.; 2])));
        let made = doc.apply(&Edit::Paste { text: clip, from: [0.; 2], to: [0.; 2], numbers: None }).unwrap();
        assert_eq!(made.len(), 2);
        let scene = doc.scene().unwrap();
        let box_of = |id: u64| scene.bounds_of(&[id]).unwrap();
        let mut pairs: Vec<_> = made.iter().map(|id| box_of(*id)).collect();
        pairs.sort_by(|a, b| a[0].total_cmp(&b[0]));
        for (new, old) in pairs.iter().zip([one, two]) {
            assert!(new.iter().zip(box_of(old)).all(|(a, b)| (a - b).abs() < 2e-6), "{place}: {new:?} {:?}", box_of(old));
        }
        if let Some(out) = std::env::var_os("KICAD_TEST_OUT") {
            std::fs::create_dir_all(&out).unwrap();
            std::fs::write(PathBuf::from(out).join(format!("pads{scale}.kicad_pcb")), doc.text().unwrap()).unwrap();
        }
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == before);
    }
    std::fs::remove_dir_all(folder).unwrap();
}

/// A part with these pads, in mm.
fn part(place: &str, pads: &str) -> String {
    format!(r#"(kicad_pcb (version 20260206) (generator "pcbnew") (generator_version "10.0") (general (thickness 1.6)) (paper "A4") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (9 "F.Adhes" user) (13 "F.Paste" user) (15 "B.Paste" user) (1 "F.Mask" user) (3 "B.Mask" user) (5 "F.SilkS" user)) (setup (pad_to_mask_clearance 0))
        (footprint "a:b" (layer "F.Cu") (uuid "{}") {place} {pads})
        (segment (start 40 80) (end 30 80) (width 0.2) (layer "F.Cu") (net "A") (uuid "{}"))
        (segment (start 40 90) (end 30 90) (width 0.2) (layer "F.Cu") (net "B") (uuid "{}")))"#, uuid(1), uuid(2), uuid(3))
}

#[test]
#[ignore = "requires the real Blood library"]
fn settings_of_a_pad_change_in_the_panel() {
    let folder = std::env::temp_dir().join(format!("kb-pad-rows-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("p.kicad_pcb");
    let out = std::env::var_os("KICAD_TEST_OUT").map(PathBuf::from);
    let set = |id: u64, key: &str, value: &str| Edit::SetProperty { id, key: key.into(), value: value.into() };
    let of = |doc: &mut Document, id: u64, key: &str| doc.properties(id).unwrap().into_iter().find(|p| p.0 == key).map(|p| p.1);
    let smd = r#"(pad "1" smd rect (at 2 1 90) (size 2 1) (drill (offset 0.5 0)) (layers "F.Cu" "F.Mask" "F.Paste") (net "A") (uuid "11111111-0000-4000-8000-000000000011"))
        (pad "2" smd rect (at 2 4 90) (size 2 1) (layers "F.Cu" "F.Mask" "F.Paste") (net "B") (teardrops (enabled true) (prefer_zone_connections) allow_two_segments) (uuid "11111111-0000-4000-8000-000000000012"))"#;
    let hole = r#"(pad "3" thru_hole circle (at 0 0) (size 2 2) (drill 1) (layers "*.Cu" "*.Mask") (remove_unused_layers no) (net "A") (uuid "11111111-0000-4000-8000-000000000013"))"#;

    // The footprint goes along, for each pad from where the one before left it.
    std::fs::write(&file, part("(at 100 50 90)", smd)).unwrap();
    let mut doc = Document::open(&file).unwrap();
    let before = doc.text().unwrap();
    let whole = doc.find(&uuid(1)).unwrap();
    let scene = doc.scene().unwrap();
    let [one, two] = [[101., 48.], [104., 48.]].map(|at| doc.hits_seen(at, 0.1, &scene).unwrap()[0]);
    assert!(pieces::is_pad(one) && pieces::is_pad(two) && one != two);
    let near = |v: Option<String>, to: f64| assert!((v.clone().unwrap().parse::<f64>().unwrap() - to).abs() < 1e-6, "{v:?} is not {to}");
    near(of(&mut doc, one, "X"), 101.);
    doc.apply(&Edit::SetProperties { changes: [one, two].map(|id| (id, "X".into(), "110".into())).to_vec() }).unwrap();
    near(of(&mut doc, whole, "X"), 106.);
    near(of(&mut doc, one, "X"), 107.);
    near(of(&mut doc, two, "X"), 110.);
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == before);

    // One by one, with what follows, each taken back at once.
    let steps: [(&str, &str, &str, &str); 19] = [
        ("Number", "7", "(pad \"7\" smd", ""), ("Net", "B", "(net \"B\")", ""), ("Net", "", "", "(net \"A\")"),
        ("Pin type", "power_in", "(pintype \"power_in\")", ""), ("Angle", "120", "(at 2 1 120)", ""),
        ("Pad shape", "rounded rectangle", "(roundrect_rratio 0.25)", "smd rect (at 2 1"), ("Pad shape", "circle", "smd circle", ""),
        ("Pad shape", "custom, round base", "(options (clearance outline) (anchor circle)) (primitives)", "thermal_bridge_angle"),
        ("Pad shape", "custom, rectangular base", "smd custom (at 2 1 90) (size 2 1)", "thermal_bridge_angle"),
        ("Size X", "80 mil", "(size 2.032 1)", ""), ("Used as", "test point", "(property pad_prop_testpoint)", ""),
        ("In simulations", "sink", "(sim_electrical_type sink)", ""), ("Clearance", "0.3", "(clearance 0.3)", ""),
        ("Paste expansion, %", "-5", "(solder_paste_margin_ratio -0.05)", ""), ("Joins zones by", "solid", "(zone_connect 2)", ""),
        ("Thermal gap", "0.4", "(thermal_gap 0.4)", ""), ("Teardrops", "yes", "(enabled yes)", ""),
        ("Pad type", "Through hole", "thru_hole", "\"F.Paste\""), ("Pad type", "Mechanical hole, not plated", "(pad \"\" np_thru_hole", "(net \"A\")"),
    ];
    let first = |text: &str| parse(text).unwrap().get("footprint").unwrap().get("pad").unwrap().compact();
    for (key, value, has, lacks) in steps {
        doc.apply(&set(one, key, value)).unwrap_or_else(|e| panic!("{key} = {value}: {e}"));
        let now = first(&doc.text().unwrap());
        assert!(now.contains(has), "{key} = {value}: {now}");
        assert!(lacks.is_empty() || !now.contains(lacks), "{key} = {value} keeps {lacks}: {now}");
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == before, "{key}");
    }
    for (key, value) in [("Net", "none such"), ("Size X", "0"), ("Pad shape", "custom"), ("Corner radius", "0.2"), ("Hole size X", "1"), ("Layers", "B.Cu"), ("Kind", "via")] {
        assert!(doc.apply(&set(one, key, value)).is_err(), "{key} = {value}");
    }
    assert!(doc.text().unwrap() == before);
    // An old way to write them is read as KiCad does, so that another row leaves them.
    assert_eq!((of(&mut doc, two, "Teardrops").unwrap(), of(&mut doc, two, "Teardrop spans two tracks").unwrap()), ("yes".into(), "yes".into()));

    // Both at once, in one step.
    doc.apply(&Edit::SetProperties { changes: [one, two].map(|id| (id, "Size Y".into(), "1.5".into())).to_vec() }).unwrap();
    assert_eq!(doc.text().unwrap().matches("(size 2 1.5)").count(), 2);
    for (id, key, value) in [(one, "Pad shape", "rounded rectangle"), (one, "Corner radius", "0.3"), (two, "Pad shape", "chamfered and rounded"), (two, "Teardrop curved edges", "yes")] {
        doc.apply(&set(id, key, value)).unwrap();
    }
    assert_eq!((of(&mut doc, one, "Corner radius, %").unwrap(), of(&mut doc, one, "Corner radius").unwrap()), ("20".into(), "0.3".into()));
    // A share that does not end is still shown as the radius that was meant.
    doc.apply(&set(one, "Size Y", "3")).unwrap();
    doc.apply(&set(one, "Size X", "3")).unwrap();
    doc.apply(&set(one, "Corner radius", "0.25")).unwrap();
    assert_eq!(of(&mut doc, one, "Corner radius").unwrap(), "0.25");
    if let Some(out) = &out {
        std::fs::create_dir_all(out).unwrap();
        std::fs::write(out.join("rows-smd.kicad_pcb"), doc.text().unwrap()).unwrap();
    }

    // A hole, what is done to it, and a part of another size.
    for (n, place, scale) in [(1, "(at 100 50 90)", 1.), (2, "(transform (translate 100 50) (rotate 90) (scale 2 2))", 2.)] {
        std::fs::write(&file, part(place, hole)).unwrap();
        let mut doc = Document::open(&file).unwrap();
        let scene = doc.scene().unwrap();
        // Its part is no larger than the pad and comes first.
        let pad = doc.hits_seen([100. + 0.7 * scale, 50.], 0.1, &scene).unwrap().into_iter().find(|id| pieces::is_pad(*id)).unwrap();
        near(of(&mut doc, pad, "Size X"), 2. * scale);
        assert!(of(&mut doc, pad, "Size Y").is_none() && of(&mut doc, pad, "Hole size Y").is_none());
        for (key, value) in [
            ("Copper layers", pads::ENDS), ("Size X", "5"), ("Hole size X", "2"), ("Backdrill from the back", "yes"), ("Back backdrill size", "2.4"),
            ("Front hole finish", "countersink"), ("Front finish angle", "90°"),
        ] {
            doc.apply(&set(pad, key, value)).unwrap_or_else(|e| panic!("{key} = {value}: {e}"));
        }
        near(of(&mut doc, pad, "Size X"), 5.);
        near(of(&mut doc, pad, "Hole size X"), 2.);
        assert_eq!((of(&mut doc, pad, "Back backdrill size").unwrap(), of(&mut doc, pad, "Front finish angle").unwrap()), ("2.4".into(), "90°".into()));
        assert!(doc.apply(&set(pad, "Back backdrill size", "1")).is_err());
        if let Some(out) = &out {
            std::fs::write(out.join(format!("rows-hole{n}.kicad_pcb")), doc.text().unwrap()).unwrap();
        }
        doc.apply(&set(pad, "Hole shape", "slot")).unwrap();
        doc.apply(&set(pad, "Hole size Y", "2.5")).unwrap();
        near(of(&mut doc, pad, "Hole size Y"), 2.5);
        assert!(of(&mut doc, pad, "Front hole finish").is_none());
        if let Some(out) = &out {
            std::fs::write(out.join(format!("rows-slot{n}.kicad_pcb")), doc.text().unwrap()).unwrap();
        }
    }
    std::fs::remove_dir_all(folder).unwrap();
}
