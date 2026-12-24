use super::{Dimension, INLINE, Kind, MANUAL, Style};
use crate::{editors::{sexpr::{atom, list, parse, quote}, tools::Edit}, engine::Document};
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
