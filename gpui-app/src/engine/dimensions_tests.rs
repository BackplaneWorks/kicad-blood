use super::{Dimension, INLINE, Kind, MANUAL, Style, carry, mirror};
use crate::{canvas::XY, editors::{sexpr::{Sexpr, atom, list, parse, quote}, tools::Edit}, engine::Document};
use std::path::PathBuf;

fn from(kind: Kind) -> Dimension {
    Style::default().start(kind, "Dwgs.User", [10., 10.])
}

#[test]
fn it_says_what_it_measures() {
    let mut d = from(Kind::Aligned).drawn([13., 14.], Some([9., 15.]));
    assert_eq!((d.measure(), &*d.words.text), (5., "5"));
    let mut say = |key: &str, value: &str| {
        assert_eq!(d.set(key, value), Ok(true), "{key}");
        d.words.text.clone()
    };
    assert_eq!(say("Drop end zeros", "no"), "5.0000");
    assert_eq!(say("Unit shown", "in brackets"), "5.0000 (mm)");
    assert_eq!(say("Units", "mils"), "196.8504 (mils)");
    assert_eq!(say("Precision", "0.00 in / 0 mil / 0.0 mm"), "197 (mils)");
    assert_eq!(say("Units", "Inches"), "0.20 (in)");
    assert_eq!(say("Unit shown", "no"), "0.20");
    assert_eq!(say("Prefix", "~"), "~0.20");
    assert_eq!(say("Text instead", "wide"), "~wide");
    assert_eq!(say("Text instead", ""), "~0.20");
    assert_eq!(d.set("Units", "feet").unwrap_err(), "Units is one of: inches, mils, millimetres, automatic");
    assert_eq!(d.set("Net", "GND"), Ok(false));
    assert!(d.set("Arrow length", "-1").is_err());
}

#[test]
fn an_upright_one_measures_the_side_it_is_drawn_to() {
    let to = |bar| from(Kind::Orthogonal).drawn([30., 20.], Some(bar));
    // Below the points it measures across, beside them up and down.
    let across = to([20., 25.]);
    assert_eq!((across.measure(), across.bar()), (20., ([10., 25.], [30., 25.])));
    assert_eq!((across.words.at, across.words.angle), ([20., 25. - 1.15], 0.));
    let up = to([5., 15.]);
    assert_eq!((up.measure(), up.bar()), (10., ([5., 10.], [5., 20.])));
    assert_eq!((up.words.at, up.words.angle), ([5. - 1.15, 15.], 90.));
}

#[test]
fn its_points_move() {
    let d = from(Kind::Aligned).drawn([20., 10.], Some([15., 5.]));
    assert_eq!(d.grips(), [[10., 10.], [20., 10.], [15., 3.85], [10., 5.], [20., 5.]]);
    let end = d.moved(1, [30., 10.]);
    assert_eq!((&*end.words.text, end.words.at, end.height), ("20", [20., 3.85], d.height));
    // The bar goes to the other side.
    assert_eq!(d.moved(3, [10., 13.]).bar(), ([10., 13.], [20., 13.]));
    let by_hand = d.moved(2, [12., 0.]);
    assert_eq!((by_hand.place, by_hand.words.at), (MANUAL, [12., 0.]));
    // Text put by hand keeps its share of the bar and its distance.
    assert_eq!(by_hand.moved(1, [30., 10.]).words.at, [14., 0.]);
    assert_eq!(by_hand.moved(4, [20., 7.]).words.at, [12., 2.]);
    let r = from(Kind::Radial).drawn([13., 10.], None);
    assert_eq!((r.words.at, &*r.words.text), ([29.51, 10.], "R 3"));
    assert_eq!(r.moved(1, [10., 14.]).words.at, [22.7, 17.81]);
    assert_eq!(from(Kind::Center).drawn([14., 11.], None).end, [14., 10.]);
}

#[test]
fn the_bar_leaves_room_for_text_in_it() {
    let mut d = from(Kind::Aligned).drawn([40., 10.], Some([15., 5.]));
    let bars = |d: &Dimension| d.art().lines.iter().filter(|l| l[0][1] == 5. && l[1][1] == 5.).count();
    assert_eq!(bars(&d), 1);
    d.place = INLINE;
    d.settle();
    assert_eq!(bars(&d), 2);
    assert!(d.touches([12., 5.1], 0.2) && d.touches([25., 5.], 0.1) && !d.touches([25., 8.], 0.5));
}

#[test]
fn it_goes_in_and_out_of_a_file() {
    for kind in Kind::ALL {
        let d = from(kind).drawn([14., 11.], Some([15., 5.]));
        let mut n = d.node("B.SilkS", list("uuid", [quote("u")]));
        let read = Dimension::read(&n).unwrap();
        assert_eq!(n.items()[1].key(), "type");
        let mut same = n.clone();
        read.write(&mut same);
        assert_eq!(same, n);
        // What it does not know stays.
        n.items_mut().insert(2, list("locked", [atom("yes")]));
        let moved = read.moved(0, [0., 0.]);
        moved.write(&mut n);
        assert_eq!((n.items()[2].key(), Dimension::read(&n).unwrap().start), ("locked", [0., 0.]));
    }
    assert!(Dimension::read(&parse("(dimension 5 (width 0.1) (layer Dwgs.User) (gr_text x (at 1 1)))").unwrap()).is_none());
}

#[test]
fn a_level_text_has_no_angle() {
    // A hair below level is 359.6 degrees, which is written as whole ones.
    let d = from(Kind::Radial).drawn([10.8, 9.98], None);
    assert_eq!(d.words.angle, 0.);
    let d = from(Kind::Radial).drawn([10.8, 10.02], None);
    assert_eq!(d.words.angle, 0.);
}

#[test]
fn it_turns_and_mirrors_as_drawn() {
    let near = |a: XY, b: XY| (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-5;
    let about = [3., -4.];
    for kind in Kind::ALL {
        for third in [[15., 5.], [15., 30.], [2., 12.], [40., 12.]] {
            let d = from(kind).drawn([24., 21.], Some(third));
            let same = |n: &Sexpr, f: &dyn Fn(XY) -> XY, how: &str| {
                let new = Dimension::read(n).unwrap();
                assert!(near(new.start, f(d.start)) && near(new.end, f(d.end)), "{kind:?} {how}");
                if kind.barred() {
                    assert!(near(new.bar().0, f(d.bar().0)) && near(new.bar().1, f(d.bar().1)), "{kind:?} {third:?} {how}");
                } else if kind != Kind::Center {
                    assert!(near(new.words.at, f(d.words.at)), "{kind:?} {how}");
                }
                assert_eq!(new.words.text, d.words.text);
            };
            let node = d.node("F.SilkS", list("uuid", [quote("u")]));
            for degrees in [0., 90., 180., 270., -90.] {
                let turn = |p| crate::editors::library::spin(p, about, degrees);
                let mut n = node.clone();
                carry(&mut n, &turn, degrees);
                same(&n, &turn, &format!("{degrees}"));
            }
            for vertical in [false, true] {
                let i = usize::from(vertical);
                let flip = |mut p: XY| {
                    p[i] = 2. * about[i] - p[i];
                    p
                };
                let mut n = node.clone();
                mirror(&mut n, about, vertical);
                same(&n, &flip, &format!("mirrored {vertical}"));
                assert!(!Dimension::read(&n).unwrap().words.mirror);
                mirror(&mut n, about, vertical);
                assert_eq!(n.compact(), node.compact(), "{kind:?} {vertical}");
            }
        }
    }
}

/// Every dimension of KICAD_TEST_BOARD is read and written without a change. Its lines go to
/// KICAD_TEST_OUT to compare with KiCad's plot, as does the board with one more of each kind.
#[test]
#[ignore = "requires KICAD_TEST_BOARD, KICAD_TEST_OUT and the real Blood library"]
fn dimensions_on_a_real_board() {
    let env = |k: &str| PathBuf::from(std::env::var_os(k).unwrap());
    let mut doc = Document::open(&env("KICAD_TEST_BOARD")).unwrap();
    let before = doc.text().unwrap();
    let board = parse(&before).unwrap();
    let (mut lines, mut n, mut odd, mut moved) = (vec![], 0, 0, 0);
    for node in board.all("dimension") {
        let Some(d) = Dimension::read(node) else {
            odd += 1;
            continue;
        };
        n += 1;
        let mut again = node.clone();
        d.write(&mut again);
        assert_eq!(again.compact(), node.compact());
        // KiCad works the text out anew each time; so does this.
        let mut settled = d.clone();
        settled.settle();
        if settled != d {
            moved += 1;
            println!("result: {:?} {:?} {} becomes {:?} {}", d.words.text, d.words.at, d.words.angle, (&settled.words.text, settled.words.at), settled.words.angle);
        }
        let layer = node.get("layer").unwrap().arg(0);
        let art = settled.art();
        lines.extend(art.lines.iter().map(|[a, b]| serde_json::json!([layer, a, b])));
    }
    println!("result: {n} dimensions, {odd} of an old kind, {moved} settle elsewhere, {} lines", lines.len());
    std::fs::write(env("KICAD_TEST_OUT").join("lines.json"), serde_json::to_string(&lines).unwrap()).unwrap();
    for (i, kind) in Kind::ALL.into_iter().enumerate() {
        let at = [100. + 30. * i as f64, 60.];
        for (k, layer) in ["F.SilkS", "B.Cu"].into_iter().enumerate() {
            let at = [at[0], at[1] + 40. * k as f64];
            let shape = Style::default().start(kind, layer, at).drawn([at[0] + 12., at[1] + 5.], Some([at[0] + 8., at[1] - 7.]));
            doc.apply(&Edit::Dimension { layer: layer.into(), shape: Box::new(shape) }).unwrap();
        }
    }
    std::fs::write(env("KICAD_TEST_OUT").join("dimensions.kicad_pcb"), doc.text().unwrap()).unwrap();
    for _ in 0..10 {
        doc.undo().unwrap();
    }
    assert!(doc.text().unwrap() == before);
}

/// All in a part go by its id, and may have none of their own or that of another copy.
#[test]
#[ignore = "requires the real Blood library"]
fn dimensions_in_a_footprint_are_drawn_and_picked() {
    let cross = |id: &str, x: f64, y: f64| format!(r#"(dimension (type center) (layer "F.SilkS") {id} (pts (xy {x} {y}) (xy {} {y})) (style (thickness 0.1) (arrow_length 1.27) (text_position_mode 0) (extension_offset 0)))"#, x + 1.);
    let twice = r#"(uuid "44444444-4444-4444-8444-444444444401")"#;
    let part = |n: u32, x: f64| {
        let aligned = format!(r#"(dimension (type aligned) (layer "F.SilkS") (uuid "44444444-4444-4444-8444-4444444444{n}2") (pts (xy {} 10) (xy {} 10)) (height 4) (format (prefix "") (suffix "") (units 3) (units_format 0) (precision 4) (suppress_zeroes yes)) (style (thickness 0.1) (arrow_length 0.5) (text_position_mode 0) (arrow_direction outward) (extension_height 0.3) (extension_offset 0.2) (keep_text_aligned yes)) (gr_text "8" (at {x} 13 0) (layer "F.SilkS") (effects (font (size 1 1) (thickness 0.15)))))"#, x - 4., x + 4.);
        format!(
            r#"(footprint "T:P" (layer "F.Cu") (uuid "44444444-4444-4444-8444-4444444444{n}0") (at {x} 10) (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (uuid "44444444-4444-4444-8444-4444444444{n}1")) {} {aligned} {})"#,
            cross(twice, x - 6., 5.), cross("", x + 6., 5.)
        )
    };
    let path = std::env::temp_dir().join(format!("part-dimensions-{}.kicad_pcb", std::process::id()));
    std::fs::write(&path, format!(r#"(kicad_pcb (version 20260206) (generator "pcbnew") (generator_version "10.99") (general (thickness 1.6)) (paper "A4") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (25 "Edge.Cuts" user)) (setup (pad_to_mask_clearance 0)) {} {} {})"#, part(1, 20.), part(2, 60.), cross(r#"(uuid "44444444-4444-4444-8444-444444444499")"#, 40., 30.))).unwrap();
    let mut doc = Document::open(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    let look = |doc: &mut Document, x: f64, y: f64| {
        let id = doc.hit([x, y + 10.], 0.05).unwrap().expect("the pad picks the part");
        // Both crosses, the bar of the measuring one and its text, all of this part.
        for at in [[x - 6., y + 5.], [x + 6., y + 5.], [x - 3., y + 14.], [x, y + 12.85]] {
            assert_eq!(doc.hit(at, 0.05).unwrap(), Some(id), "{at:?}");
        }
        assert!(doc.connects([x, y + 10.]).unwrap(), "the pad is still found among them");
        let scene = doc.scene().unwrap();
        let near = |at: [f64; 2]| scene.items().iter().filter(|i| i.id == id).map(|i| i.bounds()).filter(|b| b[0] - 0.01 <= at[0] && at[0] <= b[2] + 0.01 && b[1] - 0.01 <= at[1] && at[1] <= b[3] + 0.01).count();
        assert_eq!((near([x - 6., y + 5.]), near([x + 6., y + 5.])), (2, 2), "each cross is two lines, drawn once");
        assert_eq!((near([x - 3., y + 14.]), near([x - 3., y + 10.])), (1, 0), "the bar, not what it measures");
        id
    };
    let (a, b) = (look(&mut doc, 20., 0.), look(&mut doc, 60., 0.));
    assert_ne!(a, b);
    assert!(![Some(a), Some(b), None].contains(&doc.hit([40., 30.], 0.05).unwrap()), "a free one is itself");
    doc.apply(&Edit::Move { ids: vec![a], delta: [3., 7.] }).unwrap();
    assert_eq!((look(&mut doc, 23., 7.), look(&mut doc, 60., 0.)), (a, b));
    doc.undo().unwrap();
    assert_eq!((look(&mut doc, 20., 0.), look(&mut doc, 60., 0.)), (a, b));
    doc.apply(&Edit::Delete { ids: vec![a] }).unwrap();
    assert_eq!((doc.hit([14., 5.], 0.05).unwrap(), look(&mut doc, 60., 0.)), (None, b));
}
