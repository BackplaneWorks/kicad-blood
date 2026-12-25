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
