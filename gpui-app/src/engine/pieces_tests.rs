use super::*;
use crate::editors::{sexpr::parse, tools::{Edit, Form, Mirror}};
use crate::engine::Document;
use core::prelude::v1::test;

#[test]
fn a_text_goes_onto_the_board_and_back() {
    for place in ["(at 40 50 30)", "(transform (translate 40 50) (rotate 30) (scale 1 1))", "(transform (translate 40 50) (rotate -90) (scale 2 2))"] {
        for text in [r#"(property "Value" "hide" (at 3 -2 75) (layer "F.Fab") (effects))"#, r#"(fp_text user "A" (at 0 0) (layer "F.Fab") hide (effects))"#, r#"(fp_text reference "R1" (at 1 1 0) (effects))"#] {
            let owner = parse(&format!("(footprint \"a:b\" {place} {text})")).unwrap();
            let (was, place) = (owner.items().last().unwrap(), Place::of(&owner).unwrap());
            let up = lifted(was, &place);
            assert_eq!((up.key(), up.items().get(1)), ("gr_text", was.items().get(2)));
            assert_eq!(lowered(up, was, &place).compact(), was.compact());
        }
    }
    let owner = parse(r#"(footprint "a:b" (at 40 50 90) (property "Value" "x" (at 3 0 0)))"#).unwrap();
    let up = lifted(owner.items().last().unwrap(), &Place::of(&owner).unwrap());
    assert_eq!(up.xy("at"), Some([40., 47.]));
}

fn board(place: &str) -> String {
    let text = |head: &str, n: u8, x: f64, y: f64| format!(r#"({head} (at {x} {y} 30) (layer "F.SilkS") (uuid "11111111-0000-4000-8000-00000000000{n}") (effects (font (size 1 1) (thickness 0.15))))"#);
    format!(r#"(kicad_pcb (version 20260206) (generator "pcbnew") (generator_version "10.0") (general (thickness 1.6)) (paper "A4") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (7 "B.SilkS" user)) (setup (pad_to_mask_clearance 0))
        (footprint "a:b" (layer "F.Cu") (uuid "11111111-0000-4000-8000-000000000001") {place} {} {} {}
        (pad "1" smd rect (at 0 0 30) (size 1 1) (layers "F.Cu") (uuid "11111111-0000-4000-8000-000000000006")))
        (gr_line (start 80 80) (end 90 80) (stroke (width 0.2) (type solid)) (layer "F.SilkS") (uuid "11111111-0000-4000-8000-000000000007")))"#,
        text(r#"property "Reference" "U1""#, 2, 0., -5.), text(r#"property "Note" "N1""#, 3, 0., 8.), text(r#"fp_text user "TL""#, 4, 9., 0.))
}

#[test]
#[ignore = "requires the real Blood library"]
fn a_text_is_picked_moved_turned_and_deleted_by_itself() {
    let folder = std::env::temp_dir().join(format!("kb-pieces-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("p.kicad_pcb");
    for place in ["(at 40 50 30)", "(transform (translate 40 50) (rotate 30) (scale 1 1))"] {
        std::fs::write(&file, board(place)).unwrap();
        let mut doc = Document::open(&file).unwrap();
        let before = doc.text().unwrap();
        let scene = doc.scene().unwrap();
        let by = |doc: &Document, n: u8| {
            let all: BTreeSet<u64> = scene.items().iter().map(|i| i.id).chain(scene.pieces.iter().map(|p| p.1)).collect();
            all.into_iter().find(|i| doc.uuid(*i).is_ok_and(|u| u.ends_with(&format!("00000000000{n}")))).unwrap()
        };
        let [part, name, note, words, line] = [1, 2, 3, 4, 7].map(|n| by(&doc, n));
        assert!(is_piece(name) && is_piece(note) && is_piece(words) && !is_piece(part) && !is_piece(line));
        let at = |doc: &mut Document, id: u64| {
            let mut of = |k: &str| doc.properties(id).unwrap().into_iter().find(|p| p.0 == k).unwrap().1.parse::<f64>().unwrap();
            [of("X"), of("Y"), of("Angle")]
        };
        let near = |a: [f64; 3], b: [f64; 3]| (0..3).for_each(|i| assert!((a[i] - b[i]).abs() < 2e-6, "{place}: {a:?} {b:?}"));
        let was = at(&mut doc, words);
        let (s, c) = 30f64.to_radians().sin_cos();
        near(was, [40. + 9. * c, 50. - 9. * s, 30.]);
        assert_eq!(doc.kind(words).unwrap(), ("text".to_owned(), false));
        // Three texts are drawn, each once, where they and their footprint stand.
        assert_eq!(scene.tethers.len(), 3);
        for id in [name, note, words] {
            let first = scene.pieces.iter().find(|p| p.1 == id).unwrap().0;
            let tie = scene.tethers.iter().find(|t| t.shape == first).unwrap();
            let [x, y, _] = at(&mut doc, id);
            near([tie.text[0], tie.text[1], 0.], [x, y, 0.]);
            assert_eq!(tie.home, [40., 50.]);
        }
        // The text under the pointer comes before its part, which is what is under a pad.
        let on = scene.bounds_of(&[words]).unwrap();
        let hits: Vec<Vec<u64>> = [[on[0], on[1]], [on[0], on[3]], [on[2], on[1]], [on[2], on[3]], [(on[0] + on[2]) / 2., (on[1] + on[3]) / 2.]].map(|p| doc.hits_seen(p, 0.6, &scene).unwrap()).into();
        assert!(hits.iter().any(|h| h.starts_with(&[words, part])), "{hits:?}");
        assert!(matches!(doc.hits_seen([40., 50.], 0.1, &scene).unwrap()[..], [pad, whole, ..] if is_pad(pad) && whole == part));

        // Together with something else, in one step.
        doc.apply(&Edit::Move { ids: vec![words, line], delta: [2., -3.] }).unwrap();
        near(at(&mut doc, words), [was[0] + 2., was[1] - 3., 30.]);
        let node = parse(&doc.text().unwrap()).unwrap();
        assert_eq!(node.get("gr_line").unwrap().xy("start"), Some([82., 77.]));
        assert_eq!(node.at(&["footprint", "pad"]).unwrap().xy("at"), Some([0., 0.]));
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == before);
        // With its part it moves once.
        doc.apply(&Edit::Move { ids: vec![part, words], delta: [2., -3.] }).unwrap();
        near(at(&mut doc, words), [was[0] + 2., was[1] - 3., 30.]);
        doc.undo().unwrap();
        // Taken with the mouse: by itself nothing holds it, and beside a part only the part does.
        assert!(doc.hold_track(&[words], [40., 50.], false, false).unwrap().is_none() && doc.hold_block(&[words], [40., 50.]).unwrap().is_none());
        assert_eq!(doc.hold_block(&[part, words], [40., 50.]).unwrap().unwrap().block(), Some(&[part][..]));
        doc.apply(&Edit::Drag { ids: vec![words], delta: [2., -3.] }).unwrap();
        near(at(&mut doc, words), [was[0] + 2., was[1] - 3., 30.]);
        doc.undo().unwrap();
        doc.apply(&Edit::Rotate { ids: vec![words], center: [was[0], was[1]], degrees: 90. }).unwrap();
        near(at(&mut doc, words), [was[0], was[1], 120.]);
        doc.undo().unwrap();
        doc.apply(&Edit::Flip { ids: vec![words], center: [was[0], was[1]], mirror: Mirror::Horizontal }).unwrap();
        // In the turned footprint, as KiCad does it: twice its angle less the text's.
        near(at(&mut doc, words), [was[0], was[1], 30.]);
        let text = parse(&doc.text().unwrap()).unwrap().at(&["footprint", "fp_text"]).unwrap().clone();
        assert_eq!((text.get("layer").unwrap().arg(0).as_str(), text.at(&["effects", "justify"]).unwrap().flag("mirror")), ("B.SilkS", true));
        doc.undo().unwrap();
        doc.apply(&Edit::SetProperties { changes: vec![(words, "Text".into(), "AB".into()), (name, "X".into(), "41".into()), (part, "Note".into(), "N2".into())] }).unwrap();
        assert!((at(&mut doc, name)[0] - 41.).abs() < 1e-6);
        let fp = parse(&doc.text().unwrap()).unwrap().get("footprint").unwrap().clone();
        assert_eq!((fp.get("fp_text").unwrap().arg(1), fp.all("property").find(|p| p.arg(0) == "Note").unwrap().arg(1)), ("AB".into(), "N2".into()));
        doc.undo().unwrap();
        // What every footprint has is hidden, the others go.
        doc.apply(&Edit::Delete { ids: vec![name, note, words, line] }).unwrap();
        let node = parse(&doc.text().unwrap()).unwrap();
        let fp = node.get("footprint").unwrap();
        assert_eq!((fp.all("property").map(|p| (p.arg(0), p.flag("hide"))).collect::<Vec<_>>(), fp.all("fp_text").count(), fp.all("pad").count(), node.all("gr_line").count()), (vec![("Reference".to_owned(), true)], 0, 1, 0));
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == before);
        // The number holds after that.
        near(at(&mut doc, words), was);
        // What was not made for them leaves them alone, and says so.
        for edit in [Edit::Duplicate { ids: vec![words], delta: [1., 1.], numbers: None }, Edit::Convert { ids: vec![words], to: Form::Lines, layer: "F.SilkS".into(), keep: false, around: None }] {
            assert!(doc.apply(&edit).is_err());
        }
        assert!(doc.text().unwrap() == before);
        // What holds its footprint holds the text too.
        doc.apply(&Edit::SetProperty { id: part, key: "Locked".into(), value: "yes".into() }).unwrap();
        assert!(doc.kind(words).unwrap().1 && doc.kind(part).unwrap().1);
        doc.undo().unwrap();
        assert!(!doc.kind(words).unwrap().1);
    }
    std::fs::remove_dir_all(&folder).unwrap();
}

/// A text box is drawn as a text is, but has corners and no place, and belongs to its footprint as in KiCad.
#[test]
#[ignore = "requires the real Blood library"]
fn a_text_box_stays_with_its_footprint() {
    let boxed = r#"(fp_text_box "(fp_text" (start 2 2) (end 8 5) (layer "F.SilkS") (uuid "11111111-0000-4000-8000-000000000008") (effects (font (size 1 1) (thickness 0.15))) (border yes) (stroke (width 0.1) (type solid)))"#;
    let text = board("(at 40 50 90)").replacen("(pad ", &format!("{boxed} (pad "), 1);
    let file = std::env::temp_dir().join(format!("kb-text-box-{}.kicad_pcb", std::process::id()));
    std::fs::write(&file, text).unwrap();
    let mut doc = Document::open(&file).unwrap();
    let scene = doc.scene().unwrap();
    let mut picked: Vec<String> = scene.pieces.iter().filter(|p| !is_pad(p.1)).map(|p| doc.uuid(p.1).unwrap()).collect();
    picked.sort();
    picked.dedup();
    assert_eq!(picked.iter().map(|u| &u[35..]).collect::<Vec<_>>(), ["2", "3", "4"]);
    // By its id each of the texts is found, also after a step and back.
    let part = doc.find("U1").unwrap();
    for _ in 0..2 {
        for u in &picked {
            let id = doc.find(u).unwrap();
            assert!(is_piece(id) && doc.uuid(id).unwrap() == *u);
        }
        assert!(doc.find("11111111-0000-4000-8000-000000000008").is_err());
        let words = doc.find(&picked[2]).unwrap();
        doc.apply(&Edit::Move { ids: vec![words], delta: [1., 0.] }).unwrap();
        assert_eq!(doc.find(&picked[2]).unwrap(), words);
        doc.undo().unwrap();
    }
    // What is moved beside the box leaves it as it was, and with the footprint both go.
    let before = parse(&doc.text().unwrap()).unwrap().at(&["footprint", "fp_text_box"]).unwrap().compact();
    let words = doc.find(&picked[2]).unwrap();
    doc.apply(&Edit::Move { ids: vec![words], delta: [1., 0.] }).unwrap();
    assert_eq!(parse(&doc.text().unwrap()).unwrap().at(&["footprint", "fp_text_box"]).unwrap().compact(), before);
    doc.apply(&Edit::Delete { ids: vec![part] }).unwrap();
    assert!(doc.find(&picked[2]).is_err());
    doc.undo().unwrap();
    assert_eq!(doc.find(&picked[2]).unwrap(), words);
    std::fs::remove_file(&file).unwrap();
}

/// Every setting of a field and of a text, on a board of today and an old one. `KICAD_TEST_OUT` gets the
/// boards, to see what KiCad reads.
#[test]
#[ignore = "requires the real Blood library"]
fn settings_of_a_footprints_texts() {
    let folder = std::env::var_os("KICAD_TEST_OUT").map_or(std::env::temp_dir(), PathBuf::from);
    for version in ["20260206", "20260826"] {
        let file = folder.join(format!("words-{version}.kicad_pcb"));
        std::fs::write(&file, board("(at 40 50 30)").replace("20260206", version)).unwrap();
        let mut doc = Document::open(&file).unwrap();
        let before = doc.text().unwrap();
        let [name, words] = [2, 4].map(|n| doc.find(&format!("11111111-0000-4000-8000-00000000000{n}")).unwrap());
        let now = |doc: &mut Document, id: u64, key: &str| doc.properties(id).unwrap().into_iter().find(|p| p.0 == key).map(|p| p.1);
        assert_eq!((now(&mut doc, words, "Visible"), now(&mut doc, words, "Keep upright")), (None, Some("yes".into())));
        let wanted = [("Text width", "0.8"), ("Text height", "1.2"), ("Bold", "yes"), ("Italic", "yes"), ("Thickness", "0.1"), ("Aligned across", "left"), ("Aligned along", "bottom"), ("Mirrored", "yes"), ("Knockout", "yes"), ("Keep upright", "no")];
        for id in [name, words] {
            doc.apply(&Edit::SetProperties { changes: wanted.iter().map(|(k, v)| (id, k.to_string(), v.to_string())).collect() }).unwrap();
            for (k, v) in &wanted {
                assert_eq!(now(&mut doc, id, k).as_deref(), Some(*v), "{version} {k}");
            }
        }
        // One that is hidden is not drawn, so it cannot be picked, until that is undone.
        assert_eq!(now(&mut doc, name, "Visible").as_deref(), Some("yes"));
        doc.apply(&Edit::SetProperty { id: name, key: "Visible".into(), value: "no".into() }).unwrap();
        assert!(doc.properties(name).is_err());
        assert!(!doc.text().unwrap().contains("of_a_part"));
        doc.save().unwrap();
        doc.undo().unwrap();
        assert_eq!(now(&mut doc, name, "Bold").as_deref(), Some("yes"));
        doc.undo().unwrap();
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == before);
    }
}

#[test]
#[ignore = "requires the real Blood library"]
fn texts_are_moved_exactly_by_themselves() {
    use crate::editors::tools::Place;
    let folder = std::env::temp_dir().join(format!("kb-pieces-exact-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("p.kicad_pcb");
    for place in ["(at 40 50 30)", "(transform (translate 40 50) (rotate 30) (scale 2 2))"] {
        std::fs::write(&file, board(place)).unwrap();
        let mut doc = Document::open(&file).unwrap();
        let before = doc.text().unwrap();
        let scene = doc.scene().unwrap();
        let find = |doc: &mut Document, n: u8| doc.find(&format!("11111111-0000-4000-8000-00000000000{n}")).unwrap();
        let (part, line) = (find(&mut doc, 1), find(&mut doc, 7));
        // The text beside the part, and its pad.
        let k = if place.contains("scale") { 2. } else { 1. };
        let (s, c) = 30f64.to_radians().sin_cos();
        let there = [40. + 9. * k * c, 50. - 9. * k * s];
        let word = doc.hits_seen(there, 0.3, &scene).unwrap()[0];
        assert!(is_piece(word) && !is_pad(word));
        let pad = doc.hits_seen([40., 50.], 0.1, &scene).unwrap().into_iter().find(|id| is_pad(*id)).unwrap();
        let spot = |doc: &mut Document, id: u64| doc.spots(&[id], false).unwrap()[0].at;
        let near = |a: [f64; 2], b: [f64; 2]| assert!((a[0] - b[0]).hypot(a[1] - b[1]) < 3e-6, "{place}: {a:?} {b:?}");
        near(spot(&mut doc, word), there);
        near(spot(&mut doc, pad), [40., 50.]);

        // Its own point first, then about a point, with another item in the same step.
        let by = |degrees, about| Place { delta: [1.5, -2.25], degrees, about };
        let to = [there[0] + 1.5, there[1] - 2.25];
        let made = doc.apply(&Edit::Arrange { moves: vec![(word, by(45., None)), (line, by(0., None))], copies: vec![], renumber: false }).unwrap();
        assert!(made.contains(&word) && made.contains(&line));
        near(spot(&mut doc, word), to);
        near(spot(&mut doc, line), [81.5, 77.75]);
        near(spot(&mut doc, part), [40., 50.]);
        let angle = |doc: &mut Document| doc.properties(word).unwrap().into_iter().find(|p| p.0 == "Angle").unwrap().1.parse::<f64>().unwrap();
        assert_eq!(angle(&mut doc), 75.);
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == before, "one undo takes both back");
        doc.apply(&Edit::Arrange { moves: vec![(word, by(90., Some([0., 0.])))], copies: vec![], renumber: false }).unwrap();
        near(spot(&mut doc, word), [to[1], -to[0]]);
        doc.undo().unwrap();

        // The part is laid out as KiCad does, and written once more it is the same.
        doc.apply(&Edit::Arrange { moves: vec![(word, by(0., None))], copies: vec![], renumber: false }).unwrap();
        assert!(doc.text().unwrap().contains("\n\t\t(uuid \"11111111-0000-4000-8000-000000000001\")\n"), "{}", doc.text().unwrap());
        doc.undo().unwrap();

        // With its part it moves once; in an array a footprint text or pad copies its parent footprint once.
        doc.apply(&Edit::Arrange { moves: vec![(word, by(0., None)), (part, by(0., None))], copies: vec![], renumber: false }).unwrap();
        near(spot(&mut doc, word), to);
        near(spot(&mut doc, part), [41.5, 47.75]);
        doc.undo().unwrap();
        let before_fps = doc.lines().unwrap().iter().filter(|l| l.class == Class::Footprint).count();
        let made = doc.apply(&Edit::Arrange {
            moves: vec![],
            copies: vec![(word, by(0., None)), (pad, by(0., None))],
            renumber: true,
        }).unwrap();
        let after_fps = doc.lines().unwrap().iter().filter(|l| l.class == Class::Footprint).count();
        assert_eq!(after_fps, before_fps + 1, "two pieces of one footprint must create one copy");
        assert!(made.contains(&part));
        doc.undo().unwrap();
        assert!(doc.apply(&Edit::Arrange { moves: vec![(pad, by(0., None))], copies: vec![], renumber: false }).is_err());
        assert!(doc.text().unwrap() == before);
    }
    std::fs::remove_dir_all(folder).unwrap();
}
